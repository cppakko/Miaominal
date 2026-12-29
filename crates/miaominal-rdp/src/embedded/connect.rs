use super::{
    CertificatePrompt, Connection, Failure, Stage, Status, certificate, phase, phase_with_error,
};
use ironrdp::{
    connector::{
        self, ClientConnector, ClientConnectorState, ConnectionOutcome, ConnectionResult,
        Credentials,
        credssp::{CredsspAuth, CredsspSequence},
    },
    core::WriteBuf,
    pdu::{
        gcc::{ConnectionType, KeyboardType, RdpVersion},
        nego::SecurityProtocol,
        rdp::{capability_sets::MajorPlatformType, client_info::CompressionType},
    },
};
use ironrdp_tokio::{NetworkClient, TokioFramed};
use tokio::{
    net::TcpStream,
    sync::{mpsc, watch},
};

pub(super) type Stream = TokioFramed<ironrdp_tls::TlsStream<TcpStream>>;

// NTLM within CredSSP requires no secondary connections (including through SSH).
struct NoSideChannel;
impl NetworkClient for NoSideChannel {
    async fn send(
        &mut self,
        _: &connector::sspi::generator::NetworkRequest,
    ) -> connector::ConnectorResult<Vec<u8>> {
        Err(connector::general_err!(
            "Out-of-band authentication is disabled"
        ))
    }
}

/// EGFX handler using IronRDP's built-in software codecs (ClearCodec, Planar,
/// RemoteFX, RemoteFX Progressive, ZGFX) and ActiveStage compositor integration.
struct EgfxHandler;
impl ironrdp_egfx::client::GraphicsPipelineHandler for EgfxHandler {}

fn nla_failure(error: connector::ConnectorError) -> Failure {
    use connector::ConnectorErrorKind;
    use std::{error::Error as _, io};

    match error.kind() {
        ConnectorErrorKind::Credssp(sspi) => match sspi.nstatus {
            Some(status) => Failure::NlaStatus(status.0),
            None => Failure::NlaPackage(sspi.error_type as u32),
        },
        ConnectorErrorKind::AccessDenied => Failure::NlaDenied,
        _ => match error
            .source()
            .and_then(|source| source.downcast_ref::<io::Error>())
            .map(io::Error::kind)
        {
            Some(
                io::ErrorKind::UnexpectedEof
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::NotConnected,
            ) => Failure::NlaDisconnected,
            Some(io::ErrorKind::TimedOut) => Failure::Timeout(Stage::Authenticating),
            _ => Failure::At(Stage::Authenticating),
        },
    }
}

async fn negotiate(
    target: &Connection,
    state: &watch::Sender<Status>,
) -> Result<
    (
        ClientConnector,
        SecurityProtocol,
        TcpStream,
        ironrdp_tokio::ShouldUpgrade,
    ),
    Failure,
> {
    let tcp = phase(state, Stage::Transport, async {
        match target.listener {
            Some(listener) => TcpStream::connect(listener).await,
            None => TcpStream::connect((target.host.as_str(), target.port)).await,
        }
    })
    .await?;
    let local = tcp
        .local_addr()
        .map_err(|_| Failure::At(Stage::Transport))?;
    let _ = tcp.set_nodelay(true);
    let mut raw = TokioFramed::new(tcp);
    // Don't put the username into a cleartext X.224 cookie. The connector and
    // its reactivation factory never contain a copy of the user's password.
    let display = ironrdp::displaycontrol::client::DisplayControlClient::new(|_| Ok(Vec::new()));
    let gfx = ironrdp_egfx::client::GraphicsPipelineClient::new(Box::new(EgfxHandler), None);
    let mut connector = ClientConnector::new(config(target.desktop_size), local)
        .with_static_channel(
            ironrdp::dvc::DrdynvcClient::new()
                .with_max_transport_message_size(4 * 1024 * 1024)
                .with_dynamic_channel(display)
                .with_dynamic_channel(gfx),
        )
        .with_static_channel(super::clipboard::channel());
    let upgrade = phase(
        state,
        Stage::Negotiating,
        ironrdp_tokio::connect_begin(&mut raw, &mut connector),
    )
    .await?;
    let ClientConnectorState::EnhancedSecurityUpgrade { selected_protocol } = connector.state
    else {
        return Err(Failure::At(Stage::Negotiating));
    };
    let (tcp, pending) = raw.into_inner();
    if !matches!(
        selected_protocol,
        SecurityProtocol::HYBRID | SecurityProtocol::HYBRID_EX
    ) || !pending.is_empty()
    {
        return Err(Failure::At(Stage::Negotiating));
    }
    Ok((connector, selected_protocol, tcp, upgrade))
}

