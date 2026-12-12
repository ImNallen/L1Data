use crate::connection::Instance;
use crate::console::{Console, PlannedStmt, RunPlan, SessionSlot, Work};
use crate::model::*;
use crate::{Engine, Shared, console, explain, export, params, showplan, sql, text, txn, writes};
use std::sync::Arc;
use std::sync::atomic::Ordering;

struct PlannedRun {
    console: Arc<Console>,
    config: ConsoleConfigView,
    connection: ConnectionConfig,
    instance: Arc<Instance>,
    explain: Option<explain::ExplainMode>,
    page: Option<console::TablePage>,
    script: params::ExecutableScript,
    statements: Vec<PlannedStmt>,
    sources: Vec<CellSource>,
    used_params: Vec<String>,
}

impl PlannedRun {
    /// The saved connection, while the console still targets what `plan_run` planned.
    fn current(&self, s: &Shared, inner: &console::ConsoleInner) -> Result<ConnectionConfig, RunError> {
        let current = s.config(inner.config.connection_id).ok_or(RunError::NotConfigured)?;
        let mut config = inner.config.clone();
        if config.connection_id == self.instance.config.id {
            config.database = self.instance.canonical_database(&config.database).to_owned();
        }
        if config != self.config {
            return Err(RunError::Busy);
        }
        Ok(current)
    }
}

enum Admitted {
    Run { checked: writes::WritesChecked, read_only: writes::ReadOnly },
    Explain(explain::Prepared),
    Showplan(showplan::Prepared),
}

/// The Production verdict on `planned` for the console state in `inner`, with `opened` as the session's config.
fn admit(
    planned: &PlannedRun,
    inner: &console::ConsoleInner,
    current: &ConnectionConfig,
    opened: &ConnectionConfig,
    confirmed: Option<&WriteDigest>,
) -> Result<Admitted, RunError> {
    let params::ExecutableScript { text, spans, ranges, changed } = &planned.script;
    let target =
        writes::Target { saved: current, opened, console: &planned.config, txn: inner.txn, unasked: &inner.unasked };
    if let Some(mode) = planned.explain {
        if current.database_kind == DatabaseKind::SqlServer {
            let analyze = matches!(mode, explain::ExplainMode::Analyze);
            return showplan::prepare(analyze, text, spans, &target, confirmed).map(Admitted::Showplan);
        }
        let prepared = explain::prepare(mode, current.database_kind, inner.txn, text, spans, &target, confirmed)?;
        return Ok(Admitted::Explain(prepared.source(ranges[0].from, changed[0])));
    }
    let sent: Vec<&str> = spans.iter().map(|span| span.text(text)).collect();
    debug_assert_eq!(sent.len(), planned.statements.len(), "the fence bits index the planned statements");
    writes::check_run(&target, &sent, &inner.proven, confirmed)
        .map(|(checked, read_only)| Admitted::Run { checked, read_only })
        .map_err(|confirmation| RunError::ConfirmWrites { confirmation })
}

