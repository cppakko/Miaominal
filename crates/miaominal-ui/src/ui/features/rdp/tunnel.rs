//! Each connection attempt leases its own loopback listener. The controller
//! handles SSH prompts, while the desktop owns the lifetime of the lease.
use super::*;
use crate::ui::{contracts::workspace::TabId, features::session::SessionController};
use miaominal_core::profile::{RdpConnectionMode, SessionProfile};

pub(super) struct PromptOwner {
    session: WeakEntity<SessionController>,
    id: TabId,
}

pub(super) struct Tunnel {
    id: String,
    service: RdpService,
    session: WeakEntity<SessionController>,
}

impl Desktop {
    pub(in crate::ui) fn set_prompt_owner(
        &mut self,
        session: WeakEntity<SessionController>,
        id: TabId,
    ) {
        self.prompts = Some(PromptOwner { session, id });
    }

    pub(super) fn open_tunnel(
        &mut self,
        profile: &SessionProfile,
        service: &RdpService,
        cx: &mut Context<Self>,
    ) -> Result<Option<String>, Failure> {
        if !profile
            .rdp
            .as_ref()
            .is_some_and(|r| r.connection_mode == RdpConnectionMode::SshTunnel)
        {
            return Ok(None);
        }
        let prompts = self.prompts.as_ref().ok_or(Failure::Tunnel)?;
        let session = prompts.session.upgrade().ok_or(Failure::Tunnel)?;
        let snapshot = service
            .launch_tunnel(&profile.id)
            .map_err(|_| Failure::Tunnel)?;
        let id = snapshot.id().to_owned();
        self.tunnel = Some(Tunnel {
            id: id.clone(),
            service: service.clone(),
            session: prompts.session.clone(),
        });
        session.update(cx, |session, cx| {
            session.track_desktop_tunnel(prompts.id, snapshot, cx)
        });
        cx.emit(DesktopEvent::Status(tr("rdp.connecting_tunnel")));
        Ok(Some(id))
    }

    pub(super) fn close_tunnel(&mut self, cx: &mut App) {
        if let Some(tunnel) = self.tunnel.take() {
            if tunnel
                .session
                .update(cx, |session, cx| {
                    session.forget_desktop_tunnel(&tunnel.id, cx)
                })
                .is_err()
            {
                tunnel.service.forget(&tunnel.id);
            }
        }
    }
}
