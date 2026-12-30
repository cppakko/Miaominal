use crate::ui::workspace::transfer::WorkspaceTransferExt;
use gpui_kit::component::Root;
use gpui_kit::{AnyWindowHandle, App, Entity, Global, WeakEntity, Window};
use miaominal_settings::WindowCloseBehavior;

use super::AppView;
use super::i18n;

// The tray menu is only implemented on Windows and Linux; other platforms use
// a no-op backend, so the menu plumbing below is unused there.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
const SHOW_MENU_ID: &str = "miaominal-tray-show";
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
const QUIT_MENU_ID: &str = "miaominal-tray-quit";

#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayCommand {
    Show,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseAction {
    Exit,
    HideToTray,
    Minimize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrimaryClosePlan {
    TransferPrimaryAndCloseWindow,
    ApplyCloseAction(CloseAction),
}

fn primary_close_plan(
    has_other_app_windows: bool,
    behavior: WindowCloseBehavior,
    platform: DesktopPlatform,
    tray_available: bool,
) -> PrimaryClosePlan {
    if has_other_app_windows {
        PrimaryClosePlan::TransferPrimaryAndCloseWindow
    } else {
        PrimaryClosePlan::ApplyCloseAction(close_action(behavior, platform, tray_available))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrimaryExitRoute {
    NativeWindowClose,
    QuitApplication,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DesktopPlatform {
    Windows,
    Linux,
    MacOs,
    Other,
}

#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
#[derive(Clone)]
struct TraySnapshot {
    visible: bool,
    show_label: String,
    quit_label: String,
}

impl TraySnapshot {
    fn current() -> Self {
        Self {
            visible: miaominal_settings::current_settings().window_close_behavior
                == WindowCloseBehavior::MinimizeToTray,
            show_label: i18n::string("tray.show"),
            quit_label: i18n::string("tray.quit"),
        }
    }
}

struct SystemTrayState {
    main_window: AnyWindowHandle,
    main_view: Option<WeakEntity<AppView>>,
    platform: platform::PlatformTray,
}

impl Global for SystemTrayState {}

pub fn initialize_system_tray(main_window: AnyWindowHandle, cx: &mut App) {
    let main_view = resolve_main_window_view(main_window, cx);
    if cx.has_global::<SystemTrayState>() {
        let state = cx.global_mut::<SystemTrayState>();
        state.main_window = main_window;
        state.main_view = main_view;
        sync_system_tray(cx);
        return;
    }

    let (command_tx, mut command_rx) = tokio::sync::mpsc::unbounded_channel();
    let snapshot = TraySnapshot::current();
    let platform = platform::PlatformTray::new(snapshot, command_tx);
    cx.set_global(SystemTrayState {
        main_window,
        main_view,
        platform,
    });

    cx.spawn(async move |cx| {
        while let Some(command) = command_rx.recv().await {
            // Tray menu callbacks can run inside the native menu message dispatch. Yield through
            // the timer before touching GPUI so focus/show notifications cannot re-enter App's
            // RefCell while the native callback is still unwinding.
            cx.background_executor()
                .timer(std::time::Duration::from_millis(10))
                .await;
            cx.update(|cx| handle_tray_command(command, cx));
        }
    })
    .detach();
}

fn resolve_main_window_view(
    main_window: AnyWindowHandle,
    cx: &mut App,
) -> Option<WeakEntity<AppView>> {
    match main_window.update(cx, |root, _window, cx| {
        root.downcast::<Root>()
            .ok()
            .and_then(|root| root.read(cx).view().clone().downcast::<AppView>().ok())
            .map(|view| view.downgrade())
    }) {
        Ok(Some(view)) => Some(view),
        Ok(None) => {
            log::warn!("main window root does not contain an AppView");
            None
        }
        Err(error) => {
            log::warn!("failed to resolve main window AppView: {error:?}");
            None
        }
    }
}

pub fn sync_system_tray(cx: &mut App) {
    let snapshot = TraySnapshot::current();
    if let Some(state) = cx.try_global::<SystemTrayState>() {
        state.platform.sync(snapshot);
    }
}

pub fn configure_main_window_close(window: &Window, cx: &App) {
    window.on_window_should_close(cx, main_window_should_close);
}

pub fn configure_detached_window_close(view: &Entity<AppView>, window: &Window, cx: &App) {
    let view = view.downgrade();
    window.on_window_should_close(cx, move |window, cx| {
        if let Some(view) = view.upgrade() {
            if view.update(cx, |view, cx| {
                view.detached_window_close_needs_rdp_confirmation(cx)
            }) {
                return false;
            }
            view.update(cx, |view, cx| {
                view.prepare_detached_window_close(window, cx);
            });
        }
        crate::ui::windowing::unregister_app_window(window.window_handle().window_id(), cx);
        true
    });
}

pub(crate) fn promote_next_primary_window(
    closing_window_id: gpui_kit::WindowId,
    cx: &mut App,
) -> bool {
    crate::ui::windowing::unregister_app_window(closing_window_id, cx);
    let Some(next) = crate::ui::windowing::next_other_live_app_window(closing_window_id, cx) else {
        return false;
    };
    let Some(next_view) = next.view.upgrade() else {
        return false;
    };
    next_view.update(cx, |view, cx| view.promote_to_primary_window(cx));
    crate::ui::windowing::remove_detached_window_registration(next.window.window_id(), cx);
    if cx.has_global::<SystemTrayState>() {
        let state = cx.global_mut::<SystemTrayState>();
        state.main_window = next.window;
        state.main_view = Some(next_view.downgrade());
    }
    let _ = next
        .window
        .update(cx, |_, win, cx| configure_main_window_close(win, cx));
    true
}

pub fn request_main_window_close(window: &mut Window, cx: &mut App) {
    if main_window_should_close(window, cx) {
        window.remove_window();
    }
}

fn main_window_should_close(window: &mut Window, cx: &mut App) -> bool {
    let closing_id = window.window_handle().window_id();
    let has_other_app_windows =
        crate::ui::windowing::next_other_live_app_window(closing_id, cx).is_some();
    let behavior = miaominal_settings::current_settings().window_close_behavior;
    let tray_available = cx
        .try_global::<SystemTrayState>()
        .is_some_and(|state| state.platform.available());
    match primary_close_plan(
        has_other_app_windows,
        behavior,
        current_platform(),
        tray_available,
    ) {
        PrimaryClosePlan::TransferPrimaryAndCloseWindow => {
            let closing_view = if is_main_window(window, cx) {
                main_window_view(cx)
            } else {
                None
            }
            .or_else(|| {
                crate::ui::windowing::live_app_windows(cx)
                    .into_iter()
                    .find(|entry| entry.window.window_id() == closing_id)
                    .and_then(|entry| entry.view.upgrade())
            });
            if let Some(view) = closing_view {
                if view.update(cx, |view, cx| {
                    view.detached_window_close_needs_rdp_confirmation(cx)
                }) {
                    return false;
                }
                view.update(cx, |view, cx| {
                    view.prepare_window_close_for_removal(window, cx);
                });
            }
            promote_next_primary_window(closing_id, cx);
            true
        }
        PrimaryClosePlan::ApplyCloseAction(action) => match action {
            CloseAction::Exit => match primary_exit_route(cx.windows().len()) {
                // Preserve GPUI's original single-window close path so its native window teardown and
                // application shutdown behavior remain unchanged when no detached window exists.
                PrimaryExitRoute::NativeWindowClose => !drain_before_exit(cx),
                PrimaryExitRoute::QuitApplication => {
                    // GPUI's App::quit clears all windows without invoking each window's
                    // on_window_should_close callback, so retire detached tab resources first.
                    quit_application(cx);
                    false
                }
            },
            CloseAction::HideToTray => !platform::hide_window(window),
            CloseAction::Minimize => {
                window.minimize_window();
                false
            }
        },
    }
}

fn handle_tray_command(command: TrayCommand, cx: &mut App) {
    match command {
        TrayCommand::Show => {
            restore_main_window(cx);
        }
        TrayCommand::Quit => quit_application(cx),
    }
}

pub fn quit_application(cx: &mut App) {
    if !drain_before_exit(cx) {
        finish_exit(cx)
    }
}

fn drain_before_exit(cx: &mut App) -> bool {
    use crate::ui::application::{
        application_state,
        persistence::{self, PersistenceCoordinator},
        preferences,
    };
    use gpui_kit::{PromptButton, PromptLevel};
    use std::time::{Duration, Instant};
    let Some(queue) = PersistenceCoordinator::current(cx) else {
        return false;
    };
    if queue.closing() {
        return true;
    }
    preferences::flush(cx);
    let app = application_state(cx);
    if !queue.busy() && !app.read(cx).preferences_failed() {
        return false;
    }
    queue.set_closing(true);
    let mut failures = queue.errors();
    cx.spawn(async move |cx| {
        let mut start = Instant::now();
        let mut shown = false;
        let mut discard = false;
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(30))
                .await;
            let failed = !discard
                && (queue.errors() != failures
                    || cx.update(|cx| app.read(cx).preferences_failed()));
            if !queue.busy() && !failed {
                cx.update(finish_exit);
                break;
            }
            if !shown && start.elapsed() >= Duration::from_millis(500) {
                cx.update(|cx| persistence::warning("persistence.saving", cx));
                shown = true;
            }
            if discard || (!failed && start.elapsed() < Duration::from_secs(5)) {
                continue;
            }
            let prompt = cx.update(|cx| {
                let handle = cx.active_window().or_else(|| main_window_handle(cx))?;
                handle
                    .update(cx, |_, window, cx| {
                        if window.has_active_prompt() {
                            return None;
                        }
                        Some(window.prompt(
                            PromptLevel::Warning,
                            &i18n::string(if failed {
                                "persistence.failed"
                            } else {
                                "persistence.waiting"
                            }),
                            None,
                            &[
                                PromptButton::cancel(i18n::string("dialogs.common.cancel")),
                                PromptButton::ok(i18n::string(if failed {
                                    "persistence.retry"
                                } else {
                                    "persistence.wait"
                                })),
                                PromptButton::Other(i18n::string("persistence.discard").into()),
                            ],
                            cx,
                        ))
                    })
                    .ok()
                    .flatten()
            });
            let Some(prompt) = prompt else {
                queue.set_closing(false);
                break;
            };
            match prompt.await {
                Ok(1) => {
                    if failed {
                        let can_retry = cx.update(|cx| app.read(cx).preferences_failed());
                        queue.set_closing(false);
                        if !can_retry {
                            break;
                        }
                        failures = queue.errors();
                        cx.update(|cx| app.update(cx, |app, cx| app.retry_preferences(cx)));
                        queue.set_closing(true);
                    }
                    start = Instant::now();
                }
                Ok(2) => discard = true,
                _ => {
                    queue.set_closing(false);
                    break;
                }
            }
        }
    })
    .detach();
    true
}

fn finish_exit(cx: &mut App) {
    crate::ui::windowing::prepare_detached_windows_for_application_quit(cx);
    cx.quit();
}

const fn primary_exit_route(open_window_count: usize) -> PrimaryExitRoute {
    if open_window_count <= 1 {
        PrimaryExitRoute::NativeWindowClose
    } else {
        PrimaryExitRoute::QuitApplication
    }
}

pub fn restore_main_window(cx: &mut App) -> bool {
    let Some(main_window) = cx
        .try_global::<SystemTrayState>()
        .map(|state| state.main_window)
    else {
        return false;
    };
    cx.activate(true);
    match main_window.update(cx, |_, window, _| {
        platform::show_window(window);
        window.activate_window();
    }) {
        Ok(()) => true,
        Err(error) => {
            log::debug!("failed to restore main window from tray: {error:?}");
            false
        }
    }
}

pub(crate) fn main_window_view(cx: &App) -> Option<Entity<AppView>> {
    cx.try_global::<SystemTrayState>()
        .and_then(|state| state.main_view.as_ref())
        .and_then(WeakEntity::upgrade)
}

pub(crate) fn main_window_handle(cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<SystemTrayState>()
        .map(|state| state.main_window)
}

pub(crate) fn is_main_window(window: &Window, cx: &App) -> bool {
    cx.try_global::<SystemTrayState>()
        .is_some_and(|state| state.main_window == window.window_handle())
}

fn close_action(
    behavior: WindowCloseBehavior,
    platform: DesktopPlatform,
    tray_available: bool,
) -> CloseAction {
    if behavior == WindowCloseBehavior::ExitApplication {
        return CloseAction::Exit;
    }
    match platform {
        DesktopPlatform::Windows if tray_available => CloseAction::HideToTray,
        DesktopPlatform::Windows => CloseAction::Exit,
        DesktopPlatform::Linux => CloseAction::Minimize,
        DesktopPlatform::MacOs | DesktopPlatform::Other => CloseAction::Exit,
    }
}

const fn current_platform() -> DesktopPlatform {
    if cfg!(target_os = "windows") {
        DesktopPlatform::Windows
    } else if cfg!(target_os = "linux") {
        DesktopPlatform::Linux
    } else if cfg!(target_os = "macos") {
        DesktopPlatform::MacOs
    } else {
        DesktopPlatform::Other
    }
}

#[cfg(windows)]
mod platform {
    use super::{QUIT_MENU_ID, SHOW_MENU_ID, TrayCommand, TraySnapshot};
    use gpui_kit::Window;
    use raw_window_handle::RawWindowHandle;
    use tokio::sync::mpsc::UnboundedSender;
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
        menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    };
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, ShowWindowAsync},
    };

    pub(super) struct PlatformTray {
        tray_icon: Option<TrayIcon>,
        show_item: Option<MenuItem>,
        quit_item: Option<MenuItem>,
    }

    impl PlatformTray {
        pub(super) fn new(
            snapshot: TraySnapshot,
            command_tx: UnboundedSender<TrayCommand>,
        ) -> Self {
            let show_item = MenuItem::with_id(SHOW_MENU_ID, &snapshot.show_label, true, None);
            let quit_item = MenuItem::with_id(QUIT_MENU_ID, &snapshot.quit_label, true, None);
            let separator = PredefinedMenuItem::separator();
            let menu = Menu::new();
            if let Err(error) = menu.append_items(&[&show_item, &separator, &quit_item]) {
                log::warn!("failed to build system tray menu: {error}");
                return Self::unavailable();
            }

            let menu_command_tx = command_tx.clone();
            MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
                let command = match event.id.as_ref() {
                    SHOW_MENU_ID => Some(TrayCommand::Show),
                    QUIT_MENU_ID => Some(TrayCommand::Quit),
                    _ => None,
                };
                if let Some(command) = command {
                    let _ = menu_command_tx.send(command);
                }
            }));
            TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
                let should_show = matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } | TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    }
                );
                if should_show {
                    let _ = command_tx.send(TrayCommand::Show);
                }
            }));

            let tray_icon = match load_icon().and_then(|icon| {
                TrayIconBuilder::new()
                    .with_tooltip("Miaominal")
                    .with_menu(Box::new(menu))
                    .with_menu_on_left_click(false)
                    .with_icon(icon)
                    .build()
                    .map_err(|error| error.to_string())
            }) {
                Ok(tray_icon) => tray_icon,
                Err(error) => {
                    log::warn!("failed to initialize system tray: {error}");
                    return Self::unavailable();
                }
            };
            if let Err(error) = tray_icon.set_visible(snapshot.visible) {
                log::warn!("failed to set system tray visibility: {error}");
            }
            Self {
                tray_icon: Some(tray_icon),
                show_item: Some(show_item),
                quit_item: Some(quit_item),
            }
        }

        fn unavailable() -> Self {
            Self {
                tray_icon: None,
                show_item: None,
                quit_item: None,
            }
        }

        pub(super) fn available(&self) -> bool {
            self.tray_icon.is_some()
        }

        pub(super) fn sync(&self, snapshot: TraySnapshot) {
            if let Some(item) = &self.show_item {
                item.set_text(snapshot.show_label);
            }
            if let Some(item) = &self.quit_item {
                item.set_text(snapshot.quit_label);
            }
            if let Some(tray_icon) = &self.tray_icon
                && let Err(error) = tray_icon.set_visible(snapshot.visible)
            {
                log::warn!("failed to update system tray visibility: {error}");
            }
        }
    }

    fn load_icon() -> Result<Icon, String> {
        let image = image::load_from_memory(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/generated/app-icon.png"
        )))
        .map_err(|error| format!("failed to decode tray icon: {error}"))?
        .into_rgba8();
        let (width, height) = image.dimensions();
        Icon::from_rgba(image.into_raw(), width, height)
            .map_err(|error| format!("failed to create tray icon: {error}"))
    }

    fn window_hwnd(window: &Window) -> Option<HWND> {
        let handle = raw_window_handle::HasWindowHandle::window_handle(window)
            .ok()?
            .as_raw();
        let RawWindowHandle::Win32(handle) = handle else {
            return None;
        };
        Some(HWND(handle.hwnd.get() as *mut core::ffi::c_void))
    }

    pub(super) fn hide_window(window: &Window) -> bool {
        let Some(hwnd) = window_hwnd(window) else {
            return false;
        };
        let _ = unsafe { ShowWindowAsync(hwnd, SW_HIDE) };
        true
    }

    pub(super) fn show_window(window: &Window) {
        let Some(hwnd) = window_hwnd(window) else {
            return;
        };
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindowAsync(hwnd, SW_SHOW);
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{QUIT_MENU_ID, SHOW_MENU_ID, TrayCommand, TraySnapshot};
    use gpui_kit::Window;
    use gtk::glib::ControlFlow;
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        thread,
        time::Duration,
    };
    use tokio::sync::mpsc::UnboundedSender;
    use tray_icon::{
        Icon, TrayIconBuilder,
        menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    };

    enum ThreadCommand {
        Sync(TraySnapshot),
        Shutdown,
    }

    pub(super) struct PlatformTray {
        command_tx: mpsc::Sender<ThreadCommand>,
        available: Arc<AtomicBool>,
        thread: Option<thread::JoinHandle<()>>,
    }

    impl PlatformTray {
        pub(super) fn new(
            snapshot: TraySnapshot,
            app_command_tx: UnboundedSender<TrayCommand>,
        ) -> Self {
            let (command_tx, command_rx) = mpsc::channel();
            let available = Arc::new(AtomicBool::new(false));
            let thread_available = available.clone();
            let thread = thread::Builder::new()
                .name("miaominal-system-tray".into())
                .spawn(move || {
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        run_tray_thread(snapshot, command_rx, app_command_tx, thread_available)
                    }));
                    if result.is_err() {
                        log::warn!("Linux system tray thread terminated unexpectedly");
                    }
                })
                .map_err(|error| {
                    log::warn!("failed to start Linux system tray thread: {error}");
                    error
                })
                .ok();
            Self {
                command_tx,
                available,
                thread,
            }
        }

        pub(super) fn available(&self) -> bool {
            self.available.load(Ordering::Acquire)
        }

        pub(super) fn sync(&self, snapshot: TraySnapshot) {
            let _ = self.command_tx.send(ThreadCommand::Sync(snapshot));
        }
    }

    impl Drop for PlatformTray {
        fn drop(&mut self) {
            let _ = self.command_tx.send(ThreadCommand::Shutdown);
            if let Some(thread) = self.thread.take()
                && thread.join().is_err()
            {
                log::warn!("Linux system tray thread panicked during shutdown");
            }
        }
    }

    fn run_tray_thread(
        snapshot: TraySnapshot,
        command_rx: mpsc::Receiver<ThreadCommand>,
        app_command_tx: UnboundedSender<TrayCommand>,
        available: Arc<AtomicBool>,
    ) {
        if let Err(error) = gtk::init() {
            log::warn!("failed to initialize GTK system tray support: {error}");
            return;
        }

        let show_item = MenuItem::with_id(SHOW_MENU_ID, &snapshot.show_label, true, None);
        let quit_item = MenuItem::with_id(QUIT_MENU_ID, &snapshot.quit_label, true, None);
        let separator = PredefinedMenuItem::separator();
        let menu = Menu::new();
        if let Err(error) = menu.append_items(&[&show_item, &separator, &quit_item]) {
            log::warn!("failed to build Linux system tray menu: {error}");
            return;
        }

        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let command = match event.id.as_ref() {
                SHOW_MENU_ID => Some(TrayCommand::Show),
                QUIT_MENU_ID => Some(TrayCommand::Quit),
                _ => None,
            };
            if let Some(command) = command {
                let _ = app_command_tx.send(command);
            }
        }));

        let tray_icon = match load_icon().and_then(|icon| {
            TrayIconBuilder::new()
                .with_tooltip("Miaominal")
                .with_menu(Box::new(menu))
                .with_icon(icon)
                .build()
                .map_err(|error| error.to_string())
        }) {
            Ok(tray_icon) => tray_icon,
            Err(error) => {
                log::warn!("failed to initialize Linux system tray: {error}");
                return;
            }
        };
        if let Err(error) = tray_icon.set_visible(snapshot.visible) {
            log::warn!("failed to set Linux system tray visibility: {error}");
        }
        available.store(true, Ordering::Release);

        let timer_available = Arc::clone(&available);
        gtk::glib::timeout_add_local(Duration::from_millis(50), move || {
            for command in command_rx.try_iter() {
                match command {
                    ThreadCommand::Sync(snapshot) => {
                        show_item.set_text(snapshot.show_label);
                        quit_item.set_text(snapshot.quit_label);
                        if let Err(error) = tray_icon.set_visible(snapshot.visible) {
                            log::warn!("failed to update Linux system tray visibility: {error}");
                        }
                    }
                    ThreadCommand::Shutdown => {
                        timer_available.store(false, Ordering::Release);
                        gtk::main_quit();
                        return ControlFlow::Break;
                    }
                }
            }
            ControlFlow::Continue
        });
        gtk::main();
        available.store(false, Ordering::Release);
    }

    fn load_icon() -> Result<Icon, String> {
        let image = image::load_from_memory(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/generated/app-icon.png"
        )))
        .map_err(|error| format!("failed to decode tray icon: {error}"))?
        .into_rgba8();
        let (width, height) = image.dimensions();
        Icon::from_rgba(image.into_raw(), width, height)
            .map_err(|error| format!("failed to create tray icon: {error}"))
    }

    pub(super) fn hide_window(_window: &Window) -> bool {
        false
    }

    pub(super) fn show_window(_window: &Window) {}
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use super::{TrayCommand, TraySnapshot};
    use gpui_kit::Window;
    use tokio::sync::mpsc::UnboundedSender;

    pub(super) struct PlatformTray;

    impl PlatformTray {
        pub(super) fn new(
            _snapshot: TraySnapshot,
            _command_tx: UnboundedSender<TrayCommand>,
        ) -> Self {
            Self
        }

        pub(super) fn available(&self) -> bool {
            false
        }

        pub(super) fn sync(&self, _snapshot: TraySnapshot) {}
    }

    pub(super) fn hide_window(_window: &Window) -> bool {
        false
    }

    pub(super) fn show_window(_window: &Window) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_exit_preserves_native_close_without_detached_windows() {
        assert_eq!(primary_exit_route(1), PrimaryExitRoute::NativeWindowClose);
        assert_eq!(primary_exit_route(2), PrimaryExitRoute::QuitApplication);
    }

    #[test]
    fn primary_close_plan_transfers_ownership_when_other_windows_remain() {
        for platform in [
            DesktopPlatform::Windows,
            DesktopPlatform::Linux,
            DesktopPlatform::MacOs,
            DesktopPlatform::Other,
        ] {
            for behavior in [
                WindowCloseBehavior::ExitApplication,
                WindowCloseBehavior::MinimizeToTray,
            ] {
                for tray_available in [false, true] {
                    assert_eq!(
                        primary_close_plan(true, behavior, platform, tray_available),
                        PrimaryClosePlan::TransferPrimaryAndCloseWindow
                    );
                }
            }
        }
        assert_eq!(
            primary_close_plan(
                false,
                WindowCloseBehavior::ExitApplication,
                DesktopPlatform::Linux,
                false
            ),
            PrimaryClosePlan::ApplyCloseAction(CloseAction::Exit)
        );
        assert_eq!(
            primary_close_plan(
                false,
                WindowCloseBehavior::MinimizeToTray,
                DesktopPlatform::Windows,
                true
            ),
            PrimaryClosePlan::ApplyCloseAction(CloseAction::HideToTray)
        );
        assert_eq!(
            primary_close_plan(
                false,
                WindowCloseBehavior::MinimizeToTray,
                DesktopPlatform::Linux,
                false
            ),
            PrimaryClosePlan::ApplyCloseAction(CloseAction::Minimize)
        );
    }

    #[test]
    fn close_action_preserves_direct_exit_on_every_platform() {
        for platform in [
            DesktopPlatform::Windows,
            DesktopPlatform::Linux,
            DesktopPlatform::MacOs,
            DesktopPlatform::Other,
        ] {
            assert_eq!(
                close_action(WindowCloseBehavior::ExitApplication, platform, true),
                CloseAction::Exit
            );
        }
    }

    #[test]
    fn windows_requires_an_available_tray_before_hiding() {
        assert_eq!(
            close_action(
                WindowCloseBehavior::MinimizeToTray,
                DesktopPlatform::Windows,
                true
            ),
            CloseAction::HideToTray
        );
        assert_eq!(
            close_action(
                WindowCloseBehavior::MinimizeToTray,
                DesktopPlatform::Windows,
                false
            ),
            CloseAction::Exit
        );
    }

    #[test]
    fn linux_uses_recoverable_minimization() {
        assert_eq!(
            close_action(
                WindowCloseBehavior::MinimizeToTray,
                DesktopPlatform::Linux,
                false
            ),
            CloseAction::Minimize
        );
    }

    #[test]
    fn unsupported_platforms_ignore_minimize_to_tray() {
        assert_eq!(
            close_action(
                WindowCloseBehavior::MinimizeToTray,
                DesktopPlatform::MacOs,
                true
            ),
            CloseAction::Exit
        );
        assert_eq!(
            close_action(
                WindowCloseBehavior::MinimizeToTray,
                DesktopPlatform::Other,
                true
            ),
            CloseAction::Exit
        );
    }
}
