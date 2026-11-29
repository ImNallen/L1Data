use serde::{Deserialize, Serialize};
use specta::Type;
use uuid::Uuid;

mod assistant;
mod catalog;
mod connections;
mod console;
mod edits;
mod history;
mod imports;
mod notebooks;
mod results;
mod settings;
mod updates;
mod workspace;

pub use assistant::*;
pub use catalog::*;
pub use connections::*;
pub use console::*;
pub use edits::*;
pub use history::*;
pub use imports::*;
pub use notebooks::*;
pub use results::*;
pub use settings::*;
pub use updates::*;
pub use workspace::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct ConnectionId(pub Uuid);

/// Minted by the frontend (`crypto.randomUUID()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct TabId(pub Uuid);

/// Minted by the frontend (`crypto.randomUUID()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct NotebookId(pub Uuid);

/// Engine-wide monotonic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Type)]
pub struct RunId(pub u64);

/// UTF-16 code-unit offset into the editor document as sent in `RunRequest::Script.text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct DocOffset(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DocRange {
    pub from: DocOffset,
    pub to: DocOffset,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BootSnapshot {
    pub connections: Vec<ConnectionConfig>,
    /// Saved connections that do not parse, such as ones a newer build saved. They are not in `connections`.
    pub unreadable_connections: u32,
    pub live: Vec<ConnectionState>,
    pub consoles: Vec<ConsoleState>,
    pub workspace: Workspace,
    pub settings: Settings,
    pub providers: Vec<ProviderState>,
    /// Stored chats, newest first, at most 200.
    pub chats: Vec<ChatState>,
    pub updates: UpdateState,
    pub saved_queries: SavedQueries,
    /// Spelled as a file binding's folder is, so the paths under it start with it. The UI shows it as `~`.
    pub home_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum AppEvent {
    ConnectionChanged(ConnectionState),
    /// Throttled to at most 10/s per console while streaming.
    ConsoleChanged(ConsoleState),
    ConsoleOutput {
        tab_id: TabId,
        entries: Vec<OutputEntry>,
    },
    HistoryAppended(HistoryEntry),
    ProviderChanged(ProviderState),
    ChatChanged(ChatState),
    /// Coalesced to at most 20/s per chat while a text block streams.
    ChatEntryChanged(EntrySnapshot),
    UpdateChanged(UpdateState),
    SavedQueriesChanged(SavedQueries),
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod database_compatibility_tests;
