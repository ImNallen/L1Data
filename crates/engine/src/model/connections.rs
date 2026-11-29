use super::{ConnectionId, QueryError, TabId};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum DatabaseKind {
    #[default]
    Postgres,
    SqlServer,
}

impl<'de> Deserialize<'de> for ConnectionConfig {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Stored {
            #[serde(default)]
            database_kind: DatabaseKind,
            id: ConnectionId,
            name: String,
            host: String,
            port: u16,
            database: String,
            user: String,
            ssl_mode: SslMode,
            ca_cert_path: Option<String>,
            has_password: bool,
            color: Option<String>,
            #[serde(default)]
            ssh: Option<SshTunnel>,
            #[serde(default)]
            environment: Option<Environment>,
            #[serde(default)]
            sql_server_auth: Option<SqlServerAuth>,
            #[serde(default)]
            assistant_read_only: bool,
        }
        let Stored {
            database_kind,
            id,
            name,
            host,
            port,
            database,
            user,
            ssl_mode,
            ca_cert_path,
            has_password,
            color,
            ssh,
            environment,
            sql_server_auth,
            assistant_read_only,
        } = Stored::deserialize(d)?;
        Ok(Self {
            database_kind,
            id,
            name,
            host,
            port,
            database,
            user,
            ssl_mode,
            ca_cert_path,
            has_password,
            color,
            ssh,
            environment,
            sql_server_auth,
            assistant_read_only,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum SslMode {
    Disable,
    Prefer,
    Require,
    VerifyCa,
    VerifyFull,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionConfig {
    pub database_kind: DatabaseKind,
    pub id: ConnectionId,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub ssl_mode: SslMode,
    pub ca_cert_path: Option<String>,
    pub has_password: bool,
    pub color: Option<String>,
    /// Sessions reach the database through this SSH server. `host` and `port` above are then
    /// resolved and dialed by that server.
    pub ssh: Option<SshTunnel>,
    pub environment: Option<Environment>,
    /// `None` is a SQL login, as on every connection saved before this field existed.
    pub sql_server_auth: Option<SqlServerAuth>,
    /// SQL Server only, off by default. When on, the assistant's `run_query` may read against this
    /// connection on a fresh `ApplicationIntent=ReadOnly` session, after confirming per call that the
    /// connected database is `READ_ONLY`. Off keeps the SQL Server query refusal.
    pub assistant_read_only: bool,
}

/// How a SQL Server connection signs in. `EntraAzureCli` sends an access token from the user's
/// `az login` and saves no password. `Unknown` is a method a newer build saved. Connect and save
/// refuse it, so the row keeps its method until the user picks one this build knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum SqlServerAuth {
    SqlLogin,
    EntraAzureCli,
    Unknown,
}

impl<'de> Deserialize<'de> for SqlServerAuth {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match serde_json::Value::deserialize(d)?.as_str() {
            Some("SqlLogin") => Self::SqlLogin,
            Some("EntraAzureCli") => Self::EntraAzureCli,
            _ => Self::Unknown,
        })
    }
}

/// What the user says the connection points at. The UI marks `Production`, and the engine asks before a write runs on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum Environment {
    Local,
    Staging,
    Production,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SshTunnel {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuth,
    /// A password for `Password`, or a key passphrase for `Key`, is sealed in the vault.
    pub has_secret: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum SshAuth {
    Password,
    /// An OpenSSH private key file, read at each dial. A leading `~` is the home directory.
    Key {
        path: String,
    },
    /// `None` is the agent at `SSH_AUTH_SOCK`, or the OpenSSH agent pipe on Windows.
    Agent {
        socket: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SshTunnelDraft {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuth,
    /// The password or key passphrase. `Keep` keeps the saved one only while the auth kind is
    /// unchanged, so a password is never tried as a passphrase.
    pub secret: PasswordInput,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub enum PasswordInput {
    Keep,
    Set(String),
    Clear,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionDraft {
    pub database_kind: DatabaseKind,
    /// `None` creates a new connection.
    pub id: Option<ConnectionId>,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub ssl_mode: SslMode,
    pub ca_cert_path: Option<String>,
    pub password: PasswordInput,
    pub color: Option<String>,
    pub ssh: Option<SshTunnelDraft>,
    pub environment: Option<Environment>,
    pub sql_server_auth: Option<SqlServerAuth>,
    #[serde(default)]
    pub assistant_read_only: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    /// `"16.4"`
    pub version: String,
    pub version_num: u32,
    pub encoding: String,
}

/// One database on one saved connection. Postgres catalogs and OIDs are per database, so every
/// catalog lookup, refresh, and count takes one of these. `database` is `pg_database.datname`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseRef {
    pub connection_id: ConnectionId,
    pub database: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ConnStatus {
    Disconnected,
    Connecting,
    /// The home session is open and `pg_database` was read. Catalogs load after this, each with
    /// its own `CatalogStatus`, so one unreachable database never fails the instance.
    Connected {
        server: ServerInfo,
        instance: InstanceState,
    },
    Failed {
        error: ConnectError,
    },
    /// The home database's metadata session died after being `Connected`.
    Lost {
        reason: String,
    },
}

/// Every database of the instance, with the state of its catalog. The connection snapshot is the
/// single source of catalog versions.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstanceState {
    pub configured_database: String,
    /// `ConnectionConfig.database` as the server spells it.
    pub home: String,
    /// The database picker lists system databases only while this is on.
    pub show_system_databases: bool,
    /// Every row of `pg_database`, sorted by name.
    pub databases: Vec<DatabaseState>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseState {
    pub name: String,
    /// `datistemplate OR NOT datallowconn`. `postgres` is an ordinary database.
    pub system: bool,
    pub access: DbAccess,
    /// Whether the tree shows this database, resolved from the stored view. Never true without
    /// `DbAccess::Ok`.
    pub shown: bool,
    /// The schema picker lists system schemas only while this is on.
    pub show_system_schemas: bool,
    /// The schemas the tree shows under this database, in name order. Empty until the catalog
    /// serves a version.
    pub shown_schemas: Vec<String>,
    /// Non-system schema count for the database picker: from the catalog when one is served,
    /// else from `connection_probe_databases`.
    pub schema_count: SchemaCount,
    pub catalog: CatalogStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum SchemaCount {
    Unknown,
    Probing,
    Known {
        count: u32,
    },
    /// The probe session failed; `message` is the server's or the transport's text.
    Unavailable {
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum DbAccess {
    Ok,
    /// `datallowconn` is false.
    NoConnections,
    /// `has_database_privilege(datname, 'CONNECT')` is false.
    NoPrivilege,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum CatalogStatus {
    /// No metadata session is wanted for this database.
    Idle,
    /// The first load is in flight. A reload keeps `Ready` with the old version.
    Loading,
    /// `version` comes from one engine-wide counter, so it rises across every database and every
    /// reconnect. The UI fetches `catalog_get` when it is newer than what it holds.
    Ready { version: u64 },
    /// The last load failed. `version` is the last good catalog's, which `catalog_get` still
    /// serves, so the UI keeps it until a reload succeeds.
    Failed { message: String, version: Option<u64> },
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionState {
    pub id: ConnectionId,
    pub rev: u64,
    pub status: ConnStatus,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ConnectError {
    Network {
        message: String,
    },
    Tls {
        message: String,
    },
    Auth {
        message: String,
    },
    MissingPassword,
    Server(QueryError),
    Keychain {
        message: String,
    },
    /// The SSH tunnel failed before the database was reached. The variants above are the database's.
    Ssh {
        error: SshError,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum SshError {
    Network {
        message: String,
    },
    /// No known_hosts file knows this server. `trust` names the key the engine saw, for
    /// `ssh_trust_host_key`; it expires after ten minutes.
    HostKeyUnknown {
        host: String,
        port: u16,
        algorithm: String,
        fingerprint: String,
        trust: HostKeyId,
    },
    /// No known_hosts file holds this key, but one holds another key of its algorithm for the server, at `file:line`.
    HostKeyChanged {
        host: String,
        port: u16,
        algorithm: String,
        fingerprint: String,
        known_at: String,
    },
    /// The key is on an `@revoked` line, at `file:line`.
    HostKeyRevoked {
        host: String,
        port: u16,
        algorithm: String,
        fingerprint: String,
        revoked_at: String,
    },
    /// A known_hosts file exists but cannot be read or parsed, so the key cannot be checked.
    KnownHosts {
        message: String,
    },
    Auth {
        message: String,
    },
    /// Password auth with no saved password, or an encrypted key with no passphrase.
    MissingSecret,
    Key {
        message: String,
    },
    Agent {
        message: String,
    },
    /// The SSH server refused or failed to open the connection to the database.
    Forward {
        message: String,
    },
}

/// Engine-wide monotonic. Names one host key the engine observed and is holding for a trust decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct HostKeyId(pub u64);

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum SaveError {
    Invalid { message: String },
    Keychain { message: String },
    Store { message: String },
}

/// A console whose transaction would be lost by a disconnect, a close, or a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenTxn {
    pub tab_id: TabId,
    pub has_writes: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum DisconnectError {
    OpenTransactions { tabs: Vec<OpenTxn> },
    Store { message: String },
}
