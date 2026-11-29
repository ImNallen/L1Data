use crate::connection::{ConnEntry, ConnSlot, ConnectParams, DbSlot, Instance};
use crate::console::Console;
use crate::model::*;
use crate::secrets::SecretSlot;
use crate::session::Session;
use crate::tunnel::TunnelSpec;
use crate::view::ConnectionView;
use crate::{Engine, Shared, StoreError, connection, draft_from_url, entra};
use std::sync::Arc;

/// A saved SSH secret applies only to the auth kind it was saved for.
fn keeps_ssh_secret(prior: Option<&SshTunnel>, auth: &SshAuth) -> bool {
    prior.is_some_and(|p| p.has_secret && std::mem::discriminant(&p.auth) == std::mem::discriminant(auth))
}

const NEWER_SIGN_IN: &str = "This connection signs in with a method from a newer version of L1 Data.";

impl Shared {
    pub(crate) fn connection_state(&self, id: ConnectionId) -> Option<ConnectionState> {
        self.connections.read().get(&id).map(|e| e.state(id))
    }

    pub(crate) fn set_connection(&self, id: ConnectionId, slot: ConnSlot) {
        let mut map = self.connections.write();
        let entry = map.entry(id).or_insert(ConnEntry { rev: 0, slot: ConnSlot::Disconnected });
        entry.rev += 1;
        entry.slot = slot;
        let state = entry.state(id);
        drop(map);
        self.emit(AppEvent::ConnectionChanged(state));
    }

    pub(crate) fn instance(&self, id: ConnectionId) -> Option<Arc<Instance>> {
        self.connections.read().get(&id).and_then(ConnEntry::instance)
    }

    pub(crate) fn config(&self, id: ConnectionId) -> Option<ConnectionConfig> {
        self.store.connection(id).ok()?
    }

    pub(crate) fn params(&self, config: &ConnectionConfig, database: &str) -> Result<ConnectParams, ConnectError> {
        let entra = self.entra(config.database_kind, config.sql_server_auth)?;
        let password = if config.has_password { self.saved_secret(config.id, SecretSlot::Database)? } else { None };
        let via = match &config.ssh {
            Some(t) => {
                let secret = if t.has_secret { self.saved_secret(config.id, SecretSlot::Ssh)? } else { None };
                Some(self.tunnels.route(Some(config.id), TunnelSpec::new(&t.host, t.port, &t.user, &t.auth, secret))?)
            }
            None => None,
        };
        Ok(ConnectParams::for_database(config, database, password, via, entra))
    }

    fn entra(
        &self,
        kind: DatabaseKind,
        auth: Option<SqlServerAuth>,
    ) -> Result<Option<Arc<entra::AzCli>>, ConnectError> {
        match (kind, auth) {
            (DatabaseKind::SqlServer, Some(SqlServerAuth::Unknown)) => Err(ConnectError::Auth {
                message: format!("{NEWER_SIGN_IN} Update L1 Data, or edit the connection and choose a sign-in method."),
            }),
            _ => Ok(connection::uses_entra(kind, auth).then(|| self.az.clone())),
        }
    }

    pub(crate) fn saved_secret(&self, id: ConnectionId, slot: SecretSlot) -> Result<Option<String>, ConnectError> {
        let keychain = |message: String| ConnectError::Keychain { message };
        let Some(sealed) = self.store.secret(id, slot).map_err(|e| keychain(e.to_string()))? else { return Ok(None) };
        self.vault.open(id, slot, &sealed).map_err(|e| keychain(e.to_string()))
    }

