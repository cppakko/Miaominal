use super::*;
use crate::ui::utils::format_byte_size;
use gpui_kit::component::{WindowExt, notification::Notification};
use miaominal_services::embedded_rdp::{
    Button as RemoteButton, ClipboardAction, ClipboardError, ClipboardResult, DownloadTarget,
    Input as RemoteInput, Upload,
};
use std::time::Duration;

#[cfg(target_os = "macos")]
mod macos;

#[derive(Default)]
pub(super) struct Clipboard {
    poll: Option<Task<()>>,
    listener: Option<Task<()>>,
    last: Option<Zeroizing<String>>,
    revision: Option<u64>,
    #[cfg(target_os = "macos")]
    press: Option<macos::Press>,
    #[cfg(target_os = "macos")]
    promise: Option<macos::Promise>,
    destination: Option<Task<()>>,
    progress: Option<String>,
    #[cfg(not(target_os = "macos"))]
    pending: Option<(Vec<String>, tokio::sync::mpsc::Sender<DownloadTarget>)>,
    pub(super) drag_origin: Option<(u16, u16)>,
}

pub(super) enum Transfer {
    Upload(u16, u16),
    Download(Option<(u16, u16)>),
}

// Avoid repeatedly reading large images or triggering delayed rendering.
fn revision() -> Option<u64> {
    #[cfg(target_os = "macos")]
    return Some(objc2_app_kit::NSPasteboard::generalPasteboard().changeCount() as u64);
    #[cfg(windows)]
    {
        // SAFETY: no arguments or pointers. Zero indicates unavailable.
        let n = unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() };
        return (n != 0).then_some(n.into());
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    None
}

fn plain_text(item: Option<ClipboardItem>) -> Option<Zeroizing<String>> {
    // ClipboardItem::text() may include the string representation of file paths.
    let mut entries = item?.into_entries().into_iter();
    match (entries.next(), entries.next()) {
        (Some(ClipboardEntry::String(text)), None) => Some(Zeroizing::new(text.into_text())),
        _ => None,
    }
}

fn progress_label(written: u64, total: Option<u64>, rate: u64) -> String {
    let progress = match total {
        Some(total) if total > 0 => format!(
            "{}% · {}",
            u128::from(written) * 100 / u128::from(total),
            format_byte_size(Some(total))
        ),
        _ => format_byte_size(Some(written)).to_string(),
    };
    format!("{progress} · {}/s", format_byte_size(Some(rate)))
}

struct FileDrag;
struct DragPreview(Point<Pixels>);
impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .left(self.0.x + px(14.))
            .top(self.0.y + px(12.))
            .rounded_md()
            .px_2()
            .py_1()
            .shadow_md()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_sm()
            .whitespace_nowrap()
            .child(tr("rdp.desktop.drag_pending"))
    }
}

impl Desktop {
    pub(super) fn transfer_hint(&self, transfer: &Transfer) -> String {
        match transfer {
            Transfer::Upload(..) => tr("rdp.desktop.uploading"),
            Transfer::Download(_) => self.clipboard.progress.clone().unwrap_or_else(|| {
                if self.clipboard.promised() {
                    tr("rdp.desktop.wait_drop")
                } else {
                    tr("rdp.desktop.file_info")
                }
            }),
        }
    }

