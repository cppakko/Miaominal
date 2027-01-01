use gpui_kit::{App, ExternalPaths, Global};
use std::{fmt, path::Path};

// Wayland transports a tab as a synthetic file. Query the live drag so that
// cancellation and completion immediately stop filtering its token.
pub(in crate::ui) struct TabDragTokenReader(pub(in crate::ui) fn(&App) -> Option<&Path>);

impl Global for TabDragTokenReader {}

pub(in crate::ui) fn is_internal_tab_drag_paths(paths: &ExternalPaths, cx: &App) -> bool {
    let [path] = paths.paths() else {
        return false;
    };
    cx.try_global::<TabDragTokenReader>()
        .and_then(|reader| (reader.0)(cx))
        == Some(path.as_path())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct TabId(usize);

impl TabId {
    pub(crate) const fn new(raw: usize) -> Self {
        Self(raw)
    }

    pub(crate) const fn raw(self) -> usize {
        self.0
    }
}

impl fmt::Display for TabId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabKindTag {
    Agent,
    Hosts,
    Session,
    Sftp,
    LocalTerminal,
    /// Telnet terminal: a remote session without SSH sidecars (SFTP,
    /// monitoring, agent, forwarding).
    Telnet,
    /// A window-bound desktop, never a terminal pane or an SSH sidecar.
    #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
    Desktop,
}

#[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum DesktopSource {
    #[cfg(feature = "embedded-rdp")]
    Rdp(miaominal_services::embedded_rdp::DesktopSource),
    #[cfg(feature = "embedded-vnc")]
    Vnc(miaominal_services::embedded_vnc::DesktopSource),
}

#[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
impl DesktopSource {
    pub(in crate::ui) fn profile_id(&self) -> &str {
        match self {
            #[cfg(feature = "embedded-rdp")]
            Self::Rdp(source) => &source.profile_id,
            #[cfg(feature = "embedded-vnc")]
            Self::Vnc(source) => &source.profile_id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabPlacement {
    TopLevel,
    WorkspacePane { owner: TabId, pane: PaneId },
    SessionSidecar { owner: TabId },
    Background,
}

impl TabPlacement {
    pub(crate) fn owner(self) -> Option<TabId> {
        match self {
            Self::WorkspacePane { owner, .. } | Self::SessionSidecar { owner } => Some(owner),
            Self::TopLevel | Self::Background => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SplitAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SplitDirection {
    Up,
    Down,
    Left,
    Right,
}

impl SplitDirection {
    pub fn axis(self) -> SplitAxis {
        match self {
            Self::Left | Self::Right => SplitAxis::Horizontal,
            Self::Up | Self::Down => SplitAxis::Vertical,
        }
    }

    pub fn places_new_before(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PaneId(pub usize);

impl PaneId {
    pub fn raw(self) -> usize {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerminalWorkspaceRequest {
    OpenSearch,
    Split(SplitDirection),
    ClosePane,
}
