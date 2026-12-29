//! The workspace owns SSH prompts. Each desktop owns its own forward.
use super::*;
use crate::ui::contracts::TabId;
use miaominal_services::{RdpConnectionMode, RdpSessionSnapshot, embedded_rdp::DesktopTarget};

type TrackPrompt = dyn Fn(RdpSessionSnapshot, &mut App) -> bool;
type ReleasePrompt = dyn Fn(&str, &mut App);

pub(super) struct DesktopWorkspace {
    pub(super) tab_id: TabId,
    pub(super) service: RdpService,
    track: Box<TrackPrompt>,
    release: Box<ReleasePrompt>,
}

impl Desktop {
    pub(in crate::ui) fn bind_workspace(
        &mut self,
        tab_id: TabId,
        service: RdpService,
        track: impl Fn(RdpSessionSnapshot, &mut App) -> bool + 'static,
        release: impl Fn(&str, &mut App) + 'static,
        cx: &mut App,
    ) {
        self.close_tunnel(cx);
        self.workspace = Some(DesktopWorkspace {
            tab_id,
            service,
            track: Box::new(track),
            release: Box::new(release),
        });
    }

    pub(super) fn open_tunnel(
        &mut self,
        profile: &DesktopTarget,
        cx: &mut Context<Self>,
    ) -> Result<Option<String>, Failure> {
        if profile.mode != RdpConnectionMode::SshTunnel {
            return Ok(None);
        }
        let workspace = self.workspace.as_ref().ok_or(Failure::Tunnel)?;
        let snapshot = workspace
            .service
            .launch_tunnel(profile)
            .map_err(|_| Failure::Tunnel)?;
        let id = snapshot.id().to_owned();
        if !(workspace.track)(snapshot, cx) {
            workspace.service.forget(&id);
            return Err(Failure::Tunnel);
        }
        self.tunnel = Some(id.clone());
        cx.emit(DesktopEvent::Status(tr("rdp.connecting_tunnel")));
        Ok(Some(id))
    }

    pub(super) fn close_tunnel(&mut self, cx: &mut App) {
        if let (Some(id), Some(workspace)) = (self.tunnel.take(), self.workspace.as_ref()) {
            workspace.service.forget(&id);
            (workspace.release)(&id, cx);
        }
    }
}
