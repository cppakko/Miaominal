use super::{Connection, Failure, Stage, Status, phase};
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
use ironrdp_tls::CertificateValidation;
use ironrdp_tokio::{NetworkClient, TokioFramed};
use tokio::{net::TcpStream, sync::watch};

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

pub(super) async fn open(
    mut target: Connection,
    state: &watch::Sender<Status>,
) -> Result<(Stream, ConnectionResult), Failure> {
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
    let mut connector = ClientConnector::new(config(), local)
        .with_static_channel(
            ironrdp::dvc::DrdynvcClient::new()
                .with_max_transport_message_size(64 * 1024)
                .with_dynamic_channel(display),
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
    let (tls, cert) = phase(
        state,
        Stage::Verifying,
        ironrdp_tls::upgrade_with_certificate_validation(
            tcp,
            &target.host,
            CertificateValidation::Strict,
        ),
    )
    .await?;
    let public_key = ironrdp_tls::extract_tls_server_public_key(&cert)
        .ok_or(Failure::At(Stage::Verifying))?
        .to_vec();
    let _upgraded = ironrdp_tokio::mark_as_upgraded(upgrade, &mut connector);
    let mut stream = TokioFramed::new(tls);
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
    phase(state, Stage::Authenticating, async {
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
    })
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
fn config() -> connector::Config {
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
        desktop_size: connector::DesktopSize {
            width: 1920,
            height: 1080,
        },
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
        pointer_software_rendering: true,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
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
