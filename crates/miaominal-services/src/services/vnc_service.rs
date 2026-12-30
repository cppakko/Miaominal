//! Per-tab VNC lifetimes. Only this service resolves routes and credential slots.
use crate::embedded_vnc::{
    Auth, CertificatePrompt, Connection, ConnectionFailure as Error, Control, DesktopSource,
    DesktopTarget, Event, Events, Failure, Prompt, Session, SessionOptions, Signal, Stage, Status,
    TlsConfig, VncAuthMode, VncConnectionMode,
};
use miaominal_core::{
    profile::{AuthMethod, SessionProfile, VncProfile},
    proxy::ProxyProfile,
};
use miaominal_secrets::{SecretKind, SecretStore};
use miaominal_ssh::ConnectedSshRoute;
use miaominal_storage::KnownHostsStore;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::{mpsc, oneshot, watch},
    time::timeout,
};
use zeroize::{Zeroize, Zeroizing};

#[path = "vnc/route.rs"]
mod route;

const NETWORK_TIMEOUT: Duration = Duration::from_secs(15);
const USER_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hop {
    id: String,
    host: String,
    port: u16,
    username: String,
    method: AuthMethod,
    key_file: String,
    managed_key: String,
    certificate: String,
    agent_identity: String,
    stored_password: bool,
    stored_passphrase: bool,
    proxy: Option<ProxyProfile>,
}

#[derive(Default)]
struct Catalog {
    profiles: Vec<SessionProfile>,
    proxies: Vec<ProxyProfile>,
}

impl Catalog {
    fn profile(&self, id: &str) -> Option<&SessionProfile> {
        let mut matches = self
            .profiles
            .iter()
            .filter(|p| p.id.eq_ignore_ascii_case(id));
        let profile = matches.next()?;
        (profile.id == id && !id.trim().is_empty() && matches.next().is_none()).then_some(profile)
    }

    fn route(&self, entry: &SessionProfile) -> Result<Vec<SessionProfile>, Error> {
        let mut profiles =
            miaominal_ssh::connection::resolve_proxy_jump_profiles(entry, &self.profiles)
                .map_err(|_| Error::MissingRoute)?;
        profiles.push(entry.clone());
        for profile in &mut profiles {
            if self.profile(&profile.id).is_none()
                || !profile.is_ssh()
                || profile.rdp.is_some()
                || profile.vnc.is_some()
                || profile.port == 0
                || profile.host.trim().is_empty()
            {
                return Err(Error::MissingRoute);
            }
            // A direct-tcpip route never needs terminal startup, forwarding
            // rules, a shell or agent forwarding.
            profile.agent_forwarding = false;
            profile.port_forwarding_rules.clear();
            profile.startup_command.clear();
            profile.environment_variables.clear();
        }
        Ok(profiles)
    }

    fn resolve(&self, source: &DesktopSource) -> Result<DesktopTarget, Error> {
        let profile = self.profile(&source.profile_id).ok_or(Error::Changed)?;
        let (host, port, username, options, stored) = match &source.shortcut {
            None if profile.is_vnc() && profile.rdp.is_none() => (
                profile.host.as_str(),
                profile.port,
                profile.username.trim().to_owned(),
                profile.vnc.clone().ok_or(Error::Changed)?,
                profile.has_stored_password,
            ),
            Some((host, port)) if profile.is_ssh() => (
                host.as_str(),
                *port,
                String::new(),
                VncProfile {
                    connection_mode: VncConnectionMode::SshTunnel,
                    ssh_profile_id: Some(profile.id.clone()),
                    ..Default::default()
                },
                false,
            ),
            _ => return Err(Error::Changed),
        };
        let host = miaominal_core::profile::normalize_vnc_host(host)
            .filter(|_| port != 0)
            .ok_or(Failure::InvalidTarget)?
            .to_owned();
        let mut route = Vec::new();
        match (options.connection_mode, options.ssh_profile_id.as_deref()) {
            (VncConnectionMode::Direct, None) => {}
            (VncConnectionMode::SshTunnel, Some(id)) => {
                let entry = self.profile(id).ok_or(Error::MissingRoute)?;
                for hop in self.route(entry)? {
                    let mut proxy = miaominal_ssh::transport::resolve_entry_proxy(
                        hop.entry_proxy_id.as_deref(),
                        &self.proxies,
                    )
                    .map_err(|_| Error::MissingRoute)?
                    .cloned();
                    if let Some(proxy) = &mut proxy {
                        proxy.name.clear();
                    }
                    route.push(Hop {
                        method: hop.effective_auth_method(),
                        id: hop.id,
                        host: hop.host,
                        port: hop.port,
                        username: hop.username,
                        key_file: hop.private_key_path,
                        managed_key: hop.managed_key_id,
                        certificate: hop.certificate_path,
                        agent_identity: hop.agent_identity,
                        stored_password: hop.has_stored_password,
                        stored_passphrase: hop.has_stored_passphrase,
                        proxy,
                    });
                }
            }
            _ => return Err(Error::MissingRoute),
        }
        Ok(DesktopTarget {
            source: source.clone(),
            name: profile.connection_label(),
            host,
            port,
            username,
            options,
            has_stored_password: stored,
            route,
        })
    }
}

