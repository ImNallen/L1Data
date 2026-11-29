use super::{DatabaseKind, DatabaseRef, ResultRef, RunTarget, TabId};
use serde::{Deserialize, Serialize};
use specta::Type;
use uuid::Uuid;

/// Minted by the frontend (`crypto.randomUUID()`), like `TabId`. A chat reaches the store with its
/// first message; until then it is a draft held in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct ChatId(pub Uuid);

/// Engine-wide monotonic. Lives only while the turn that asked for it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct ApprovalId(pub u64);

/// The provider's id for one tool use (`toolu_…` for Claude). Opaque outside the codec.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct ToolCallId(pub String);

/// A model as its provider names it on its command line (`opus`). Valid only against the last probe.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct ModelId(pub String);

/// An effort level as its provider names it (`high`). Valid only for a model that lists it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct EffortId(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Type)]
pub enum ProviderKind {
    Claude,
}

impl ProviderKind {
    pub const ALL: [ProviderKind; 1] = [ProviderKind::Claude];
}

pub fn default_config(kind: ProviderKind) -> ProviderConfig {
    match kind {
        ProviderKind::Claude => ProviderConfig {
            provider: kind,
            enabled: true,
            display_name: "Claude".into(),
            binary_path: String::new(),
            config_dir: String::new(),
            launch_args: String::new(),
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConfig {
    pub provider: ProviderKind,
    pub enabled: bool,
    pub display_name: String,
    /// Empty means the provider's binary name, looked up on the login shell's PATH, with `.exe`,
    /// `.cmd`, or `.bat` on Windows. `~` expands.
    pub binary_path: String,
    /// Empty means the inherited environment variable, else the provider's default directory.
    pub config_dir: String,
    /// Extra arguments as typed. The provider drops the flags the engine owns.
    pub launch_args: String,
}

impl<'de> Deserialize<'de> for ProviderConfig {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Stored {
            provider: ProviderKind,
            enabled: Option<bool>,
            display_name: Option<String>,
            binary_path: Option<String>,
            config_dir: Option<String>,
            launch_args: Option<String>,
        }
        let s = Stored::deserialize(d)?;
        let default = default_config(s.provider);
        Ok(Self {
            provider: s.provider,
            enabled: s.enabled.unwrap_or(default.enabled),
            display_name: s.display_name.unwrap_or(default.display_name),
            binary_path: s.binary_path.unwrap_or(default.binary_path),
            config_dir: s.config_dir.unwrap_or(default.config_dir),
            launch_args: s.launch_args.unwrap_or(default.launch_args),
        })
    }
}

/// What never changes for a kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub default_name: String,
    pub default_binary: String,
    /// The environment variable that names the config directory: `CLAUDE_CONFIG_DIR`.
    pub config_env: String,
    pub config_dir_default: String,
    pub sign_in_command: String,
    /// Launch-argument flags the engine ignores, listed under the field.
    pub owned_flags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProviderState {
    /// Not `kind`: `AppEvent` is tagged on `kind`.
    pub provider: ProviderKind,
    pub rev: u64,
    pub info: ProviderInfo,
    /// The engine-owned flags in the saved launch arguments, as typed, which it drops.
    pub ignored_flags: Vec<String>,
    /// A probe runs. `outcome` stays on screen meanwhile.
    pub checking: bool,
    pub checked_at_ms: Option<i64>,
    /// `None` until the first probe finishes.
    pub outcome: Option<ProbeOutcome>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ProbeOutcome {
    Ready {
        version: String,
        plan: Option<String>,
        models: Vec<ModelOption>,
    },
    SignedOut {
        version: String,
    },
    NotFound {
        binary: String,
    },
    /// Found, but the version check, the sign-in check, or the handshake failed or timed out.
    Broken {
        version: Option<String>,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    pub id: ModelId,
    pub label: String,
    pub description: String,
    /// Empty when the model takes no effort setting.
    pub efforts: Vec<EffortOption>,
    /// New chats start on it.
    pub recommended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EffortOption {
    pub id: EffortId,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LimitsReport {
    /// When the last read finished.
    pub checked_at_ms: i64,
    /// One per `ProviderKind::ALL`, in that order.
    pub sources: Vec<SourceLimits>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SourceLimits {
    pub source: ProviderKind,
    /// The provider's display name.
    pub name: String,
    pub outcome: LimitsOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum LimitsOutcome {
    /// `plan` is the short tier the header shows after the name: "Max".
    Ready {
        plan: Option<String>,
        windows: Vec<LimitWindow>,
    },
    /// Signed in with no subscription limits: an API key, Bedrock, Vertex.
    NoLimits {
        plan: Option<String>,
    },
    SignedOut {
        sign_in_command: String,
    },
    NotFound {
        binary: String,
    },
    /// The CLI started but the exchange failed, timed out, or returned a shape we cannot read.
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LimitWindow {
    /// Stable within a source: "session", "weekly_all", "weekly_scoped:Opus".
    pub id: String,
    /// "Session", "Weekly", "Weekly · Opus".
    pub label: String,
    /// Remaining, 0..=100.
    pub left_percent: u8,
    pub resets_at_ms: Option<i64>,
    pub level: LimitLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum LimitLevel {
    Normal,
    Low,
    Exhausted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum Permission {
    /// Every `run_query` waits for Run or Deny.
    AskFirst,
    /// A read that calls only vetted built-in functions runs without asking. Anything else asks,
    /// with `ApprovalReason::Unvetted` naming what.
    Auto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatOptions {
    pub provider: ProviderKind,
    pub model: ModelId,
    pub effort: Option<EffortId>,
    pub permission: Permission,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatState {
    pub id: ChatId,
    /// From one engine-wide counter that every chat and entry snapshot shares.
    pub rev: u64,
    /// The first line of the first message, cut at 60 chars. Empty for a draft.
    pub title: String,
    pub updated_at_ms: i64,
    pub options: ChatOptions,
    pub status: ChatStatus,
    /// Entries are numbered `0..entry_count`.
    pub entry_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ChatStatus {
    /// Opened, never sent to. Not stored, not listed.
    Draft,
    Idle,
    /// `turn` is the seq of the user entry that started it.
    Running {
        turn: u32,
        started_at_ms: i64,
        phase: TurnPhase,
    },
    /// A tombstone, so the live store drops the chat by the same keep-higher rule.
    Deleted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum TurnPhase {
    Starting,
    Working,
    AwaitingApproval,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatView {
    pub state: ChatState,
    /// Every entry in seq order, the running turn's as of now.
    pub entries: Vec<EntrySnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EntrySnapshot {
    pub chat_id: ChatId,
    pub seq: u32,
    pub rev: u64,
    /// The seq of the user entry that opened this entry's turn. A user entry names itself.
    pub turn: u32,
    pub entry: Entry,
}

/// Stored verbatim in `chat_entries.json`. A stored row this build cannot parse loads as `Unreadable`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum Entry {
    User {
        at_ms: i64,
        text: String,
        context: Option<SentContext>,
        attachment: Option<Attachment>,
    },
    Text {
        blocks: Vec<ReplyBlock>,
        done: bool,
    },
    Tool {
        call: ToolCallId,
        tool: ToolUse,
        status: ToolStatus,
    },
    /// Shown when the engine had to change course, such as a lost provider session.
    Notice {
        text: String,
    },
    /// Closes every turn.
    End {
        at_ms: i64,
        outcome: TurnOutcome,
        suggestions: Vec<String>,
        #[serde(default)]
        ask: Option<AskOutcome>,
    },
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SentContext {
    pub database_kind: Option<DatabaseKind>,
    pub db: Option<DatabaseRef>,
    /// As named at send, so the chip reads right after a rename or a delete.
    pub connection_name: Option<String>,
    pub tab_title: String,
    pub ask: Option<AskSource>,
}

impl<'de> Deserialize<'de> for SentContext {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Stored {
            database_kind: Option<DatabaseKind>,
            db: Option<DatabaseRef>,
            connection_name: Option<String>,
            tab_title: String,
            ask: Option<AskSource>,
        }
        let Stored { database_kind, db, connection_name, tab_title, ask } = Stored::deserialize(d)?;
        Ok(Self {
            database_kind: database_kind.or(db.as_ref().map(|_| DatabaseKind::Postgres)),
            db,
            connection_name,
            tab_title,
            ask,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub tab_title: String,
    pub columns: Vec<String>,
    /// What the model saw: at most 100 rows, cells cut at 200 chars.
    pub rows: Vec<Vec<Option<String>>>,
    pub total_rows: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ReplyBlock {
    Markdown {
        text: String,
    },
    Replacement {
        sql: String,
    },
    /// A fenced SQL block. `relations` and `vetted` are filled when the fence closes.
    Sql {
        sql: String,
        relations: Vec<String>,
        vetted: bool,
        complete: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ToolUse {
    DescribeTables {
        tables: Vec<String>,
    },
    SearchCatalog {
        query: String,
    },
    RunQuery {
        sql: String,
        purpose: String,
        relations: Vec<String>,
    },
    /// A tool the engine does not serve. Always refused.
    Other {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ToolStatus {
    Running,
    AwaitingApproval {
        approval: ApprovalId,
        reason: ApprovalReason,
    },
    Done {
        result: ToolResult,
    },
    /// `message` is what the model got.
    Failed {
        message: String,
    },
    /// `stopped` is true when Stop denied it, false when the user pressed Deny.
    Denied {
        stopped: bool,
    },
    /// The turn ended before an answer.
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ApprovalReason {
    AskFirst,
    /// The query uses what the engine cannot vouch for as read-only: the called functions off
    /// its allowlist, as written, plus `U& escape` or `SELECT INTO`. Auto asks for these too.
    Unvetted {
        functions: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ToolResult {
    Described {
        found: Vec<String>,
        missing: Vec<String>,
    },
    Found {
        matches: u16,
    },
    /// The preview the model saw. `more` is true when the query had more rows.
    Rows {
        columns: Vec<String>,
        rows: Vec<Vec<Option<String>>>,
        more: bool,
        elapsed_ms: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum TurnOutcome {
    Completed,
    Stopped,
    /// The app quit or crashed mid-turn. Written when the chat next opens.
    Lost,
    Failed {
        error: AgentError,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum AgentError {
    NotFound {
        binary: String,
    },
    SignedOut,
    /// `detail` is the end of its stderr.
    Exited {
        code: Option<i32>,
        detail: String,
    },
    /// An API failure, a rate limit, an overload.
    Provider {
        message: String,
    },
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SendRequest {
    pub text: String,
    pub tab: Option<TabContext>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AskRequest {
    pub text: String,
    pub tab_id: TabId,
    pub db: Option<DatabaseRef>,
    pub schema: Option<String>,
    pub source: AskSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AskSource {
    pub scope: AskScope,
    pub sql: String,
    pub draft: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum AskScope {
    Selection,
    Cell,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum AskOutcome {
    Answer,
    Replacement { sql: String },
    Invalid { message: String },
}

/// The active tab when the user pressed Send. The engine reads SQL out of `text` itself.
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TabContext {
    pub tab_id: TabId,
    pub title: String,
    pub db: Option<DatabaseRef>,
    pub text: String,
    /// UTF-16 offsets, as for `RunRequest::Script`.
    pub target: RunTarget,
    /// The result the tab shows, when the attach button is on.
    pub attach: Option<ResultRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TurnAccepted {
    /// The seq of the stored user entry.
    pub turn: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
pub enum Decision {
    Run,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum SendError {
    Busy,
    EmptyMessage,
    ProviderOff {
        provider: ProviderKind,
    },
    /// The chat's model left the provider's list since it was picked.
    UnknownModel {
        model: ModelId,
    },
    /// A newer run replaced the attached result.
    AttachmentGone,
    Store {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum ChatError {
    UnknownModel { model: ModelId },
    UnsupportedEffort { effort: EffortId },
    Store { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind")]
pub enum ApproveError {
    /// Answered already, denied by Stop, expired, or another chat's.
    NotPending,
}