impl Engine {
    /// Everything `console_run` decides before it needs a session: the Busy check, connect, the canonical database,
    /// the prepared SQL, the statement plan, and the explain mode.
    async fn plan_run(&self, tab: TabId, r: RunRequest) -> Result<PlannedRun, RunError> {
        let s = &self.shared;
        let console = s.console(tab).ok_or(RunError::NotConfigured)?;
        let (mut config, busy) = {
            let inner = console.inner.lock().await;
            (inner.config.clone(), matches!(inner.session, SessionSlot::Busy { .. }))
        };
        let connection = s.config(config.connection_id).ok_or(RunError::NotConfigured)?;
        if busy {
            return Err(RunError::Busy);
        }
        s.connect(config.connection_id).await.map_err(|error| RunError::Connect { error })?;
        let instance = s.instance(config.connection_id).ok_or(RunError::NotConfigured)?;
        config.database = instance.canonical_database(&config.database).to_owned();
        if instance.config.database_kind == DatabaseKind::SqlServer && !instance.knows(&config.database) {
            return Err(RunError::NotConfigured);
        }

        let mut explain_mode = None;
        let mut page = None;
        let mut sources = Vec::new();
        let mut used_params = Vec::new();
        let executable = match r {
            RunRequest::Script { text, target, mode, params, cells } => {
                explain_mode = mode.explain();
                let values = params::Values::new(params)?;
                let (script, inlined, used) =
                    params::prepare(text, target, connection.database_kind, &values, &cells)?.executable()?;
                sources = inlined;
                used_params = used;
                script
            }
            RunRequest::TablePage { schema, table, page: index, query } => {
                let catalog = self.catalog(config.db()).await.map_err(|_| RunError::NotConfigured)?;
                let relation = catalog.relation(&schema, &table).cloned();
                let size = s.settings().table_page_size.max(1);
                let window = Some((size, u64::from(index) * u64::from(size)));
                let text =
                    text::table_browse(connection.database_kind, &schema, &table, relation.as_ref(), &query, window)
                        .map_err(|_| RunError::BadFilter)?;
                let all =
                    text::table_browse(connection.database_kind, &schema, &table, relation.as_ref(), &query, None)
                        .map_err(|_| RunError::BadFilter)?;
                page =
                    Some(console::TablePage { rerun: export::rerun(connection.database_kind, &all, true), relation });
                let spans = text::pick(&text, sql::ByteTarget::All, connection.database_kind)
                    .map_err(|_| RunError::BadFilter)?;
                if spans.len() != 1 {
                    return Err(RunError::BadFilter);
                }
                let ranges = spans.iter().map(|span| text::OffsetMap::new(&text).range(span)).collect();
                let changed = vec![false; spans.len()];
                params::ExecutableScript { text, spans, ranges, changed }
            }
        };
        let params::ExecutableScript { text, spans, ranges, changed } = &executable;
        if spans.len() > usize::from(u16::MAX) {
            return Err(RunError::Unsupported { what: "Too many execution units".into() });
        }
        if spans.is_empty() {
            return Err(RunError::NoStatement);
        }
        if explain_mode.is_none() && connection.database_kind == DatabaseKind::SqlServer {
            for span in spans {
                sql::tsql::validate_batch(span.text(text)).map_err(|what| RunError::Unsupported { what })?;
            }
        }
        let statements: Vec<PlannedStmt> = if explain_mode.is_some() {
            Vec::new()
        } else {
            spans
                .iter()
                .enumerate()
                .map(|(index, span)| {
                    let sql = span.text(text);
                    let kind = text::classify(sql, connection.database_kind);
                    let transaction = txn::plan(connection.database_kind, config.mode, &kind, sql);
                    PlannedStmt { span: *span, origin: ranges[index].from, changed: changed[index], kind, transaction }
                })
                .collect()
        };
        if statements.iter().any(|p| p.kind == sql::StmtKind::CopyStdio) {
            return Err(RunError::Unsupported { what: "COPY FROM STDIN / TO STDOUT".into() });
        }
        Ok(PlannedRun {
            console,
            config,
            connection,
            instance,
            explain: explain_mode,
            page,
            script: executable,
            statements,
            sources,
            used_params,
        })
    }