    fn save_ssh(&self, id: ConnectionId, prior: Option<&SshTunnel>, t: SshTunnelDraft) -> Result<SshTunnel, SaveError> {
        let store = |e: StoreError| SaveError::Store { message: e.to_string() };
        let auth = match t.auth {
            SshAuth::Key { path } => SshAuth::Key { path: path.trim().to_owned() },
            SshAuth::Agent { socket } => {
                SshAuth::Agent { socket: socket.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) }
            }
            SshAuth::Password => SshAuth::Password,
        };
        let has_secret = match (&auth, t.secret) {
            (SshAuth::Agent { .. }, _) | (_, PasswordInput::Clear) => false,
            (_, PasswordInput::Keep) => keeps_ssh_secret(prior, &auth),
            (_, PasswordInput::Set(secret)) => {
                let sealed = self
                    .vault
                    .seal(id, SecretSlot::Ssh, &secret)
                    .map_err(|e| SaveError::Keychain { message: e.to_string() })?;
                self.store.set_secret(id, SecretSlot::Ssh, &sealed).map_err(store)?;
                true
            }
        };
        if !has_secret {
            self.store.delete_secret(id, SecretSlot::Ssh).map_err(store)?;
        }
        Ok(SshTunnel { host: t.host.trim().to_owned(), port: t.port, user: t.user.trim().to_owned(), auth, has_secret })
    }

    pub(crate) fn republish_connection(&self, id: ConnectionId) {
        let mut map = self.connections.write();
        let Some(entry) = map.get_mut(&id) else { return };
        entry.rev += 1;
        let state = entry.state(id);
        drop(map);
        self.emit(AppEvent::ConnectionChanged(state));
    }

    pub(crate) fn mark_lost(&self, id: ConnectionId, instance: &Arc<Instance>, reason: String) {
        let still_current = self.instance(id).is_some_and(|i| Arc::ptr_eq(&i, instance));
        if still_current {
            self.set_connection(id, ConnSlot::Lost(reason));
            instance.close();
        }
    }

    /// Joins the connection's current attempt or starts one. The check and the claim happen under
    /// one write lock, so concurrent callers share a single attempt.
    pub(crate) async fn connect(self: &Arc<Self>, id: ConnectionId) -> Result<ServerInfo, ConnectError> {
        let (mut attempt, started) = {
            let mut map = self.connections.write();
            let entry = map.entry(id).or_insert(ConnEntry { rev: 0, slot: ConnSlot::Disconnected });
            match &entry.slot {
                ConnSlot::Connected(instance) => return Ok(instance.server.clone()),
                // A closed channel means the attempt's task panicked and will never answer.
                ConnSlot::Connecting(attempt) if attempt.has_changed().is_ok() => (attempt.clone(), None),
                _ => {
                    let (done, attempt) = tokio::sync::watch::channel(None);
                    entry.rev += 1;
                    entry.slot = ConnSlot::Connecting(attempt.clone());
                    (attempt, Some((done, entry.state(id))))
                }
            }
        };
        if let Some((done, state)) = started {
            self.emit(AppEvent::ConnectionChanged(state));
            let shared = self.clone();
            self.spawn(async move {
                let _ = done.send(Some(shared.open_connection(id).await));
            });
        }
        let outcome = attempt.wait_for(Option::is_some).await.ok().and_then(|done| done.clone());
        outcome.unwrap_or_else(|| {
            Err(ConnectError::Network { message: "The connection attempt stopped inside L1 Data.".into() })
        })
    }

    /// One connect attempt. It runs in its own task, so a caller that stops waiting cannot abandon it.
    async fn open_connection(self: &Arc<Self>, id: ConnectionId) -> Result<ServerInfo, ConnectError> {
        match self.open_instance(id).await {
            Ok((instance, home_pid, home_closed)) => {
                let server = instance.server.clone();
                self.set_connection(id, ConnSlot::Connected(instance.clone()));
                for console in self.all_consoles() {
                    let mut inner = console.inner.lock().await;
                    if inner.config.connection_id == id {
                        let database = instance.canonical_database(&inner.config.database);
                        if database != inner.config.database {
                            inner.config.database = database.to_owned();
                            console.publish(&mut inner, self);
                        }
                    }
                }
                let home = DatabaseRef { connection_id: id, database: instance.home.clone() };
                self.watch_slot_session(&instance, &home, home_pid, home_closed);
                self.reconcile(id);
                Ok(server)
            }
            Err(e) => {
                self.set_connection(id, ConnSlot::Failed(e.clone()));
                Err(e)
            }
        }
    }

    /// Opens the home session and reads `pg_database`. Catalogs load afterwards, each on its own.
    async fn open_instance(
        &self,
        id: ConnectionId,
    ) -> Result<(Arc<Instance>, i32, tokio::sync::watch::Receiver<Option<String>>), ConnectError> {
        let config = self.config(id).ok_or_else(|| ConnectError::Network { message: "unknown connection".into() })?;
        let params = self.params(&config, &config.database)?;
        let mut session = Session::open_metadata(&params, &self.timezone).await?;
        let (databases, home) = session.list_databases().await.map_err(ConnectError::Server)?;
        let (server, pid, closed) = (session.server.clone(), session.backend_pid, session.closed_watch());
        let slot = DbSlot::new(DatabaseRef { connection_id: id, database: home.clone() });
        *slot.meta.lock().await = Some(session);
        // An edit on the previous instance may still be persisting; its row is the one to read.
        let view = {
            let _edits = self.view_edits.lock().await;
            self.stored_view(id)
        };
        Ok((Arc::new(Instance::new(config, server, home, databases, view, slot)), pid, closed))
    }

    fn stored_view(&self, id: ConnectionId) -> ConnectionView {
        match self.store.view(id) {
            Ok(view) => view.unwrap_or_else(ConnectionView::initial),
            Err(e) => {
                eprintln!("connection view load failed: {e}");
                ConnectionView::initial()
            }
        }
    }
}

