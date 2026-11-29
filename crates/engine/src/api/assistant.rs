use crate::model::*;
use crate::provider::ProbeDepth;
use crate::{Engine, Shared};
use std::sync::atomic::Ordering;

impl Shared {
    pub(crate) fn next_chat_rev(&self) -> u64 {
        self.next_chat_rev.fetch_add(1, Ordering::Relaxed)
    }
}

impl Engine {
    /// The chat with every entry, the running turn's as of now. An unknown id opens a draft with
    /// default options, held in memory until its first message.
    pub async fn assistant_open(&self, chat: ChatId) -> Result<ChatView, ChatError> {
        self.shared.assistant_open(chat)
    }

    /// Validates the model and effort against the provider's last probe. Applies at the next turn.
    pub fn assistant_configure(&self, chat: ChatId, options: ChatOptions) -> Result<ChatState, ChatError> {
        self.shared.assistant_configure(chat, options)
    }

    /// Stores the user entry and starts the turn. `Busy` while a turn runs.
    pub async fn assistant_send(&self, chat: ChatId, request: SendRequest) -> Result<TurnAccepted, SendError> {
        self.shared.assistant_send(chat, request).await
    }

    pub fn assistant_stop(&self, chat: ChatId) {
        self.shared.assistant_stop(chat)
    }

    pub async fn assistant_ask(&self, chat: ChatId, request: AskRequest) -> Result<TurnAccepted, SendError> {
        self.shared.assistant_ask(chat, request).await
    }

    pub fn assistant_stop_turn(&self, chat: ChatId, turn: u32) {
        self.shared.assistant_stop_turn(chat, turn)
    }

    pub fn assistant_approve(
        &self,
        chat: ChatId,
        approval: ApprovalId,
        decision: Decision,
    ) -> Result<(), ApproveError> {
        self.shared.assistant_approve(chat, approval, decision)
    }

    pub async fn assistant_delete(&self, chat: ChatId) {
        self.shared.assistant_delete(chat).await
    }

    /// Full probe of every enabled provider. Fire and forget.
    pub fn provider_refresh(&self) {
        self.shared.probe_all(ProbeDepth::Full);
    }

    /// Asks the Claude CLI for the subscription limits left, bounded by 8 s.
    /// The child sits in a process group that quit kills.
    pub async fn usage_limits(&self) -> LimitsReport {
        self.shared.read_limits().await
    }

    /// Stops every assistant turn, then kills any agent process still alive. The shell calls it
    /// on quit. It returns within `SHUTDOWN_BOUND`, so the shell's own bound must be larger.
    pub async fn shutdown(&self) {
        self.shared.shutdown().await
    }
}