    pub async fn console_run(
        &self,
        tab: TabId,
        r: RunRequest,
        confirmed: Option<WriteDigest>,
    ) -> Result<RunAccepted, RunError> {
        let s = &self.shared;
        let planned = self.plan_run(tab, r).await?;
        let console = planned.console.clone();

        let mut fresh = None;
        let needs_session = matches!(console.inner.lock().await.session, SessionSlot::Empty | SessionSlot::Lost { .. });
        if needs_session {
            fresh = Some(s.open_tab_session(&planned.config).await.map_err(|error| RunError::Connect { error })?);
        }

        let mut inner = console.inner.lock().await;
        let current = planned.current(s, &inner)?;
        inner.config.database = planned.config.database.clone();
        if let Some(idle) = fresh {
            match inner.session {
                SessionSlot::Empty | SessionSlot::Lost { .. } => inner.session = SessionSlot::Idle(idle),
                SessionSlot::Idle(_) => {}
                SessionSlot::Busy { .. } => return Err(RunError::Busy),
            }
        }
        let SessionSlot::Idle(idle) = &inner.session else { return Err(RunError::Busy) };
        let admitted = match admit(&planned, &inner, &current, idle.opened(), confirmed.as_ref()) {
            Ok(admitted) => admitted,
            Err(RunError::ConfirmWrites { confirmation }) => {
                console.publish(&mut inner, s);
                return Err(RunError::ConfirmWrites { confirmation });
            }
            Err(error) => return Err(error),
        };
        let PlannedRun { config, connection, page, script, statements, sources, used_params, .. } = planned;
        let params::ExecutableScript { text, ranges, .. } = script;
        match admitted {
            Admitted::Showplan(prepared) => {
                let run_id = s.next_run_id();
                let entered = inner.txn;
                let launch = showplan::launch(
                    &console,
                    &mut inner,
                    run_id,
                    prepared,
                    config.schema.clone(),
                    current.clone(),
                    config.database.clone(),
                    entered,
                )?;
                console.start_run(&mut inner, s, run_id, &ranges);
                drop(inner);
                s.spawn_holding(console.clone(), run_id, showplan::run(console.clone(), s.clone(), launch));
                Ok(RunAccepted { run_id, statements: ranges, sources, used_params })
            }
            Admitted::Explain(prepared) => {
                let run_id = s.next_run_id();
                let entered = inner.txn;
                let launch = explain::launch(
                    &console,
                    &mut inner,
                    run_id,
                    prepared,
                    config.schema.clone(),
                    current.clone(),
                    config.database.clone(),
                    entered,
                )?;
                console.start_run(&mut inner, s, run_id, &ranges);
                drop(inner);
                s.spawn_holding(console.clone(), run_id, explain::run(console.clone(), s.clone(), launch));
                Ok(RunAccepted { run_id, statements: ranges, sources, used_params })
            }
            Admitted::Run { checked, read_only } => {
                let writes_stay_unasked = checked.writes_stay_unasked();
                let run_id = s.next_run_id();
                let Some((session, stop)) = console.take_session(&mut inner, run_id, Work::Run(checked)) else {
                    return Err(RunError::Busy);
                };
                let txn = inner.txn;
                console.start_run(&mut inner, s, run_id, &ranges);
                drop(inner);

                let plan = RunPlan {
                    run_id,
                    text,
                    statements,
                    txn,
                    schema: config.schema.clone(),
                    database: config.database.clone(),
                    connection,
                    page,
                    writes_stay_unasked,
                    read_only,
                };
                s.spawn_holding(
                    console.clone(),
                    run_id,
                    console::run_task(console.clone(), s.clone(), session, plan, stop),
                );
                Ok(RunAccepted { run_id, statements: ranges, sources, used_params })
            }
        }
    }

    /// What `console_run(tab, request, None)` would answer, without opening a session, sending anything, or changing
    /// the console. `Ok(None)`: it would start. `Ok(Some(c))`: it would ask with `c.digest`. A tab with no session is
    /// judged as the session `console_run` would open, whose `opened` is the saved connection.
    pub async fn console_check_run(
        &self,
        tab: TabId,
        request: RunRequest,
    ) -> Result<Option<WriteConfirmation>, RunError> {
        let planned = self.plan_run(tab, request).await?;
        let inner = planned.console.inner.lock().await;
        let current = planned.current(&self.shared, &inner)?;
        let opened = match &inner.session {
            SessionSlot::Idle(idle) => idle.opened(),
            SessionSlot::Empty | SessionSlot::Lost { .. } => &current,
            SessionSlot::Busy { .. } => return Err(RunError::Busy),
        };
        match admit(&planned, &inner, &current, opened, None) {
            Ok(_) => Ok(None),
            Err(RunError::ConfirmWrites { confirmation }) => Ok(Some(confirmation)),
            Err(error) => Err(error),
        }
    }

    pub async fn console_cancel(&self, tab: TabId) {
        let Some(console) = self.shared.console(tab) else { return };
        let cancel = {
            let inner = console.inner.lock().await;
            match &inner.session {
                SessionSlot::Busy { cancel, stop, .. } => {
                    stop.store(true, Ordering::Relaxed);
                    cancel.clone()
                }
                _ => None,
            }
        };
        if let Some(cancel) = cancel {
            cancel.cancel().await;
        }
    }
}