impl Engine {
    pub async fn save_connection(&self, d: ConnectionDraft) -> Result<ConnectionConfig, SaveError> {
        let s = &self.shared;
        let invalid = |message: &str| SaveError::Invalid { message: message.into() };
        if d.name.trim().is_empty() {
            return Err(invalid("name is required"));
        }
        if d.host.trim().is_empty() {
            return Err(invalid("host is required"));
        }
        if d.port == 0 {
            return Err(invalid("port must be between 1 and 65535"));
        }
        if d.database.trim().is_empty() {
            return Err(invalid("database is required"));
        }
        let sql_server_auth = d.sql_server_auth.filter(|_| d.database_kind == DatabaseKind::SqlServer);
        let newer_sign_in =
            || SaveError::Invalid { message: format!("{NEWER_SIGN_IN} Choose SQL login or Microsoft Entra ID.") };
        if sql_server_auth == Some(SqlServerAuth::Unknown) {
            return Err(newer_sign_in());
        }
        let entra = connection::uses_entra(d.database_kind, sql_server_auth);
        if !entra && d.user.trim().is_empty() {
            return Err(invalid("user is required"));
        }
        if let Some(t) = &d.ssh {
            if t.host.trim().is_empty() {
                return Err(invalid("SSH host is required"));
            }
            if t.port == 0 {
                return Err(invalid("SSH port must be between 1 and 65535"));
            }
            if t.user.trim().is_empty() {
                return Err(invalid("SSH user is required"));
            }
            if matches!(&t.auth, SshAuth::Key { path } if path.trim().is_empty()) {
                return Err(invalid("SSH key file is required"));
            }
        }
        let existing = d.id.and_then(|id| s.config(id));
        if existing.as_ref().is_some_and(|c| c.database_kind != d.database_kind) {
            return Err(invalid("An existing connection cannot change database kind. Create a new connection."));
        }
        if sql_server_auth.is_none()
            && existing.as_ref().is_some_and(|c| c.sql_server_auth == Some(SqlServerAuth::Unknown))
        {
            return Err(newer_sign_in());
        }
        let id = d.id.unwrap_or_else(|| ConnectionId(uuid::Uuid::new_v4()));
        let store = |e: StoreError| SaveError::Store { message: e.to_string() };
        let password = if entra { &PasswordInput::Clear } else { &d.password };
        let has_password = match password {
            PasswordInput::Set(pw) => {
                let sealed = s
                    .vault
                    .seal(id, SecretSlot::Database, pw)
                    .map_err(|e| SaveError::Keychain { message: e.to_string() })?;
                s.store.set_secret(id, SecretSlot::Database, &sealed).map_err(store)?;
                true
            }
            PasswordInput::Clear => {
                s.store.delete_secret(id, SecretSlot::Database).map_err(store)?;
                false
            }
            PasswordInput::Keep => existing.as_ref().is_some_and(|c| c.has_password),
        };
        let prior = existing.as_ref().and_then(|c| c.ssh.as_ref());
        let ssh = match d.ssh {
            Some(t) => Some(s.save_ssh(id, prior, t)?),
            None => {
                s.store.delete_secret(id, SecretSlot::Ssh).map_err(store)?;
                None
            }
        };
        let config = ConnectionConfig {
            database_kind: d.database_kind,
            id,
            name: d.name.trim().to_owned(),
            host: d.host.trim().to_owned(),
            port: d.port,
            database: d.database.trim().to_owned(),
            user: if entra { String::new() } else { d.user.trim().to_owned() },
            ssl_mode: d.ssl_mode,
            ca_cert_path: d.ca_cert_path.filter(|p| !p.trim().is_empty()),
            has_password,
            color: d.color,
            ssh,
            environment: d.environment,
            sql_server_auth,
            assistant_read_only: d.assistant_read_only && d.database_kind == DatabaseKind::SqlServer,
        };
        s.store.upsert_connection(&config).map_err(store)?;
        Ok(config)
    }

