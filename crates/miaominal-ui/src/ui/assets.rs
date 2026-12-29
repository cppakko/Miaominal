use gpui_kit::component::{Icon, IconNamed};
use gpui_kit::{App, AssetSource, IntoElement, RenderOnce, Result, SharedString, Window};
use rust_embed::RustEmbed;
use std::borrow::Cow;

#[derive(RustEmbed)]
#[folder = "../../assets"]
#[include = "icons/**/*.svg"]
#[include = "miaominal_icon.svg"]
struct CustomAssets;

pub struct AppAssets;

gpui_kit::assets::icon_assets!(
    EmptyStateIcons,
    [
        Activity,
        AtSign,
        Bookmark,
        Clock,
        CodeXml,
        Headphones,
        Keyboard,
        MessageSquareText,
        ShieldCheck,
        Type
    ]
);

pub(in crate::ui) fn terminal_icon() -> Icon {
    Icon::default().data(include_bytes!("assets/terminal.svg"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, IntoElement)]
pub enum AppIcon {
    ArrowUpDown,
    Computer,
    Rdp,
    ChevronDown,
    ChevronLeft,
    ChevronUp,
    CornerLeftUp,
    Download,
    FingerPrint,
    Forward,
    FolderSymlink,
    Key,
    LaptopMinimal,
    Lock,
    Miaominal,
    Sparkles,
    FolderOpen,
    Notebook,
    Settings,
    Close,
    Maximize,
    Restore,
    Minimize,
    Grid,
    List,
    Edit,
    Plus,
    File,
    Folder,
    Upload,
    Pause,
    Play,
    Trash,
    Rotate,
    Eye,
    EyeOff,
    Check,
    Next,
    Vault,
    Search,
    Filter,
    PanelLeft,
    PanelRight,
    MoreHorizontal,
    Radio,
    Sliders,
    Send,
    Copy,
    Paperclip,
}

impl IconNamed for AppIcon {
    #[allow(deprecated)]
    fn path(self) -> SharedString {
        match self {
            Self::ArrowUpDown => "icons/arrow-up-down.svg",
            Self::Vault => "icons/vault.svg",
            Self::FolderOpen => "icons/folder-open.svg",
            Self::Computer => "icons/computer.svg",
            Self::Rdp => "icons/rdp.svg",
            Self::ChevronDown => "icons/chevron-down.svg",
            Self::ChevronLeft => "icons/chevron-left.svg",
            Self::ChevronUp => "icons/chevron-up.svg",
            Self::CornerLeftUp => "icons/corner-left-up.svg",
            Self::Download => "icons/download.svg",
            Self::Sparkles => "icons/sparkles.svg",
            Self::FingerPrint => "icons/fingerprint-pattern.svg",
            Self::Forward => "icons/forward.svg",
            Self::FolderSymlink => "icons/folder-symlink.svg",
            Self::Key => "icons/key-round.svg",
            Self::LaptopMinimal => "icons/laptop-minimal.svg",
            Self::Lock => "icons/lock.svg",
            Self::Miaominal => "miaominal_icon.svg",
            Self::Notebook => "icons/notebook-pen.svg",
            Self::Settings => "icons/settings.svg",
            Self::Close => "icons/x.svg",
            Self::Maximize => "icons/maximize.svg",
            Self::Restore => "icons/minimize-2.svg",
            Self::Minimize => "icons/minus.svg",
            Self::Grid => "icons/grid-2x2.svg",
            Self::List => "icons/list.svg",
            Self::Edit => "icons/pencil.svg",
            Self::Plus => "icons/plus.svg",
            Self::File => "icons/file.svg",
            Self::Folder => "icons/folder.svg",
            Self::Upload => "icons/upload.svg",
            Self::Pause => "icons/pause.svg",
            Self::Play => "icons/play.svg",
            Self::Trash => "icons/trash-2.svg",
            Self::Rotate => "icons/rotate-ccw.svg",
            Self::Eye => "icons/eye.svg",
            Self::EyeOff => "icons/eye-off.svg",
            Self::Check => "icons/check.svg",
            Self::Next => "icons/chevron-right.svg",
            Self::Search => "icons/search.svg",
            Self::Filter => "icons/funnel.svg",
            Self::PanelLeft => "icons/panel-left.svg",
            Self::PanelRight => "icons/panel-right.svg",
            Self::MoreHorizontal => "icons/ellipsis.svg",
            Self::Radio => "icons/radio.svg",
            Self::Sliders => "icons/sliders-horizontal.svg",
            Self::Send => "icons/send.svg",
            Self::Copy => "icons/copy.svg",
            Self::Paperclip => "icons/paperclip.svg",
        }
        .into()
    }
}

impl RenderOnce for AppIcon {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        Icon::from(self)
    }
}

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.is_empty() {
            return Ok(None);
        }

        if let Some(file) = CustomAssets::get(path) {
            return Ok(Some(file.data));
        }
        if let Some(icon) = EmptyStateIcons.load(path)? {
            return Ok(Some(icon));
        }

        let bundled = gpui_kit::assets::Assets;
        match bundled.load(path) {
            Ok(data) => Ok(data),
            Err(_) => Ok(None),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items: Vec<SharedString> = CustomAssets::iter()
            .filter_map(|entry| entry.starts_with(path).then(|| entry.into()))
            .collect();
        items.extend(EmptyStateIcons.list(path)?);

        let bundled = gpui_kit::assets::Assets;
        if let Ok(mut extra) = bundled.list(path) {
            items.append(&mut extra);
        }

        items.sort();
        items.dedup();
        Ok(items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_state_icons_are_available_in_the_app_bundle() {
        use gpui_kit::assets::IconName;
        for icon in [
            IconName::Activity,
            IconName::AtSign,
            IconName::Bookmark,
            IconName::Clock,
            IconName::CodeXml,
            IconName::Headphones,
            IconName::Keyboard,
            IconName::MessageSquareText,
            IconName::ShieldCheck,
            IconName::Type,
            IconName::Network,
            IconName::SquareTerminal,
            IconName::User,
            IconName::TriangleAlert,
            IconName::Bell,
        ] {
            let path = icon.path();
            assert!(AppAssets.load(&path).unwrap().is_some(), "Missing {path}");
        }
    }

    #[test]
    fn rdp_icon_is_bundled() {
        let path = AppIcon::Rdp.path();
        let svg = AppAssets.load(path.as_ref()).unwrap().unwrap();
        assert!(std::str::from_utf8(&svg).unwrap().contains("<svg"));
    }

    #[test]
    fn radio_icon_loads_embedded_svg() {
        let path = AppIcon::Radio.path();
        let bytes = AppAssets
            .load(path.as_ref())
            .expect("asset lookup should succeed")
            .expect("radio icon SVG should be embedded");
        let svg = std::str::from_utf8(bytes.as_ref()).expect("radio icon should be valid UTF-8");
        assert!(svg.contains("<svg") && svg.contains("<circle"));
    }
}