struct Entry {
    target: DesktopTarget,
    stop: watch::Sender<Option<Error>>,
    connected: Arc<AtomicBool>,
}

impl Entry {
    fn stop(&self, reason: Error) {
        self.stop.send_if_modified(|stop| {
            if stop.is_some() {
                return false;
            }
            *stop = Some(reason);
            true
        });
    }
}

struct State {
    catalog: Catalog,
    secrets: SecretStore,
    next_id: u64,
    active: HashMap<u64, Entry>,
}

#[derive(Clone)]
pub struct VncService {
    runtime: Handle,
    known_hosts: KnownHostsStore,
    state: Arc<Mutex<State>>,
}

impl VncService {
    pub fn new(runtime: Handle, secrets: SecretStore, known_hosts: KnownHostsStore) -> Self {
        Self {
            runtime,
            known_hosts,
            state: Arc::new(Mutex::new(State {
                catalog: Catalog::default(),
                secrets,
                next_id: 0,
                active: HashMap::new(),
            })),
        }
    }

    pub fn replace_catalogs(&self, mut profiles: Vec<SessionProfile>, proxies: Vec<ProxyProfile>) {
        for p in &mut profiles {
            if !p.is_ssh() {
                p.password.zeroize();
                p.passphrase.zeroize();
            }
        }
        let catalog = Catalog { profiles, proxies };
        let mut state = self.state.lock().unwrap();
        for entry in state.active.values() {
            if !catalog
                .resolve(&entry.target.source)
                .is_ok_and(|current| current.same_destination(&entry.target))
            {
                entry.stop(Error::Changed);
            }
        }
        state.catalog = catalog;
    }

    pub fn replace_secrets(&self, secrets: SecretStore) {
        let mut state = self.state.lock().unwrap();
        for entry in state.active.values() {
            // Locking the vault invalidates pending reads. An established
            // session no longer needs any secrets, including on tab switches.
            if !entry.connected.load(Ordering::Acquire) {
                entry.stop(Error::Changed);
            }
        }
        state.secrets = secrets;
    }

    pub fn resolve(&self, source: &DesktopSource) -> Result<DesktopTarget, Error> {
        self.state.lock().unwrap().catalog.resolve(source)
    }

    pub fn stop_all(&self) {
        for entry in self.state.lock().unwrap().active.values() {
            entry.stop(Error::Cancelled);
        }
    }

    pub fn active_count(&self) -> usize {
        self.state.lock().unwrap().active.len()
    }

    pub fn connect(
        &self,
        expected: &DesktopTarget,
        visible: bool,
        ask_password: bool,
    ) -> Result<(Connection, Events), Error> {
        let (stop, cancel) = watch::channel(None);
        let (sender, messages) = mpsc::channel(16);
        let connected = Arc::new(AtomicBool::new(false));
        let mut state = self.state.lock().unwrap();
        let target = state.catalog.resolve(&expected.source)?;
        if !target.same_destination(expected) {
            return Err(Error::Changed);
        }
        let control = Arc::new(Mutex::new(Control {
            session: None,
            options: SessionOptions {
                visible,
                shared: target.options.shared,
                view_only: target.options.view_only,
            },
        }));
        state.next_id += 1;
        let id = state.next_id;
        state.active.insert(
            id,
            Entry {
                target: target.clone(),
                stop: stop.clone(),
                connected: connected.clone(),
            },
        );
        drop(state);
        let attempt = Attempt {
            service: self.clone(),
            id,
            target,
            connected,
            control: control.clone(),
            cancel,
            sender,
        };
        self.runtime.spawn(attempt.run(ask_password));
        Ok((
            Connection { control, stop, id },
            Events {
                messages,
                frames: None,
                connected: false,
            },
        ))
    }
}

