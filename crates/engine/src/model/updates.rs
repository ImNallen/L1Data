use super::{ChatId, OpenTxn, TabId};
use serde::{Deserialize, Serialize};
use specta::Type;

/// The release line that update checks follow. `Settings` never holds it, because the webview
/// writes `Settings` whole and a stale copy there would switch the track back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum UpdateTrack {
    Stable,
    Nightly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
    pub rev: u64,
    pub track: UpdateTrack,
    pub current_version: String,
    pub status: UpdateStatus,
    /// When the last check came back. A failed check leaves it as it was.
    pub checked_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum UpdateStatus {
    /// Nothing checks. The track can still be chosen.
    Disabled {
        reason: UpdatesOff,
    },
    Idle,
    Checking,
    UpToDate,
    /// `downgrade` means the release is older than the running build, which happens only for a
    /// nightly build on the Stable track. `changes` lists each release after the running build up
    /// to `version`, newest first.
    Available {
        version: String,
        downgrade: bool,
        changes: Vec<ReleaseChanges>,
    },
    /// `percent` is `None` while the server sends no length.
    Downloading {
        version: String,
        downgrade: bool,
        percent: Option<u8>,
        changes: Vec<ReleaseChanges>,
    },
    /// Verified against the built-in key. The engine holds the bytes.
    Downloaded {
        version: String,
        downgrade: bool,
        changes: Vec<ReleaseChanges>,
    },
    Installing {
        version: String,
    },
    Failed {
        failure: UpdateFailure,
    },
}

/// What one release changed, as the feed lists it. Display only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseChanges {
    pub version: String,
    pub items: Vec<ChangeItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChangeItem {
    pub title: String,
    pub author: Option<String>,
    pub pr: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum UpdatesOff {
    DevBuild,
    /// On Linux only the AppImage can replace itself.
    NotAppImage,
    UnsupportedTarget,
    UnknownVersion,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum UpdateFailure {
    Offline,
    BadSignature,
    /// A mounted disk image or a translocated app cannot replace itself.
    ReadOnlyLocation,
    PermissionDenied,
    Other {
        message: String,
    },
}

/// Everything a restart would end, as of the call. The frontend sends it back as what the user
/// accepted, and the engine installs only if that still covers what a restart would end.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RestartImpact {
    /// Tabs with a run, count, commit, rollback, or staged-edit apply in flight.
    pub running: Vec<TabId>,
    pub transactions: Vec<OpenTxn>,
    /// Chats with a running assistant turn.
    pub chats: Vec<ChatId>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum InstallReply {
    /// Nothing was installed. Show `impact`, then call again with it as the acceptance.
    Confirm {
        impact: RestartImpact,
    },
    Restarting,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind")]
pub enum UpdateError {
    /// The update is not in the state the action names. The live snapshot already shows where it is.
    Stale,
    /// A track switch while a download or an install runs.
    Busy,
}
