use super::PROBE_TIMEOUT;
use crate::console::{Console, SessionSlot, Work};
use crate::model::*;
use crate::session::Session;
use crate::{Engine, Shared, console, session, sql, txn, writes};
use std::sync::Arc;
use std::sync::atomic::Ordering;

impl Shared {
    pub(crate) async fn open_tab_session(
        &self,
        console: &ConsoleConfigView,
    ) -> Result<console::IdleSession, ConnectError> {
        let saved = self
            .config(console.connection_id)
            .ok_or_else(|| ConnectError::Network { message: "unknown connection".into() })?;
        let instance = self.instance(saved.id);
        let database = instance
            .as_ref()
            .map_or(console.database.as_str(), |instance| instance.canonical_database(&console.database));
        let params = self.params(&saved, database)?;
        let session = Box::pin(Session::open(&params, console.schema.as_deref(), &self.timezone)).await?;
        Ok(console::IdleSession::new(session, saved))
    }

    /// Consoles of `id` with an open transaction, with `has_writes` probed on their idle sessions.
    /// The probe takes the session out like a run does, so the lock is not held across the query.
    /// The probes run together, each for at most `PROBE_TIMEOUT`, so a stalled network delays the
    /// check once rather than forever. A probe with no answer counts as writes.
    pub(crate) async fn open_transactions(self: &Arc<Self>, consoles: &[Arc<Console>]) -> Vec<OpenTxn> {
        let probes = consoles.iter().map(|console| async move {
            let run_id = self.next_run_id();
            let taken = {
                let mut inner = console.inner.lock().await;
                if inner.txn == TxnState::Idle {
                    return None;
                }
                let taken = console.take_session(&mut inner, run_id, Work::Probe);
                if taken.is_some() {
                    console.publish(&mut inner, self);
                }
                taken
            };
            let has_writes = match taken {
                None => true,
                Some((mut session, _stop)) => {
                    let has_writes = tokio::time::timeout(PROBE_TIMEOUT, session.has_writes()).await.unwrap_or(true);
                    let lost = session.closed_reason();
                    let edited = console
                        .edit(self, run_id, |inner| {
                            let txn = inner.txn;
                            Console::return_session(inner, session, txn, lost)
                        })
                        .await;
                    if let Ok(Some((db, owed))) = edited {
                        self.schedule_refreshes(db, owed);
                    }
                    has_writes
                }
            };
            Some(OpenTxn { tab_id: console.tab, has_writes })
        });
        futures_util::future::join_all(probes).await.into_iter().flatten().collect()
    }

    async fn console_txn_command(
        self: &Arc<Self>,
        tab: TabId,
        commit: bool,
        confirmed: Option<WriteDigest>,
    ) -> Result<(), TxnError> {
        let console = self.console(tab).ok_or(TxnError::NoTransaction)?;
        let (mut session, commits, run_id) = {
            let mut inner = console.inner.lock().await;
            let idle = match &inner.session {
                SessionSlot::Busy { .. } => return Err(TxnError::Busy),
                SessionSlot::Empty | SessionSlot::Lost { .. } => return Err(TxnError::NoTransaction),
                SessionSlot::Idle(_) if inner.txn == TxnState::Idle => return Err(TxnError::NoTransaction),
                SessionSlot::Idle(idle) => idle,
            };
            let work = if commit && inner.txn != TxnState::Aborted {
                let saved = self.config(inner.config.connection_id).ok_or(TxnError::NoTransaction)?;
                let target = writes::Target {
                    saved: &saved,
                    opened: idle.opened(),
                    console: &inner.config,
                    txn: inner.txn,
                    unasked: &inner.unasked,
                };
                Work::Commit(
                    writes::check(&target, &["COMMIT"], confirmed.as_ref())
                        .map_err(|confirmation| TxnError::ConfirmWrites { confirmation })?,
                )
            } else {
                Work::Rollback
            };
            let commits = matches!(work, Work::Commit(_));
            let run_id = self.next_run_id();
            let (session, _stop) = console.take_session(&mut inner, run_id, work).expect("slot is idle");
            console.publish(&mut inner, self);
            (session, commits, run_id)
        };
        let shared = self.clone();
        let task_console = console.clone();
        let finished = self.run_holding(console.clone(), run_id, async move {
            let this = &shared;
            let console = &task_console;
            let (kind, sql) =
                if commits { (sql::StmtKind::Commit, "COMMIT") } else { (sql::StmtKind::Rollback, "ROLLBACK") };
            let started = std::time::Instant::now();
            let mut result = session.finish_transaction(commits).await;
            let elapsed_ms = console::elapsed_ms(started);
            let fatal = result.as_ref().err().filter(|e| e.severity == "FATAL").map(|e| e.message.clone());
            let lost = session.closed_reason_settled(fatal).await;
            if commits
                && lost.is_some()
                && let Err(error) = &mut result
            {
                error.message = format!("Commit outcome is unknown because the session was lost: {}", error.message);
            }
            let mut lines = vec![console::statement_line(0, sql)];
            lines.extend(session.drain_notices());
            lines.push(match &result {
                Ok(()) => OutputBody::Command { statement: 0, tag: sql.into(), elapsed_ms },
                Err(error) => OutputBody::Error { statement: Some(0), error: error.clone() },
            });
            console.output_all(this, run_id, lines);
            let outcome = if result.is_ok() { txn::StmtOutcome::Ok } else { txn::StmtOutcome::Err };
            let edited = console
                .edit(this, run_id, |inner| {
                    let txn = session.observed_txn().unwrap_or_else(|| txn::txn_after(inner.txn, &kind, outcome));
                    if txn::ended(&kind, outcome, session.observed_txn()) {
                        inner.unasked = WriteList::default();
                    }
                    let retired = Console::return_session(inner, session, txn, lost);
                    retired.or_else(|| inner.finish_refreshes(commits && result.is_ok()))
                })
                .await;
            if let Ok(Some((db, owed))) = edited {
                this.schedule_refreshes(db, owed);
            }
            match result {
                Ok(()) if commit && !commits => Err(TxnError::RolledBack),
                Ok(()) => Ok(()),
                Err(error) => Err(TxnError::Query(error)),
            }
        });
        finished.await.unwrap_or_else(|| {
            let what = if commits { "Commit outcome is unknown: the commit" } else { "The rollback" };
            Err(TxnError::Query(session::error(format!("{what} stopped inside L1 Data and its session was closed."))))
        })
    }
}