struct Prepared {
    status: mpsc::UnboundedReceiver<Status>,
    certs: mpsc::Receiver<CertificatePrompt>,
}

struct Attempt {
    service: VncService,
    id: u64,
    target: DesktopTarget,
    control: Arc<Mutex<Control>>,
    connected: Arc<AtomicBool>,
    cancel: watch::Receiver<Option<Error>>,
    sender: mpsc::Sender<Signal>,
}

impl Attempt {
    async fn event(&self, event: Event) -> Result<(), Error> {
        self.sender
            .send(Signal::Event(event))
            .await
            .map_err(|_| Error::Cancelled)
    }

    async fn ask<T>(&self, make: impl FnOnce(oneshot::Sender<T>) -> Prompt) -> Result<T, Error> {
        let (reply, answer) = oneshot::channel();
        self.event(Event::Prompt(make(reply))).await?;
        timeout(USER_TIMEOUT, answer)
            .await
            .map_err(|_| Error::PromptTimeout)?
            .map_err(|_| Error::Cancelled)
    }

    fn check(&self) -> Result<(), Error> {
        if let Some(error) = *self.cancel.borrow() {
            return Err(error);
        }
        Ok(())
    }

    async fn stored_password(&self) -> Result<Zeroizing<String>, Error> {
        let service = self.service.clone();
        let id = self.id;
        timeout(
            USER_TIMEOUT,
            self.service.runtime.spawn_blocking(move || {
                let _guard = miaominal_secrets::lock_sync_data();
                let (secrets, key) = {
                    let state = service.state.lock().unwrap();
                    let entry = state.active.get(&id).ok_or(Error::Changed)?;
                    if entry.stop.borrow().is_some()
                        || entry.target.source.shortcut.is_some()
                        || !entry.target.has_stored_password
                    {
                        return Err(Error::Changed);
                    }
                    (
                        state.secrets.clone(),
                        entry.target.source.profile_id.clone(),
                    )
                };
                secrets
                    .get(&key, SecretKind::Password)
                    .map_err(|error| {
                        if SecretStore::is_locked_error(&error) {
                            Error::Locked
                        } else {
                            Error::Credentials
                        }
                    })?
                    .map(Zeroizing::new)
                    .ok_or(Error::Credentials)
            }),
        )
        .await
        .map_err(|_| Error::PromptTimeout)?
        .map_err(|_| Error::Credentials)?
    }

    async fn credentials(&self, ask: bool) -> Result<Auth, Error> {
        self.check()?;
        let auth = match self.target.options.auth_mode {
            VncAuthMode::Password => {
                let password = if ask || !self.target.has_stored_password {
                    self.ask(Prompt::Password).await?
                } else {
                    self.stored_password().await?
                };
                self.check()?;
                if !(1..=8).contains(&password.len()) {
                    return Err(Failure::InvalidPassword.into());
                }
                Auth::VncPassword(password)
            }
            VncAuthMode::AppleArd => {
                let (username, password) =
                    if ask || !self.target.has_stored_password || self.target.username.is_empty() {
                        let default_username = self.target.username.clone();
                        self.ask(|reply| Prompt::ArdCredentials {
                            default_username,
                            reply,
                        })
                        .await?
                    } else {
                        (
                            Zeroizing::new(self.target.username.clone()),
                            self.stored_password().await?,
                        )
                    };
                self.check()?;
                if !(1..=63).contains(&username.len()) || !(1..=63).contains(&password.len()) {
                    return Err(Failure::InvalidCredentials.into());
                }
                Auth::AppleArd { username, password }
            }
        };
        Ok(auth)
    }

