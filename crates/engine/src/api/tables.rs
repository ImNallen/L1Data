use crate::console::{Console, SessionSlot, Work};
use crate::model::*;
use crate::{Engine, console, edits, import, session, writes};
use std::sync::atomic::Ordering;

impl Engine {
    /// Whether a SQL Server table tab's grid can stage edits, and which columns and actions it allows. Submit checks
    /// again inside its transaction.
    pub async fn table_edit_support(
        &self,
        tab: TabId,
        schema: String,
        table: String,
    ) -> Result<EditSupport, ApplyError> {
        edits::support(&self.shared, tab, schema, table).await
    }

    /// Applies staged table edits on the tab's own session, all or nothing. On PostgreSQL with no transaction open,
    /// auto-commit mode commits them and manual mode leaves them in a new open transaction; inside an open
    /// transaction they run under a savepoint, so a failure leaves that transaction as it was. SQL Server goes
    /// through `edits::apply`.
    pub async fn table_apply(
        &self,
        tab: TabId,
        changes: TableChanges,
        confirmed: Option<WriteDigest>,
    ) -> Result<ApplySummary, ApplyError> {
        let s = &self.shared;
        let console = s.console(tab).ok_or(ApplyError::NotConfigured)?;
        let config = console.inner.lock().await.config.clone();
        let connection = s.config(config.connection_id).ok_or(ApplyError::NotConfigured)?;
        if connection.database_kind == DatabaseKind::SqlServer {
            return edits::apply(s, tab, changes, confirmed).await;
        }
        s.connect(config.connection_id).await.map_err(|error| ApplyError::Connect { error })?;
        let catalog = self.catalog(config.db()).await.map_err(|_| ApplyError::NotConfigured)?;
        let relation = catalog.relation(&changes.schema, &changes.table).ok_or(ApplyError::NotConfigured)?;
        let pk = relation.pk_columns();
        let full_key = |key: &[CellWrite]| {
            !pk.is_empty() && key.len() == pk.len() && pk.iter().all(|p| key.iter().any(|k| &k.column == p))
        };
        if !changes.deletes.iter().all(|d| full_key(&d.key)) || !changes.updates.iter().all(|u| full_key(&u.key)) {
            return Err(ApplyError::NoPrimaryKey);
        }

        let plan = session::plan_edits(&changes, relation)?;

        let needs_session = matches!(console.inner.lock().await.session, SessionSlot::Empty | SessionSlot::Lost { .. });
        let mut fresh = None;
        if needs_session {
            fresh = Some(s.open_tab_session(&config).await.map_err(|error| ApplyError::Connect { error })?);
        }

        let (mut session, txn, stop, (open, finish, undo), run_id, writes_stay_unasked) = {
            let mut inner = console.inner.lock().await;
            let current = s.config(inner.config.connection_id).ok_or(ApplyError::NotConfigured)?;
            if current.database_kind == DatabaseKind::SqlServer
                || matches!(&inner.session, SessionSlot::Idle(idle) if idle.database_kind() == DatabaseKind::SqlServer)
            {
                return Err(ApplyError::Busy);
            }
            if inner.config != config {
                return Err(ApplyError::Busy);
            }
            if let Some(idle) = fresh {
                match inner.session {
                    SessionSlot::Empty | SessionSlot::Lost { .. } => inner.session = SessionSlot::Idle(idle),
                    SessionSlot::Idle(_) => {}
                    SessionSlot::Busy { .. } => return Err(ApplyError::Busy),
                }
            }
            if inner.txn == TxnState::Aborted {
                return Err(ApplyError::TransactionAborted);
            }
            let txn = inner.txn;
            let wrap = if txn == TxnState::Active {
                (
                    "SAVEPOINT l1_apply",
                    Some("RELEASE SAVEPOINT l1_apply"),
                    "ROLLBACK TO SAVEPOINT l1_apply; RELEASE SAVEPOINT l1_apply",
                )
            } else {
                ("BEGIN", (config.mode == TxnMode::AutoCommit).then_some("COMMIT"), "ROLLBACK")
            };
            let sent: Vec<&str> =
                std::iter::once(wrap.0).chain(plan.iter().map(|edit| edit.sql.as_str())).chain(wrap.1).collect();
            let SessionSlot::Idle(idle) = &inner.session else { return Err(ApplyError::Busy) };
            let target = writes::Target {
                saved: &current,
                opened: idle.opened(),
                console: &config,
                txn,
                unasked: &inner.unasked,
            };
            let checked = match writes::check(&target, &sent, confirmed.as_ref()) {
                Ok(checked) => checked,
                Err(confirmation) => {
                    console.publish(&mut inner, s);
                    return Err(ApplyError::ConfirmWrites { confirmation });
                }
            };
            let writes_stay_unasked = checked.writes_stay_unasked();
            let run_id = s.next_run_id();
            let Some((session, stop)) = console.take_session(&mut inner, run_id, Work::Edit(checked)) else {
                return Err(ApplyError::Busy);
            };
            console.publish(&mut inner, s);
            (session, txn, stop, wrap, run_id, writes_stay_unasked)
        };

        let shared = s.clone();
        let task_console = console.clone();
        let applied = s.run_holding(console.clone(), run_id, async move {
            let s = &shared;
            let console = &task_console;
            let inside = txn == TxnState::Active;
            let mut lines = Vec::new();
            let mut outcome: Result<(), ApplyError> = async {
                session.batch(open).await.map_err(|e| ApplyError::Transaction { error: e })?;
                for (i, edit) in plan.iter().enumerate() {
                    let change = &edit.change;
                    let sql = &edit.sql;
                    if stop.load(Ordering::Relaxed) {
                        return Err(ApplyError::Transaction { error: session::error("Cancelled") });
                    }
                    let statement = i as u16;
                    lines.push(console::statement_line(statement, sql));
                    let started = std::time::Instant::now();
                    let executed = session.execute_edit(edit).await;
                    let elapsed_ms = console::elapsed_ms(started);
                    lines.extend(session.drain_notices());
                    let rows = match executed {
                        Ok(rows) => rows,
                        Err(e) => {
                            let error = e;
                            lines.push(OutputBody::Error { statement: Some(statement), error: error.clone() });
                            return Err(ApplyError::Failed { change: *change, error });
                        }
                    };
                    let verb = match change.kind {
                        ChangeKind::Insert => "INSERT 0",
                        ChangeKind::Update => "UPDATE",
                        ChangeKind::Delete => "DELETE",
                    };
                    lines.push(OutputBody::Command { statement, tag: format!("{verb} {rows}"), elapsed_ms });
                    if change.kind != ChangeKind::Insert && rows != 1 {
                        return Err(ApplyError::RowMismatch { change: *change, rows });
                    }
                }
                if let Some(finish) = finish {
                    session.batch(finish).await.map_err(|error| ApplyError::OutcomeUnknown { error })?;
                }
                Ok(())
            }
            .await;
            if outcome.is_err()
                && let Err(rollback) = session.batch(undo).await
            {
                let message = format!(
                    "Staged edits failed; rollback also failed: {}. The session was retired. Commit outcome may be unknown.",
                    rollback.message
                );
                session.retire(message.clone());
                outcome = Err(ApplyError::OutcomeUnknown { error: session::error(message) });
            }
            let after = session.observed_txn().unwrap_or(match (&outcome, inside, finish) {
                (_, true, _) => TxnState::Active,
                (Ok(()), false, None) => TxnState::Active,
                _ => TxnState::Idle,
            });
            let lost = session.closed_reason_settled(None).await;
            lines.extend(session.drain_notices());
            if let Err(ApplyError::Transaction { error } | ApplyError::OutcomeUnknown { error }) = &outcome {
                lines.push(OutputBody::Error { statement: None, error: error.clone() });
            }
            console.output_all(s, run_id, lines);
            let held = writes_stay_unasked && outcome.is_ok();
            let ended = !inside && (finish.is_some() || outcome.is_err());
            let returned = console.edit(s, run_id, |inner| {
                if held {
                    plan.iter().for_each(|edit| inner.unasked.add(&edit.sql));
                }
                if ended {
                    inner.unasked = WriteList::default();
                }
                Console::return_session(inner, session, after, lost)
            });
            if let Ok(Some((db, owed))) = returned.await {
                s.schedule_refreshes(db, owed);
            }
            outcome.map(|()| ApplySummary { committed: after == TxnState::Idle })
        });
        applied.await.unwrap_or_else(|| {
            Err(ApplyError::OutcomeUnknown {
                error: session::error("The edit stopped inside L1 Data and its session was closed."),
            })
        })
    }

    pub async fn table_import_prepare(
        &self,
        tab: TabId,
        target: ImportTarget,
        file: String,
    ) -> Result<ImportSourceId, ImportError> {
        import::prepare(&self.shared, tab, target, file).await
    }

    pub async fn table_import_preview(
        &self,
        tab: TabId,
        source: ImportSourceId,
        header: bool,
    ) -> Result<ImportPreview, ImportError> {
        import::preview(&self.shared, tab, source, header).await
    }

    pub async fn table_import(
        &self,
        tab: TabId,
        request: ImportRequest,
        confirmed: Option<WriteDigest>,
    ) -> Result<ImportSummary, ImportError> {
        import::import(&self.shared, tab, request, confirmed).await
    }

    pub async fn table_import_discard(&self, tab: TabId, source: ImportSourceId) -> Result<(), ImportError> {
        import::discard(&self.shared, tab, source).await
    }
}
