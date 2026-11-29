mod access;
mod aggregate;
mod api;
mod assistant;
mod catalog;
mod connection;
mod console;
mod edits;
mod entra;
mod explain;
mod export;
mod files;
mod history;
mod import;
pub mod model;
mod notebook_file;
mod params;
mod plan;
mod profile;
mod provider;
mod results;
mod saved;
mod schema_map;
mod script;
mod secrets;
mod session;
mod shell_path;
mod showplan;
mod sql;
mod store;
mod text;
mod tunnel;
mod txn;
mod update;
mod view;
mod writes;

use connection::ConnEntry;
use console::Console;
use model::*;
use parking_lot::RwLock;
use provider::ProbeDepth;
use secrets::Vault;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use store::{HistoryInsert, Store};
use tokio::sync::broadcast;

pub use assistant::SHUTDOWN_BOUND;
pub use connection::draft_from_url;
pub use secrets::{KeyStore, KeyringKeyStore, MemoryKeyStore, SecretError};
pub use shell_path::AgentPath;
pub use store::StoreError;
pub use tunnel::openssh_known_hosts;
pub use update::{Installed, Progress, Release, ScriptedTransport, UpdateTransport, Verified};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub struct EngineConfig {
    pub data_dir: PathBuf,
    pub keys: Arc<dyn KeyStore>,
    pub agent_path: AgentPath,
    /// The program Entra ID sign-in runs in place of `az` on the PATH.
    pub az_binary: Option<PathBuf>,
    /// The OpenSSH known_hosts that SSH tunnels also trust, read at each dial and never written.
    /// The app passes `openssh_known_hosts()`. Tests pass `None`, so they never read the
    /// developer's file.
    pub user_known_hosts: Option<PathBuf>,
    pub updates: Arc<dyn UpdateTransport>,
}

pub struct Engine {
    shared: Arc<Shared>,
}

pub(crate) struct Shared {
    data_dir: PathBuf,
    vault: Vault,
    store: Store,
    settings: RwLock<Settings>,
    access: access::Access,
    connections: RwLock<HashMap<ConnectionId, ConnEntry>>,
    consoles: RwLock<HashMap<TabId, Arc<Console>>>,
    events: broadcast::Sender<AppEvent>,
    next_run: AtomicU64,
    /// Engine-wide, so a reconnect never reissues a catalog version the UI has already seen.
    next_catalog_version: AtomicU64,
    /// Serializes every view edit, so two concurrent `edit_view` calls cannot interleave apply
    /// and persist.
    view_edits: tokio::sync::Mutex<()>,
    timezone: String,
    /// The runtime `Engine::open` ran on. Every task the engine starts goes through it, so a
    /// sync entry point works from any thread: Tauri runs sync commands inline on the main
    /// thread, where a bare `tokio::spawn` panics.
    runtime: tokio::runtime::Handle,
    providers: provider::Providers,
    assistant: assistant::Assistant,
    process_groups: Arc<provider::agent::ProcessGroups>,
    next_chat_rev: AtomicU64,
    tunnels: tunnel::Tunnels,
    updates: update::Updates,
    az: Arc<entra::AzCli>,
}

const EVENT_BUFFER: usize = 1024;

const DB_FILE: &str = "l1-data.sqlite3";

const KV_WORKSPACE: &str = "workspace";

const KV_SETTINGS: &str = "settings";

const BOOT_CHATS: u32 = 200;

pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> Option<String> {
    payload.downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| payload.downcast_ref::<String>().cloned())
}

/// Whether the assistant's SQL Server read allowlist admits `sql` as a single read, with the reason
/// it refuses otherwise. Exposed only for the `mssql-tests` conformance test, which compares the
/// allowlist with SQL Server's own parser.
#[cfg(feature = "mssql-tests")]
#[doc(hidden)]
pub fn assistant_tsql_read_refusal(sql: &str) -> Option<String> {
    sql::tsql::read::read_refusal(sql).err().map(|r| format!("{r:?}"))
}

impl Shared {
    pub(crate) fn emit(&self, ev: AppEvent) {
        let _ = self.events.send(ev);
    }

    pub(crate) fn spawn<F>(&self, task: F) -> tokio::task::JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.runtime.spawn(task)
    }

    /// Spawns a task that holds `console`'s session as `run_id`. Every such task starts here,
    /// because a panic drops the session without returning it and nothing else would free the tab.
    pub(crate) fn spawn_holding<F>(self: &Arc<Self>, console: Arc<Console>, run_id: RunId, task: F)
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let task = self.spawn(task);
        let shared = self.clone();
        self.spawn(async move {
            let Err(e) = task.await else { return };
            let Ok(panic) = e.try_into_panic() else { return };
            let text = panic_message(&*panic).unwrap_or_default();
            console
                .fail_task(
                    &shared,
                    run_id,
                    format!("The task failed inside L1 Data and its session was closed: {text}"),
                )
                .await;
        });
    }

    /// Runs `task` through `spawn_holding` and waits for its output. A caller that stops waiting
    /// leaves the task running, so the session still goes back to the tab. `None` means the task
    /// panicked, which `spawn_holding` has already reported.
    pub(crate) async fn run_holding<T: Send + 'static>(
        self: &Arc<Self>,
        console: Arc<Console>,
        run_id: RunId,
        task: impl Future<Output = T> + Send + 'static,
    ) -> Option<T> {
        let (reply, result) = tokio::sync::oneshot::channel();
        self.spawn_holding(console, run_id, async move {
            let _ = reply.send(task.await);
        });
        result.await.ok()
    }

    pub(crate) fn settings(&self) -> Settings {
        self.settings.read().clone()
    }

    fn next_run_id(&self) -> RunId {
        RunId(self.next_run.fetch_add(1, Ordering::Relaxed))
    }

    pub(crate) fn record_history(&self, h: HistoryInsert) {
        match self.store.insert_history_and_prune(h) {
            Ok(entry) => self.emit(AppEvent::HistoryAppended(entry)),
            Err(e) => eprintln!("history insert failed: {e}"),
        }
    }

    fn all_consoles(&self) -> Vec<Arc<Console>> {
        self.consoles.read().values().cloned().collect()
    }

    fn console(&self, tab: TabId) -> Option<Arc<Console>> {
        self.consoles.read().get(&tab).cloned()
    }

    fn result_set(&self, r: ResultRef) -> Option<Arc<results::ResultSet>> {
        self.console(r.tab_id)?.result_set(r)
    }
}

