use super::*;
use ironrdp::connector::sspi::{
    AuthIdentity, Username,
    credssp::{
        CredSspServer, CredentialsProxy, EarlyUserAuthResult, NStatusCode, ServerMode, ServerState,
        TsRequest,
    },
    ntlm::NtlmConfig,
};
use std::io;

struct LocalAccount(AuthIdentity);

impl CredentialsProxy for LocalAccount {
    type AuthenticationData = AuthIdentity;

    fn auth_data_by_user(&mut self, username: &Username) -> io::Result<AuthIdentity> {
        assert_eq!(username, &self.0.username);
        Ok(self.0.clone())
    }

    fn auth_data(&mut self) -> io::Result<Vec<AuthIdentity>> {
        Ok(vec![self.0.clone()])
    }
}

type Tls = tokio_rustls::server::TlsStream<tokio::net::TcpStream>;

async fn read_request(tls: &mut Tls) -> TsRequest {
    let mut bytes = vec![0; 4];
    tls.read_exact(&mut bytes).await.unwrap();
    bytes.resize(TsRequest::read_length(bytes.as_slice()).unwrap(), 0);
    tls.read_exact(&mut bytes[4..]).await.unwrap();
    TsRequest::from_buffer(&bytes).unwrap()
}

async fn send_reply(tls: &mut Tls, reply: TsRequest) {
    let mut bytes = Vec::new();
    reply.encode_ts_request(&mut bytes).unwrap();
    tls.write_all(&bytes).await.unwrap();
}

async fn begin(
    listener: &TcpListener,
    server: &TlsAcceptor,
    protocol: SecurityProtocol,
    username: &str,
) -> (Session, Updates, Tls) {
    let connection = Connection::new(
        "desktop.invalid",
        3389,
        username,
        Zeroizing::new(" fixture-测试! ".into()),
    )
    .unwrap()
    .via_loopback(listener.local_addr().unwrap())
    .unwrap();
    let (session, mut updates) = Session::start(&Handle::current(), connection);
    assert!(accept_tls(listener, server, protocol).await.is_err());
    loop {
        match updates.next().await.unwrap() {
            Update::Certificate(prompt) => {
                prompt.accept_once();
                break;
            }
            Update::State(Status::Active(_)) => {}
            _ => panic!("missing certificate prompt"),
        }
    }
    let tls = accept_tls(listener, server, protocol).await.unwrap();
    (session, updates, tls)
}

async fn outcome(updates: &mut Updates) -> Status {
    loop {
        match updates.next().await.unwrap() {
            Update::State(Status::Active(
                Stage::Transport | Stage::Negotiating | Stage::Verifying | Stage::Authenticating,
            )) => {}
            Update::State(status) => return status,
            _ => panic!("unexpected NLA update"),
        }
    }
}

#[tokio::test]
async fn credssp_preserves_bare_and_qualified_usernames_and_checks_early_authorization() {
    timeout(Duration::from_secs(15), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (server, key) = server_with_key(false);
        for (login, protocol, decision, expected) in [
            (
                "demo",
                SecurityProtocol::HYBRID,
                None,
                Status::Active(Stage::Activating),
            ),
            (
                r"TESTPC\demo",
                SecurityProtocol::HYBRID_EX,
                Some(EarlyUserAuthResult::Success),
                Status::Active(Stage::Activating),
            ),
            (
                "demo",
                SecurityProtocol::HYBRID_EX,
                Some(EarlyUserAuthResult::AccessDenied),
                Status::Failed(Failure::NlaDenied),
            ),
        ] {
            let (_session, mut updates, mut tls) = begin(&listener, &server, protocol, login).await;
            let account = LocalAccount(AuthIdentity {
                username: Username::parse(login).unwrap(),
                password: String::from(" fixture-测试! ").into(),
            });
            let mut nla = CredSspServer::new(
                key.clone(),
                account,
                ServerMode::Ntlm(NtlmConfig::default()),
            )
            .unwrap();
            loop {
                let request = read_request(&mut tls).await;
                match nla
                    .process(request)
                    .resolve_to_result()
                    .expect("CredSSP exchange")
                {
                    ServerState::ReplyNeeded(reply) => send_reply(&mut tls, reply).await,
                    ServerState::Finished(identity) => {
                        assert_eq!(identity.username.inner(), login);
                        break;
                    }
                }
            }
            if let Some(decision) = decision {
                let mut bytes = Vec::new();
                decision.to_buffer(&mut bytes).unwrap();
                tls.write_all(&bytes).await.unwrap();
            }
            assert_eq!(outcome(&mut updates).await, expected);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn invalid_credssp_binding_stops_before_password_delegation() {
    timeout(Duration::from_secs(15), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (server, key) = server_with_key(false);
        let (_session, mut updates, mut tls) =
            begin(&listener, &server, SecurityProtocol::HYBRID_EX, "demo").await;
        let account = LocalAccount(AuthIdentity {
            username: Username::parse("demo").unwrap(),
            password: String::from(" fixture-测试! ").into(),
        });
        let mut nla =
            CredSspServer::new(key, account, ServerMode::Ntlm(NtlmConfig::default())).unwrap();
        loop {
            let request = read_request(&mut tls).await;
            assert!(request.auth_info.is_none());
            let ServerState::ReplyNeeded(mut reply) =
                nla.process(request).resolve_to_result().unwrap()
            else {
                panic!("received credentials before binding verification")
            };
            if let Some(binding) = &mut reply.pub_key_auth {
                *binding.last_mut().unwrap() ^= 1;
                send_reply(&mut tls, reply).await;
                break;
            }
            send_reply(&mut tls, reply).await;
        }
        assert!(matches!(
            outcome(&mut updates).await,
            Status::Failed(Failure::NlaPackage(_))
        ));
        assert!(tls.read_u8().await.is_err());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn distinguishes_remote_refusal_from_transport_loss() {
    timeout(Duration::from_secs(15), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = server(false);
        let (_session, mut updates, mut tls) =
            begin(&listener, &server, SecurityProtocol::HYBRID, "demo").await;
        let _ = read_request(&mut tls).await;
        send_reply(
            &mut tls,
            TsRequest {
                error_code: Some(NStatusCode::LOGON_TYPE_NOT_GRANTED),
                ..Default::default()
            },
        )
        .await;
        assert_eq!(
            outcome(&mut updates).await,
            Status::Failed(Failure::NlaStatus(0xc000015b))
        );

        let (_session, mut updates, mut tls) =
            begin(&listener, &server, SecurityProtocol::HYBRID, "demo").await;
        let _ = read_request(&mut tls).await;
        tls.shutdown().await.unwrap();
        assert_eq!(
            outcome(&mut updates).await,
            Status::Failed(Failure::NlaDisconnected)
        );
    })
    .await
    .unwrap();
}