pub(super) async fn open(
    mut target: Connection,
    state: &watch::Sender<Status>,
    prompts: mpsc::Sender<CertificatePrompt>,
) -> Result<(Stream, ConnectionResult), Failure> {
    let mut approved = None;
    let (mut connector, selected_protocol, mut stream, public_key) = loop {
        let (mut connector, protocol, tcp, upgrade) = negotiate(&target, state).await?;
        match certificate::upgrade(tcp, &target, state, approved.take()).await? {
            certificate::Upgrade::Ready(tls, key) => {
                let _upgraded = ironrdp_tokio::mark_as_upgraded(upgrade, &mut connector);
                break (connector, protocol, TokioFramed::new(*tls), key);
            }
            certificate::Upgrade::Untrusted(challenge) => {
                approved = Some(challenge.confirm(&target, &prompts).await?);
            }
        }
    };
    drop(prompts);
    let name = connector::ServerName::new(target.host);
    let (domain, username) = match target.username.split_once('\\') {
        Some((domain, user)) => (Some(domain.to_owned()), user.to_owned()),
        None => (None, target.username),
    };
    connector.config.domain = domain;
    connector.config.credentials = Credentials::UsernamePassword {
        username: username.clone(),
        password: String::new(),
    };
    let credentials = Credentials::UsernamePassword {
        username,
        password: std::mem::take(&mut *target.password),
    };
    phase_with_error(
        state,
        Stage::Authenticating,
        async {
            let (sequence, request) = CredsspSequence::init(
                credentials,
                connector.config.domain.as_deref(),
                selected_protocol,
                name,
                public_key,
                CredsspAuth::Ntlm,
            )?;
            let completed = ironrdp_tokio::perform_credssp_with_context(
                &mut stream,
                &mut NoSideChannel,
                &mut WriteBuf::new(),
                sequence,
                request,
            )
            .await?;
            connector.complete_credssp(completed)
        },
        nla_failure,
    )
    .await?;
    let outcome = phase(state, Stage::Activating, async {
        let mut buffer = WriteBuf::new();
        loop {
            ironrdp_tokio::single_sequence_step(&mut stream, &mut connector, &mut buffer).await?;
            if let Some(outcome) = connector.state.take_outcome() {
                return Ok::<_, connector::ConnectorError>(outcome);
            }
        }
    })
    .await?;
    match outcome {
        ConnectionOutcome::Connected(result) => Ok((stream, result)),
        ConnectionOutcome::Redirected(_) => Err(Failure::Redirect),
    }
}

#[expect(deprecated, reason = "IronRDP Config requires the legacy audio field")]
fn config((width, height): (u16, u16)) -> connector::Config {
    connector::Config {
        credentials: Credentials::UsernamePassword {
            username: String::new(),
            password: String::new(),
        },
        domain: None,
        // enable_tls advertises the *legacy* TLS-only logon. HYBRID(_EX)
        // always requires a separate TLS upgrade before CredSSP.
        enable_tls: false,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_layout: 0,
        keyboard_functional_keys_count: 12,
        connection_type: ConnectionType::Lan,
        ime_file_name: String::new(),
        dig_product_id: String::new(),
        desktop_size: connector::DesktopSize { width, height },
        monitor_layout: None,
        bitmap: None,
        client_build: 0,
        client_name: "Miaominal".into(),
        client_dir: String::new(),
        platform: if cfg!(windows) {
            MajorPlatformType::WINDOWS
        } else if cfg!(target_os = "macos") {
            MajorPlatformType::MACINTOSH
        } else {
            MajorPlatformType::UNIX
        },
        enable_server_pointer: true,
        request_data: None,
        autologon: false,
        enable_audio_playback: false,
        enable_audio_capture: false,
        redirect_multiple_audio_devices: false,
        audio_playback_mode: Some(connector::AudioPlaybackMode::Disabled),
        compression_type: Some(CompressionType::Rdp61),
        pointer_software_rendering: false,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: true,
        rdp_version: RdpVersion::V5_PLUS,
        performance_flags: Default::default(),
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        hardware_id: None,
        license_cache: None,
        timezone_info: Default::default(),
        dynamic_time_zone: None,
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: ironrdp::pdu::rdp::capability_sets::RailSupportLevel::empty(),
    }
}