    pub async fn delete_connection(&self, id: ConnectionId) -> Result<(), DisconnectError> {
        self.disconnect(id, false).await?;
        let s = &self.shared;
        s.store.delete_connection(id).map_err(|e| DisconnectError::Store { message: e.to_string() })?;
        s.connections.write().remove(&id);
        Ok(())
    }

    /// The dialog's URL field. Pure, so the sync command never needs the runtime.
    pub fn parse_connection_url(&self, url: &str) -> Result<ConnectionDraft, String> {
        draft_from_url(url, "")
    }

    pub async fn test_connection(&self, d: ConnectionDraft) -> Result<ServerInfo, ConnectError> {
        let s = &self.shared;
        let entra = s.entra(d.database_kind, d.sql_server_auth)?;
        let password = match (&d.password, d.id) {
            _ if entra.is_some() => None,
            (PasswordInput::Set(pw), _) => Some(pw.clone()),
            (PasswordInput::Clear, _) | (PasswordInput::Keep, None) => None,
            (PasswordInput::Keep, Some(id)) => s.saved_secret(id, SecretSlot::Database)?,
        };
        let via = match &d.ssh {
            Some(t) => {
                let prior = d.id.and_then(|id| s.config(id)).and_then(|c| c.ssh);
                let secret = match (&t.secret, d.id) {
                    (PasswordInput::Set(secret), _) => Some(secret.clone()),
                    (PasswordInput::Keep, Some(id)) if keeps_ssh_secret(prior.as_ref(), &t.auth) => {
                        s.saved_secret(id, SecretSlot::Ssh)?
                    }
                    _ => None,
                };
                Some(s.tunnels.route(None, TunnelSpec::new(&t.host, t.port, &t.user, &t.auth, secret))?)
            }
            None => None,
        };
        let session = Session::open(&ConnectParams::from_draft(&d, password, via, entra), None, &s.timezone).await?;
        Ok(session.server)
    }

    pub async fn connect(&self, id: ConnectionId) -> Result<ServerInfo, ConnectError> {
        self.shared.connect(id).await
    }

    pub async fn disconnect(&self, id: ConnectionId, force: bool) -> Result<(), DisconnectError> {
        let s = &self.shared;
        let consoles: Vec<Arc<Console>> = {
            let all = s.all_consoles();
            let mut mine = Vec::new();
            for c in all {
                if c.inner.lock().await.config.connection_id == id {
                    mine.push(c);
                }
            }
            mine
        };
        if !force {
            let open = s.open_transactions(&consoles).await;
            if !open.is_empty() {
                return Err(DisconnectError::OpenTransactions { tabs: open });
            }
        }
        for c in &consoles {
            c.drop_session(s).await;
        }
        let instance = s.instance(id);
        if s.connection_state(id).is_some() {
            s.set_connection(id, ConnSlot::Disconnected);
        }
        if let Some(instance) = instance {
            instance.close();
        }
        s.tunnels.forget(id);
        Ok(())
    }

    /// Adds a host key a dial reported as `HostKeyUnknown` to the app's known_hosts. Only a key
    /// the engine observed can be trusted, once, within ten minutes.
    pub fn ssh_trust_host_key(&self, key: HostKeyId) -> Result<(), String> {
        self.shared.tunnels.trust(key)
    }
}