    async fn prepare(
        &self,
        ask: bool,
        route_slot: &mut Option<ConnectedSshRoute>,
        drain_slot: &mut Option<route::Drain>,
    ) -> Result<Prepared, Error> {
        self.event(Event::Stage(Stage::Preparing)).await?;
        if self.target.needs_consent() && !self.ask(Prompt::Confirm).await? {
            return Err(Error::Cancelled);
        }
        self.check()?;
        if self.target.options.connection_mode == VncConnectionMode::SshTunnel {
            *route_slot = Some(self.ssh().await?);
        }
        // A temporary SSH shortcut always asks separately, after SSH authentication.
        let auth = self.credentials(ask).await?;
        let (stream, drain) = self.transport(route_slot.as_ref()).await?;
        *drain_slot = drain;
        self.check()?;
        let (cert_tx, certs) = mpsc::channel(1);
        let tls = (self.target.options.auth_mode == VncAuthMode::Password).then(|| TlsConfig {
            server_name: self.target.host.clone(),
            endpoint: self.target.endpoint(),
            prompts: cert_tx,
        });
        let updates = {
            let mut inner = self.control.lock().unwrap();
            let (session, updates) = Session::over_stream_with_auth(
                &self.service.runtime,
                stream,
                auth,
                inner.options,
                tls,
            )?;
            inner.session = Some(session);
            updates
        };
        let (status, frames) = updates.split();
        self.sender
            .send(Signal::Frames(frames))
            .await
            .map_err(|_| Error::Cancelled)?;
        Ok(Prepared { status, certs })
    }

    async fn drive(
        &self,
        status: &mut mpsc::UnboundedReceiver<Status>,
        certs: &mut mpsc::Receiver<CertificatePrompt>,
    ) -> Result<(), Error> {
        let mut certs_open = true;
        loop {
            tokio::select! {
                biased;
                prompt = certs.recv(), if certs_open => match prompt {
                    Some(prompt) => {
                        self.check()?;
                        self.event(Event::Prompt(Prompt::Certificate(prompt))).await?;
                    }
                    None => certs_open = false,
                },
                status = status.recv() => {
                    let Some(status) = status else {
                        return Err(Failure::Disconnected.into());
                    };
                    self.check()?;
                    let stage = match status {
                        Status::Connecting => continue,
                        Status::Handshaking => Stage::Handshaking,
                        Status::Connected => {
                            self.connected.store(true, Ordering::Release);
                            Stage::Connected
                        }
                        Status::Closed => return Ok(()),
                        Status::Failed(e) => return Err(e.into()),
                    };
                    self.event(Event::Stage(stage)).await?;
                }
            }
        }
    }

    async fn run(self, ask: bool) {
        let mut cancel = self.cancel.clone();
        let cancelled = async {
            let _ = cancel.changed().await;
            (*cancel.borrow()).unwrap_or(Error::Cancelled)
        };
        tokio::pin!(cancelled);
        let mut route = None;
        let mut drain = None;
        let prepared = tokio::select! {
            biased;
            reason = &mut cancelled => Err(reason),
            _ = self.sender.closed() => Err(Error::Cancelled),
            result = self.prepare(ask, &mut route, &mut drain) => result,
        };
        let result = match prepared {
            Ok(Prepared {
                mut status,
                mut certs,
            }) => {
                let result = tokio::select! {
                    biased;
                    reason = &mut cancelled => Err(reason),
                    _ = self.sender.closed() => Err(Error::Cancelled),
                    result = self.drive(&mut status, &mut certs) => result,
                };
                self.control.lock().unwrap().session.take();
                // Keep the tunnel alive while the protocol writer releases keys.
                let _ = timeout(Duration::from_millis(300), async {
                    while status.recv().await.is_some() {}
                })
                .await;
                result
            }
            Err(error) => {
                self.control.lock().unwrap().session.take();
                Err(error)
            }
        };
        if let Some(drain) = drain.take() {
            drain.finish().await;
        }
        if let Some(route) = route.take() {
            let _ = timeout(Duration::from_secs(1), route.disconnect()).await;
        }
        self.service.state.lock().unwrap().active.remove(&self.id);
        let event = match result {
            Ok(()) | Err(Error::Cancelled) => Event::Closed,
            Err(e) => Event::Failed(e),
        };
        let _ = self.event(event).await;
    }
}