impl Engine {
    /// A connection, database, or mode change needs an idle tab with no open transaction. A
    /// connection or database change also resets the session.
    pub async fn console_configure(&self, tab: TabId, c: ConsoleConfig) -> Result<ConsoleState, ConfigureError> {
        let s = &self.shared;
        s.config(c.connection_id).ok_or(ConfigureError::UnknownConnection)?;
        let mut view =
            ConsoleConfigView { connection_id: c.connection_id, database: c.database, schema: c.schema, mode: c.mode };
        let console = {
            let mut map = s.consoles.write();
            map.entry(tab).or_insert_with(|| Arc::new(Console::new(tab, view.clone()))).clone()
        };
        let mut inner = console.inner.lock().await;
        if let Some(instance) = s.instance(view.connection_id) {
            view.database = instance.canonical_database(&view.database).to_owned();
        }
        let previous = inner.config.connection_id;
        let target_changed = inner.config.connection_id != view.connection_id || inner.config.database != view.database;
        let mode_changed = inner.config.mode != view.mode;
        if target_changed || mode_changed {
            if matches!(inner.session, SessionSlot::Busy { .. }) {
                return Err(ConfigureError::Busy);
            }
            if inner.txn != TxnState::Idle {
                return Err(ConfigureError::TransactionOpen);
            }
        }
        let due = if target_changed {
            let due = inner.finish_refreshes(false);
            inner.end_session(SessionSlot::Empty);
            due
        } else {
            None
        };
        if inner.config != view {
            inner.import = None;
        }
        inner.config = view.clone();
        let state = console.publish(&mut inner, s);
        drop(inner);
        if let Some((db, owed)) = due {
            s.schedule_refreshes(db, owed);
        }
        s.reconcile(view.connection_id);
        if previous != view.connection_id {
            s.reconcile(previous);
        }
        Ok(state)
    }

    pub async fn console_commit(&self, tab: TabId, confirmed: Option<WriteDigest>) -> Result<(), TxnError> {
        self.shared.console_txn_command(tab, true, confirmed).await
    }

    pub async fn console_rollback(&self, tab: TabId) -> Result<(), TxnError> {
        self.shared.console_txn_command(tab, false, None).await
    }

    pub async fn console_close(&self, tab: TabId, force: bool) -> Result<(), DisconnectError> {
        let s = &self.shared;
        let Some(console) = s.console(tab) else { return Ok(()) };
        if !force {
            let open = s.open_transactions(std::slice::from_ref(&console)).await;
            if !open.is_empty() {
                return Err(DisconnectError::OpenTransactions { tabs: open });
            }
        }
        console.closed.store(true, Ordering::Relaxed);
        console.drop_session(s).await;
        s.consoles.write().remove(&tab);
        let connection_id = console.latest.lock().config.connection_id;
        s.reconcile(connection_id);
        Ok(())
    }
}
