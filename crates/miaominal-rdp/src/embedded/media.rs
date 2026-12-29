//! Optional media channels. Only enabled profiles advertise capture devices.
use super::Failure;
use ironrdp::{
    connector::ClientConnector,
    dvc::DrdynvcClient,
    pdu::PduResult,
    rdpsnd::client::{Rdpsnd, RdpsndDvcState},
    session::ActiveStage,
    svc::SvcMessage,
};
use ironrdp_rdpeai::client::RdpeaiClient;
use ironrdp_rdpsnd_native::{RdpeaiCaptureBackend, cpal::RdpsndBackend};
use miaominal_core::rdp::{RdpAudio, RdpPreferences};
use tokio::sync::mpsc;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
use ironrdp_rdpecam_native::MediaFoundationCamera as Camera;
#[cfg(target_os = "macos")]
use macos::Camera;

pub(super) async fn authorize(settings: RdpPreferences) -> Result<(), Failure> {
    #[cfg(target_os = "macos")]
    if settings.microphone {
        macos::authorize(false).await?;
    }
    #[cfg(target_os = "macos")]
    if settings.camera {
        macos::authorize(true).await?;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    if settings.camera {
        return Err(Failure::CameraUnavailable);
    }
    #[cfg(windows)]
    let _ = settings;
    Ok(())
}

pub(super) enum Packet {
    Audio(u32, Vec<SvcMessage>),
    #[cfg(any(windows, target_os = "macos"))]
    Video(u32, Vec<SvcMessage>),
}

impl Packet {
    /// Drop queued data if the peer closed the corresponding channel.
    pub(super) fn into_messages(self, stage: &ActiveStage) -> Option<Vec<SvcMessage>> {
        match self {
            Self::Audio(id, messages) => stage
                .get_dvc_by_channel_id::<RdpeaiClient>(id)
                .map(|_| messages),
            #[cfg(any(windows, target_os = "macos"))]
            Self::Video(id, messages) => stage
                .get_dvc_by_channel_id::<ironrdp_rdpecam::client::DeviceClient<Camera>>(id)
                .map(|_| messages),
        }
    }
}

fn enqueue(tx: &mpsc::Sender<Packet>, packet: Packet) -> PduResult<()> {
    tx.try_send(packet)
        .map_err(|_| ironrdp::pdu::pdu_other_err!("media queue unavailable"))
}

pub(super) fn attach(
    connector: &mut ClientConnector,
    channels: &mut DrdynvcClient,
    settings: RdpPreferences,
    tx: &mpsc::Sender<Packet>,
) -> Result<(), Failure> {
    if settings.audio == RdpAudio::Local {
        connector.attach_static_channel(Rdpsnd::new(Box::new(RdpsndBackend::new())));
        let audio = RdpsndDvcState::new(Box::new(RdpsndBackend::new()));
        channels.attach_dynamic_channel(audio.channel());
        channels.attach_dynamic_channel(audio.lossy_channel());
    }
    if settings.microphone {
        let tx = tx.clone();
        channels.attach_dynamic_channel(
            RdpeaiClient::new(
                Box::new(RdpeaiCaptureBackend::new()),
                Box::new(move |id, msgs| enqueue(&tx, Packet::Audio(id, msgs))),
            )
            .with_ordered_replies(),
        );
    }
    #[cfg(any(windows, target_os = "macos"))]
    if settings.camera {
        use ironrdp_rdpecam::{client::CameraRedirectionSession, pdu::DeviceDescriptor};
        let session = CameraRedirectionSession::new();
        let descriptor =
            DeviceDescriptor::new("Miaominal Camera".into(), "MiaominalCamera0".into())
                .map_err(|_| Failure::CameraUnavailable)?;
        let device = session
            .select_device(descriptor)
            .map_err(|_| Failure::CameraUnavailable)?;
        #[cfg(windows)]
        let factory = {
            let camera = ironrdp_rdpecam_native::enumerate_cameras()
                .ok()
                .and_then(|devices| devices.into_iter().next())
                .ok_or(Failure::CameraUnavailable)?;
            move || Some(Camera::new(camera.symbolic_link.clone()))
        };
        #[cfg(target_os = "macos")]
        let factory = || Some(Camera::default());
        let tx = tx.clone();
        let listener = device.listener(
            factory,
            std::sync::Arc::new(move |id, msgs| enqueue(&tx, Packet::Video(id, msgs))),
        );
        channels.attach_listener(listener);
        channels.attach_dynamic_channel(
            session
                .enumeration_client(vec![device])
                .map_err(|_| Failure::CameraUnavailable)?,
        );
    }
    Ok(())
}