    // Explicit menu downloads and platforms without native file promises
    // use a folder picker. Closing it drops the sender without requesting data.
    fn choose_destination(
        &mut self,
        names: Vec<String>,
        targets: tokio::sync::mpsc::Sender<DownloadTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .set_title(tr("sftp.dialogs.download_folder_title"));
        self.clipboard.destination = Some(cx.spawn_in(window, async move |_, _| {
            if let Some(dir) = dialog.pick_folder().await {
                for (index, name) in names.into_iter().enumerate() {
                    if targets
                        .try_send(DownloadTarget::new(index, dir.path().join(name), |_| {}))
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }));
    }

    fn receive_offer(
        &mut self,
        names: Vec<String>,
        targets: tokio::sync::mpsc::Sender<DownloadTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.transfer {
            Some(Transfer::Download(None)) => self.choose_destination(names, targets, window, cx),
            Some(Transfer::Download(Some(_))) => {
                #[cfg(target_os = "macos")]
                {
                    self.clipboard.promise = self
                        .clipboard
                        .press
                        .take()
                        .and_then(|press| press.begin(window, &names, targets));
                    cx.stop_active_drag(window);
                }
                #[cfg(not(target_os = "macos"))]
                {
                    if cx.has_active_drag() {
                        self.clipboard.pending = Some((names, targets));
                    } else {
                        self.choose_destination(names, targets, window, cx);
                    }
                }
            }
            _ => return,
        }
        cx.emit(DesktopEvent::ChromeChanged);
        cx.notify();
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn release_file_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((names, targets)) = self.clipboard.pending.take() {
            self.choose_destination(names, targets, window, cx);
        }
    }
}

impl Clipboard {
    pub(super) fn press(&mut self, origin: (u16, u16), _window: &Window) {
        self.drag_origin = Some(origin);
        #[cfg(target_os = "macos")]
        {
            self.press = macos::Press::capture(_window);
        }
    }

    pub(super) fn mouse_up(&mut self) {
        self.drag_origin = None;
        #[cfg(target_os = "macos")]
        {
            self.press = None;
        }
    }

    fn promised(&self) -> bool {
        if self.destination.is_some() {
            return true;
        }
        #[cfg(target_os = "macos")]
        {
            self.promise.is_some()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }
}

impl Desktop {
    pub(super) fn cancel_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.session.as_mut() {
            session.cancel_clipboard();
        }
        self.clipboard = Clipboard::default();
        if self.transfer.take().is_some() {
            cx.emit(DesktopEvent::ChromeChanged);
            cx.notify();
        }
    }

    pub(super) fn pause_clipboard(&mut self, cx: &mut Context<Self>) {
        // Finder can become key before the last chunk arrives. Continue only
        // the already authorized file download, never text sync or uploads.
        if self.active
            && self.clipboard.promised()
            && matches!(self.transfer, Some(Transfer::Download(_)))
        {
            self.clipboard.poll = None;
            self.clipboard.last = None;
            return;
        }
        self.cancel_clipboard(cx);
    }

    fn clipboard_focused(&self, window: &Window) -> bool {
        self.captured && self.foreground(window) && self.focus.is_focused(window)
    }

    pub(super) fn sync_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.preferences().clipboard || self.session.is_none() || self.clipboard.poll.is_some()
        {
            return;
        }
        self.poll_clipboard(window, cx);
        self.clipboard.poll = Some(cx.spawn_in(window, async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if view
                    .update_in(cx, |this, window, cx| this.poll_clipboard(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn poll_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.clipboard_focused(window) || self.transfer.is_some() {
            return;
        }
        let revision = revision();
        let first = self.clipboard.listener.is_none();
        if !first && revision.is_some() && revision == self.clipboard.revision {
            return;
        }
        self.clipboard.revision = revision;
        let text = plain_text(cx.read_from_clipboard());
        if !first && self.clipboard.last == text {
            return;
        }
        self.clipboard.last = text.clone();
        self.listen(ClipboardAction::Sync(text), window, cx);
    }

    fn listen(&mut self, action: ClipboardAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let mut events = session.clipboard(action);
        let generation = self.generation;
        self.clipboard.listener = Some(cx.spawn_in(window, async move |view, cx| {
            while let Some(event) = events.recv().await {
                let keep = view
                    .update_in(cx, |this, window, cx| {
                        let completing_promise = this.clipboard.promised()
                            && matches!(this.transfer, Some(Transfer::Download(_)))
                            && matches!(
                                &event,
                                Ok(ClipboardResult::Progress { .. } | ClipboardResult::Finished)
                                    | Err(_)
                            );
                        if generation != this.generation
                            || !(this.clipboard_focused(window) || completing_promise)
                        {
                            return false;
                        }
                        match event {
                            Ok(ClipboardResult::Received(mut text)) => {
                                // A local copy made while waiting for the server wins.
                                if plain_text(cx.read_from_clipboard()) != this.clipboard.last {
                                    this.poll_clipboard(window, cx);
                                    return false;
                                }
                                this.clipboard.last = Some(text.clone());
                                cx.write_to_clipboard(ClipboardItem::new_string(std::mem::take(
                                    &mut *text,
                                )));
                                this.clipboard.revision = revision();
                            }
                            Ok(ClipboardResult::CopySelection) => {
                                if let Some(Transfer::Download(origin)) = this.transfer {
                                    this.file_shortcut(origin, 0x2e, window, cx);
                                }
                            }
                            Ok(ClipboardResult::PasteFiles) => {
                                if let Some(Transfer::Upload(x, y)) = this.transfer {
                                    this.file_shortcut(Some((x, y)), 0x2f, window, cx);
                                }
                            }
                            Ok(ClipboardResult::FileList { names, targets }) => {
                                this.receive_offer(names, targets, window, cx);
                            }
                            Ok(ClipboardResult::Progress {
                                written,
                                total,
                                rate,
                            }) => {
                                this.clipboard.progress =
                                    Some(progress_label(written, total, rate));
                                cx.emit(DesktopEvent::ChromeChanged);
                                cx.notify();
                            }
                            Ok(ClipboardResult::Finished) => {
                                this.end_transfer(window, cx);
                                return false;
                            }
                            Err(error) => {
                                let transferring = this.transfer.is_some();
                                if transferring || error == ClipboardError::TooLarge {
                                    window.push_notification(
                                        Notification::warning(tr(match error {
                                            ClipboardError::TooLarge => {
                                                "rdp.desktop.text_too_large"
                                            }
                                            ClipboardError::Unavailable => {
                                                "rdp.desktop.clipboard_unavailable"
                                            }
                                            ClipboardError::InvalidFiles
                                            | ClipboardError::NoText => "rdp.desktop.invalid_files",
                                            ClipboardError::Timeout => "rdp.desktop.files_timeout",
                                            ClipboardError::FileTooLarge => {
                                                "rdp.desktop.file_too_large"
                                            }
                                            ClipboardError::Exists => "rdp.desktop.file_exists",
                                            ClipboardError::NoSpace => "rdp.desktop.no_space",
                                            ClipboardError::FileIo => "rdp.desktop.files_failed",
                                        })),
                                        cx,
                                    );
                                }
                                if transferring {
                                    this.end_transfer(window, cx);
                                    return false;
                                }
                            }
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    fn file_shortcut(
        &mut self,
        target: Option<(u16, u16)>,
        key: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A standalone Alt release activates Explorer's menu bar. Chord it
        // with Ctrl before releasing modifiers for an Option drag.
        if self.modifiers.alt && !self.modifiers.control {
            self.send(RemoteInput::Key(0x1d, true), window, cx);
            self.send(RemoteInput::Key(0x38, false), window, cx);
        }
        self.send(RemoteInput::Release, window, cx);
        self.physical_modifiers = Modifiers::default();
        self.modifiers = Modifiers::default();
        self.buttons = 0;
        self.pressed_keys.clear();
        if let Some((x, y)) = target {
            for down in [true, false] {
                self.send(
                    RemoteInput::Button(RemoteButton::Left, down, x, y),
                    window,
                    cx,
                );
            }
        }
        for (code, down) in [(0x1d, true), (key, true), (key, false), (0x1d, false)] {
            self.send(RemoteInput::Key(code, down), window, cx);
        }
    }

    fn clear_destination(&mut self) {
        self.clipboard.destination = None;
        self.clipboard.progress = None;
        #[cfg(target_os = "macos")]
        {
            self.clipboard.promise = None;
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.clipboard.pending = None;
        }
    }

    pub(super) fn end_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.transfer, Some(Transfer::Download(Some(_)))) && !self.clipboard.promised()
        {
            cx.stop_active_drag(window);
        }
        self.clear_destination();
        self.clipboard.mouse_up();
        self.transfer = None;
        if self.clipboard_focused(window) {
            self.listen(ClipboardAction::Sync(None), window, cx);
        } else {
            self.pause_clipboard(cx);
        }
        cx.emit(DesktopEvent::ChromeChanged);
        cx.notify();
    }

    pub(super) fn download_selection(
        &mut self,
        origin: Option<(u16, u16)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.preferences().clipboard
            || !self.clipboard_focused(window)
            || self.session.is_none()
        {
            return;
        }
        self.clear_destination();
        self.transfer = Some(Transfer::Download(origin));
        self.listen(ClipboardAction::Download, window, cx);
        cx.emit(DesktopEvent::ChromeChanged);
        cx.notify();
    }

    pub(super) fn bind_files(
        &self,
        area: Stateful<Div>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if !self.preferences().clipboard {
            return area;
        }
        let start = cx.weak_entity();
        let area = area.on_drop::<ExternalPaths>(cx.listener(
            |this, paths: &ExternalPaths, window, cx| {
                if paths.paths().is_empty()
                    || crate::ui::contracts::workspace::is_internal_tab_drag_paths(paths, cx)
                {
                    return;
                }
                let Some((x, y)) = this
                    .viewport
                    .get()
                    .and_then(|v| v.remote(window.mouse_position(), false))
                else {
                    return;
                };
                if !this.active || this.session.is_none() {
                    return;
                }
                window.activate_window();
                this.clear_destination();
                this.transfer = Some(Transfer::Upload(x, y));
                this.capture(window, cx);
                let paths = paths.paths().to_vec();
                cx.emit(DesktopEvent::ChromeChanged);
                cx.notify();
                let open = cx
                    .background_executor()
                    .spawn(async move { Upload::open(&paths) });
                this.clipboard.listener = Some(cx.spawn_in(window, async move |view, cx| {
                    let result = open.await;
                    // A drop from Finder may arrive before the corresponding
                    // window activation notification. Blur cancels this task.
                    for _ in 0..20 {
                        if view
                            .update_in(cx, |this, window, _| this.clipboard_focused(window))
                            .unwrap_or(true)
                        {
                            break;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(25))
                            .await;
                    }
                    let _ = view.update_in(cx, |this, window, cx| {
                        if !this.clipboard_focused(window)
                            || !matches!(this.transfer, Some(Transfer::Upload(..)))
                        {
                            this.end_transfer(window, cx);
                            return;
                        }
                        match result {
                            Ok(files) => this.listen(ClipboardAction::Upload(files), window, cx),
                            Err(_) => {
                                window.push_notification(
                                    Notification::warning(tr("rdp.desktop.invalid_files")),
                                    cx,
                                );
                                this.end_transfer(window, cx);
                            }
                        }
                    });
                }));
            },
        ));
        // Track the press even if the modifier and click arrived in the
        // same frame, before the Alt-specific drag listener was rendered.
        area.on_click(|_, _, _| {}).when(
            window.modifiers().alt || self.clipboard.drag_origin.is_some(),
            |area| {
                area.on_drag(FileDrag, move |_, offset, window, cx| {
                    let _ = start.update(cx, |this, cx| {
                        if let Some(origin) = this.clipboard.drag_origin.take() {
                            this.download_selection(Some(origin), window, cx);
                        }
                    });
                    cx.new(|_| DragPreview(offset))
                })
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{ClipboardEntry, ClipboardItem, ExternalPaths, plain_text, progress_label};

    #[test]
    fn progress_handles_large_and_unknown_sizes() {
        assert_eq!(
            progress_label(1 << 32, Some(1 << 33), 1 << 20),
            "50% · 8.0 GB · 1.0 MB/s"
        );
        assert_eq!(progress_label(4096, None, 512), "4.0 KB · 512 B/s");
        assert_eq!(progress_label(0, Some(0), 0), "0 B · 0 B/s");
        assert!(progress_label(1 << 61, Some(1 << 62), 0).starts_with("50%"));
    }

    #[test]
    fn text_sync_never_stringifies_file_paths() {
        let mut item = ClipboardItem::new_string("plain".into());
        assert_eq!(plain_text(Some(item.clone())).unwrap().as_str(), "plain");
        item.entries
            .push(ClipboardEntry::ExternalPaths(ExternalPaths::default()));
        assert!(plain_text(Some(item)).is_none());
        assert!(plain_text(None).is_none());
    }
}