impl Engine {
    pub async fn open(cfg: EngineConfig) -> Result<Arc<Self>, StoreError> {
        tokio::fs::create_dir_all(&cfg.data_dir).await?;
        let store = Store::open(&cfg.data_dir.join(DB_FILE))?;
        // An update can install an older build, which must still start when a newer build saved
        // settings it cannot read. The row stays as saved until the user changes a setting.
        let settings = match store.kv_get::<Settings>(KV_SETTINGS) {
            Err(StoreError::Json(e)) => {
                eprintln!("settings load failed, so this launch uses the defaults: {e}");
                None
            }
            loaded => loaded?,
        }
        .unwrap_or_default();
        let access = store
            .kv_get::<access::AccessLease>("assistant_access")
            .ok()
            .flatten()
            .filter(|a| a.mode == settings.assistant_access)
            .unwrap_or_else(|| access::AccessLease::new(settings.assistant_access));
        store.kv_set("assistant_access", &access)?;
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        let tunnels = tunnel::Tunnels::new(cfg.user_known_hosts, cfg.data_dir.join("known_hosts"));
        let updates = update::Updates::open(&store, cfg.updates);
        let shared = Arc::new(Shared {
            data_dir: cfg.data_dir,
            vault: Vault::new(cfg.keys),
            store,
            settings: RwLock::new(settings),
            access: access::Access::new(access),
            connections: RwLock::new(HashMap::new()),
            consoles: RwLock::new(HashMap::new()),
            events,
            next_run: AtomicU64::new(1),
            next_catalog_version: AtomicU64::new(1),
            view_edits: tokio::sync::Mutex::new(()),
            timezone: iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into()),
            runtime: tokio::runtime::Handle::current(),
            az: Arc::new(entra::AzCli::new(cfg.agent_path.clone(), cfg.az_binary)),
            providers: provider::Providers::new(cfg.agent_path),
            assistant: assistant::Assistant::new(),
            process_groups: Arc::new(provider::agent::ProcessGroups::default()),
            next_chat_rev: AtomicU64::new(1),
            tunnels,
            updates,
        });
        tokio::fs::create_dir_all(shared.assistant_dir()).await?;
        shared.probe_all(ProbeDepth::Full);
        shared.spawn(provider::health_loop(Arc::downgrade(&shared)));
        shared.spawn(update::schedule(Arc::downgrade(&shared)));
        Ok(Arc::new(Self { shared }))
    }

    pub fn data_dir(&self) -> &Path {
        &self.shared.data_dir
    }

    /// The runtime the engine's tasks run on, for a caller outside any runtime, such as the
    /// shell's exit handler.
    pub fn runtime(&self) -> tokio::runtime::Handle {
        self.shared.runtime.clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.shared.events.subscribe()
    }

    pub fn boot(&self) -> BootSnapshot {
        let s = &self.shared;
        let live = s.connections.read().iter().map(|(id, e)| e.state(*id)).collect();
        let consoles = s.consoles.read().values().map(|c| c.latest.lock().clone()).collect();
        let saved = s.store.connections().unwrap_or_else(|e| {
            eprintln!("connections load failed: {e}");
            store::SavedConnections { configs: Vec::new(), unreadable: 0 }
        });
        let mut workspace = s
            .store
            .kv_get(KV_WORKSPACE)
            .unwrap_or_else(|e| {
                eprintln!("workspace load failed: {e}");
                None
            })
            .unwrap_or_default();
        s.resolve_workspace(&mut workspace);
        let chats = s.store.chats(BOOT_CHATS).unwrap_or_else(|e| {
            eprintln!("chats load failed: {e}");
            Vec::new()
        });
        let mut live_chats = s.assistant.live_states();
        let chats = chats
            .into_iter()
            .map(|(id, r)| {
                live_chats.remove(&id).unwrap_or(ChatState {
                    id,
                    rev: 0,
                    title: r.title,
                    updated_at_ms: r.updated_at_ms,
                    options: r.options,
                    status: ChatStatus::Idle,
                    entry_count: r.entry_count,
                })
            })
            .collect();
        let saved_queries = saved::snapshot(&s.store).unwrap_or_else(|e| {
            eprintln!("saved queries load failed: {e}");
            SavedQueries { rev: 0, items: Vec::new() }
        });
        BootSnapshot {
            connections: saved.configs,
            unreadable_connections: saved.unreadable,
            live,
            consoles,
            workspace,
            settings: s.settings(),
            providers: s.provider_states(),
            chats,
            updates: s.updates.state(),
            saved_queries,
            home_dir: files::home_dir(),
        }
    }
}

#[cfg(test)]
mod tests;
