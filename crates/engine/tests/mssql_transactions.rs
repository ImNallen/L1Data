#![cfg(feature = "mssql-tests")]

use engine::model::*;
use engine::{AgentPath, Engine, EngineConfig, MemoryKeyStore};
use futures_util::{FutureExt, future::BoxFuture};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::TryRecvError;

fn draft(environment: Option<Environment>) -> ConnectionDraft {
    ConnectionDraft {
        database_kind: DatabaseKind::SqlServer,
        id: None,
        name: "Native transaction regression".into(),
        host: std::env::var("L1_DATA_TEST_MSSQL_HOST").unwrap_or_else(|_| "localhost".into()),
        port: std::env::var("L1_DATA_TEST_MSSQL_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(1434),
        database: "shop".into(),
        user: "sa".into(),
        password: PasswordInput::Set(
            std::env::var("L1_DATA_TEST_MSSQL_PASSWORD").unwrap_or_else(|_| "L1Data_dev_Str0ng".into()),
        ),
        ssl_mode: SslMode::Require,
        ca_cert_path: None,
        color: None,
        ssh: None,
        environment,
        sql_server_auth: None,
        assistant_read_only: false,
    }
}

struct Harness {
    engine: Arc<Engine>,
    connection: ConnectionId,
    tab: TabId,
    observer: TabId,
    table: String,
    objects: Vec<(&'static str, String)>,
    _dir: tempfile::TempDir,
}

impl Harness {
    async fn open() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open(EngineConfig {
            data_dir: dir.path().into(),
            keys: Arc::new(MemoryKeyStore::default()),
            agent_path: AgentPath::Fixed("".into()),
            az_binary: None,
            user_known_hosts: None,
            updates: Arc::new(engine::ScriptedTransport::named("off").unwrap()),
        })
        .await
        .unwrap();
        let connection = engine.save_connection(draft(None)).await.unwrap().id;
        engine.connect(connection).await.unwrap();
        let tab = TabId(uuid::Uuid::new_v4());
        let observer = TabId(uuid::Uuid::new_v4());
        let h = Self {
            engine,
            connection,
            tab,
            observer,
            table: format!("l1_native_{}", uuid::Uuid::new_v4().simple()),
            objects: Vec::new(),
            _dir: dir,
        };
        h.configure(tab, TxnMode::AutoCommit).await;
        h.configure(observer, TxnMode::AutoCommit).await;
        h.ok(
            observer,
            &format!("CREATE TABLE [{}] (id int PRIMARY KEY, n int); INSERT INTO [{}] VALUES(1,1)", h.table, h.table),
        )
        .await;
        h
    }

    async fn configure(&self, tab: TabId, mode: TxnMode) {
        self.configure_on(self.connection, tab, mode).await;
    }

    async fn configure_on(&self, connection: ConnectionId, tab: TabId, mode: TxnMode) {
        self.engine
            .console_configure(
                tab,
                ConsoleConfig { connection_id: connection, database: "shop".into(), schema: None, mode },
            )
            .await
            .unwrap();
    }

    fn state(&self, tab: TabId) -> ConsoleState {
        self.engine.boot().consoles.into_iter().find(|s| s.tab_id == tab).unwrap()
    }

    async fn run(&self, tab: TabId, sql: &str) -> ConsoleState {
        let accepted = self.engine.console_run(tab, script(sql, RunMode::Run), None).await.unwrap();
        self.finish(tab, accepted.run_id).await
    }

    /// A run that Production or Explain Analyze asks about, run with the digest it asked with.
    async fn confirmed(&self, tab: TabId, sql: &str, mode: RunMode) -> ConsoleState {
        let Err(RunError::ConfirmWrites { confirmation }) = self.engine.console_run(tab, script(sql, mode), None).await
        else {
            panic!("{sql}: expected a question")
        };
        let accepted = self.engine.console_run(tab, script(sql, mode), Some(confirmation.digest)).await.unwrap();
        self.finish(tab, accepted.run_id).await
    }

    async fn finish(&self, tab: TabId, run: RunId) -> ConsoleState {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let state = self.state(tab);
                if matches!(state.run, RunState::Finished { run_id, .. } if run_id == run) {
                    return state;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Native transaction regression did not finish")
    }

    async fn ok(&self, tab: TabId, sql: &str) -> ConsoleState {
        let state = self.run(tab, sql).await;
        assert!(matches!(state.run, RunState::Finished { outcome: RunOutcome::Ok, .. }), "{sql}: {:?}", state.run);
        state
    }

    async fn notices(&self, tab: TabId, sql: &str) -> (ConsoleState, Vec<String>) {
        let (state, output) = self.output(tab, sql).await;
        let notices = output
            .into_iter()
            .filter_map(|body| match body {
                OutputBody::Notice { severity, message, .. } => Some(format!("{severity}: {message}")),
                _ => None,
            })
            .collect();
        (state, notices)
    }

    /// The run's notices, and an `Info:` line for each line the app logged itself, such as its own `BEGIN`.
    async fn log(&self, tab: TabId, sql: &str) -> (ConsoleState, Vec<String>) {
        let (state, output) = self.output(tab, sql).await;
        let log = output
            .into_iter()
            .filter_map(|body| match body {
                OutputBody::Notice { severity, message, .. } => Some(format!("{severity}: {message}")),
                OutputBody::Info { message } => Some(format!("Info: {message}")),
                _ => None,
            })
            .collect();
        (state, log)
    }

    async fn output(&self, tab: TabId, sql: &str) -> (ConsoleState, Vec<OutputBody>) {
        let mut events = self.engine.subscribe();
        let state = self.run(tab, sql).await;
        let RunState::Finished { run_id, .. } = state.run else { unreachable!() };
        let mut output = Vec::new();
        loop {
            match events.try_recv() {
                Ok(AppEvent::ConsoleOutput { tab_id, entries }) if tab_id == tab => {
                    output.extend(entries.into_iter().filter(|e| e.run_id == run_id).map(|e| e.body))
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) => return (state, output),
                Err(e) => panic!("{e}"),
            }
        }
    }

    async fn scalar(&self, tab: TabId, sql: &str) -> String {
        let state = self.ok(tab, sql).await;
        let RunState::Finished { statements, .. } = state.run else { unreachable!() };
        let result = statements
            .iter()
            .flat_map(|s| &s.outputs)
            .find_map(|o| match o {
                RunOutput::Rows { result, .. } => Some(result.r#ref),
                _ => None,
            })
            .unwrap();
        self.engine.result_page(result, 0, 1).unwrap().rows[0][0].clone().unwrap()
    }

    fn procedure(&mut self) -> String {
        self.object("PROCEDURE")
    }

    fn object(&mut self, kind: &'static str) -> String {
        let name = format!("l1_tab_{}", uuid::Uuid::new_v4().simple());
        self.objects.push((kind, name.clone()));
        name
    }

    async fn cleanup(self) {
        for tab in [self.tab, self.observer] {
            let _ = self.engine.console_rollback(tab).await;
            self.engine.console_close(tab, true).await.unwrap();
        }
        self.configure(self.observer, TxnMode::AutoCommit).await;
        for (kind, name) in self.objects.iter().rev() {
            self.ok(self.observer, &format!("DROP {kind} IF EXISTS dbo.[{name}]")).await;
            assert_eq!(
                self.scalar(self.observer, &format!("SELECT COUNT_BIG(*) FROM sys.objects WHERE name=N'{name}'")).await,
                "0"
            );
        }
        self.ok(self.observer, &format!("DROP TABLE IF EXISTS [{}]", self.table)).await;
        assert_eq!(
            self.scalar(self.observer, &format!("SELECT COUNT_BIG(*) FROM sys.tables WHERE name=N'{}'", self.table))
                .await,
            "0"
        );
        self.engine.shutdown().await;
    }
}

async fn check(test: impl for<'a> FnOnce(&'a mut Harness) -> BoxFuture<'a, ()>) {
    let mut h = Harness::open().await;
    let result = AssertUnwindSafe(test(&mut h)).catch_unwind().await;
    h.cleanup().await;
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

fn script(sql: &str, mode: RunMode) -> RunRequest {
    RunRequest::Script { text: sql.into(), target: RunTarget::All, mode, params: Vec::new(), cells: Vec::new() }
}

fn transaction(state: &ConsoleState, depth: u32) {
    assert_eq!(
        (state.txn, state.txn_depth),
        if depth == 0 { (TxnState::Idle, Some(0)) } else { (TxnState::Open, None) }
    );
}

fn changes(table: &str) -> TableChanges {
    TableChanges { schema: "dbo".into(), table: table.into(), inserts: vec![], updates: vec![], deletes: vec![] }
}

fn cell(column: &str, value: &str) -> CellWrite {
    CellWrite { column: column.into(), value: Some(value.into()) }
}

#[tokio::test]
async fn staged_edits_refuse_a_trigger_table_before_the_trigger_runs() {
    check(|h| async move {
        let sequence = h.object("SEQUENCE");
        let audit = h.object("TABLE");
        let trigger = h.object("TRIGGER");
        h.ok(h.observer, &format!("CREATE SEQUENCE dbo.[{sequence}] AS bigint START WITH 1; CREATE TABLE dbo.[{audit}](n int); INSERT INTO dbo.[{audit}] VALUES(1)")).await;
        h.ok(h.observer, &format!("CREATE TRIGGER dbo.[{trigger}] ON dbo.[{}] AFTER UPDATE AS BEGIN SET NOCOUNT ON; DECLARE @attempt bigint = NEXT VALUE FOR dbo.[{sequence}]; WHILE @@TRANCOUNT > 0 COMMIT TRANSACTION; BEGIN TRANSACTION; UPDATE dbo.[{audit}] SET n=99; END", h.table)).await;
        assert_eq!(h.scalar(h.observer, &format!("SELECT NEXT VALUE FOR dbo.[{sequence}]")).await, "1");
        h.ok(h.tab, "SELECT @@TRANCOUNT").await;
        let before = serde_json::to_value(h.state(h.tab)).unwrap();
        let mut edit = changes(&h.table);
        edit.updates.push(RowUpdate { key: vec![cell("id", "1")], set: vec![cell("n", "2")], expect: vec![] });
        edit.inserts.push(vec![cell("id", "1"), cell("n", "3")]);
        let mut delete = changes(&h.table);
        delete.deletes.push(RowDelete { key: vec![cell("id", "1")], expect: vec![] });
        h.engine.refresh_catalog(DatabaseRef { connection_id: h.connection, database: "shop".into() }).await.unwrap();
        for edit in [changes(&h.table), changes("not_a_table"), edit, delete] {
            let refused = h.engine.table_apply(h.tab, edit, None).await;
            assert!(
                matches!(&refused, Err(ApplyError::Refused { reason: EditRefusal::Trigger { trigger: name, .. } }) if name.ends_with(&trigger))
                    || matches!(refused, Err(ApplyError::NotConfigured)),
                "{refused:?}"
            );
            assert_eq!(serde_json::to_value(h.state(h.tab)).unwrap(), before);
        }
        assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{}]", h.table)).await, "1");
        assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{audit}]")).await, "1");
        assert_eq!(h.scalar(h.observer, &format!("SELECT NEXT VALUE FOR dbo.[{sequence}]")).await, "2", "A refused call reached the trigger");
    }.boxed()).await;
}

#[tokio::test]
async fn staged_refusal_preserves_xact_abort_and_prior_native_transaction_work() {
    check(|h| {
        async move {
            h.ok(h.tab, "SET XACT_ABORT ON").await;
            transaction(
                &h.ok(
                    h.tab,
                    &format!("BEGIN TRANSACTION; BEGIN TRANSACTION; UPDATE dbo.[{}] SET n=3 WHERE id=1", h.table),
                )
                .await,
                2,
            );
            assert_eq!(h.scalar(h.tab, "SELECT XACT_STATE()").await, "1");
            let before = serde_json::to_value(h.state(h.tab)).unwrap();
            let mut edit = changes(&h.table);
            edit.inserts.push(vec![cell("id", "1"), cell("n", "99")]);
            h.engine
                .refresh_catalog(DatabaseRef { connection_id: h.connection, database: "shop".into() })
                .await
                .unwrap();
            for edit in [edit, changes(&h.table)] {
                let refused = h.engine.table_apply(h.tab, edit, None).await;
                assert!(
                    matches!(refused, Err(ApplyError::Session { reason: SessionRefusal::OpenTransaction })),
                    "{refused:?}"
                );
                assert_eq!(serde_json::to_value(h.state(h.tab)).unwrap(), before);
            }
            let refused = h
                .engine
                .console_configure(
                    h.tab,
                    ConsoleConfig {
                        connection_id: h.connection,
                        database: "shop".into(),
                        schema: None,
                        mode: TxnMode::Manual,
                    },
                )
                .await;
            assert!(matches!(refused, Err(ConfigureError::TransactionOpen)), "{refused:?}");
            assert_eq!(serde_json::to_value(h.state(h.tab)).unwrap(), before);
            assert_eq!(h.scalar(h.tab, &format!("SELECT n FROM dbo.[{}] WHERE id=1", h.table)).await, "3");
            assert_eq!(h.scalar(h.tab, "SELECT @@TRANCOUNT").await, "2");
            assert_eq!(h.scalar(h.tab, "SELECT XACT_STATE()").await, "1");
            assert_eq!(h.scalar(h.tab, "SELECT CASE WHEN (@@OPTIONS & 16384)=16384 THEN 1 ELSE 0 END").await, "1");
            assert_eq!(
                h.scalar(h.observer, &format!("SELECT n FROM dbo.[{}] WITH (READUNCOMMITTED) WHERE id=1", h.table))
                    .await,
                "3"
            );
            h.engine.console_commit(h.tab, None).await.unwrap();
            transaction(&h.state(h.tab), 0);
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{}] WHERE id=1", h.table)).await, "3");
            h.ok(h.tab, &format!("BEGIN TRANSACTION; UPDATE dbo.[{}] SET n=4 WHERE id=1", h.table)).await;
            h.engine.console_rollback(h.tab).await.unwrap();
            transaction(&h.state(h.tab), 0);
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{}] WHERE id=1", h.table)).await, "3");
        }
        .boxed()
    })
    .await;
}

#[tokio::test]
async fn native_explicit_transactions_keep_module_definitions_rollbackable() {
    check(|h| {
        async move {
            for finish in [false, true] {
                let name = h.procedure();
                transaction(&h.ok(h.tab, "BEGIN TRANSACTION").await, 1);
                transaction(
                    &h.ok(h.tab, &format!("CREATE PROCEDURE dbo.[{name}] AS BEGIN SELECT 1 AS n END")).await,
                    1,
                );
                if finish {
                    h.engine.console_commit(h.tab, None).await.unwrap();
                } else {
                    h.engine.console_rollback(h.tab).await.unwrap();
                }
                transaction(&h.state(h.tab), 0);
                assert_eq!(
                    h.scalar(h.observer, &format!("SELECT COUNT_BIG(*) FROM sys.procedures WHERE name=N'{name}'"))
                        .await,
                    if finish { "1" } else { "0" }
                );
            }
        }
        .boxed()
    })
    .await;
}

#[tokio::test]
async fn native_errors_and_cancellation_preserve_observable_transaction_state() {
    check(|h| async move {
        let failed = h.run(h.tab, &format!("BEGIN TRANSACTION; UPDATE dbo.[{}] SET n=2; RAISERROR('expected failure',16,1)", h.table)).await;
        assert!(matches!(failed.run, RunState::Finished { outcome: RunOutcome::Failed, .. }));
        transaction(&failed, 1);
        h.engine.console_rollback(h.tab).await.unwrap();
        assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{}]", h.table)).await, "1");
        h.ok(h.tab, &format!("BEGIN TRANSACTION; UPDATE dbo.[{}] SET n=3", h.table)).await;
        let SessionState::Open { backend_pid } = h.state(h.tab).session else { panic!("Expected native session") };
        let accepted = h.engine.console_run(h.tab, RunRequest::Script { text: "WAITFOR DELAY '00:00:30'".into(), target: RunTarget::All, mode: RunMode::Run, params: Vec::new(), cells: Vec::new() }, None).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if h.scalar(h.observer, &format!("SELECT COUNT_BIG(*) FROM sys.dm_exec_requests WHERE session_id={backend_pid} AND command='WAITFOR'")).await == "1" { break; }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.unwrap();
        h.engine.console_cancel(h.tab).await;
        let state = h.finish(h.tab, accepted.run_id).await;
        assert!(matches!(state.run, RunState::Finished { outcome: RunOutcome::Cancelled, .. }));
        assert!(matches!(state.session, SessionState::Lost { transaction: TransactionLoss::Unknown, .. }));
        assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{}]", h.table)).await, "1");
        transaction(&h.ok(h.tab, "SELECT @@TRANCOUNT").await, 0);
    }.boxed()).await;
}

#[tokio::test]
async fn autocommit_retains_native_conditionals_options_and_procedure_calls() {
    check(|h| {
        async move {
            h.configure(h.tab, TxnMode::AutoCommit).await;
            transaction(&h.ok(h.tab, &format!("IF 1=0 ROLLBACK TRANSACTION; UPDATE [{}] SET n=2", h.table)).await, 0);
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM [{}]", h.table)).await, "2");
            transaction(
                &h.ok(
                    h.tab,
                    &format!("BEGIN TRANSACTION; BEGIN TRANSACTION; UPDATE [{}] SET n=3; COMMIT TRANSACTION", h.table),
                )
                .await,
                1,
            );
            h.engine.console_rollback(h.tab).await.unwrap();
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM [{}]", h.table)).await, "2");
            transaction(
                &h.ok(
                    h.tab,
                    &format!("IF 1=1 BEGIN TRANSACTION; UPDATE [{}] SET n=4; IF 1=1 COMMIT TRANSACTION", h.table),
                )
                .await,
                0,
            );
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM [{}]", h.table)).await, "4");
            transaction(&h.ok(h.tab, &format!("SET IMPLICIT_TRANSACTIONS ON; UPDATE [{}] SET n=5", h.table)).await, 1);
            h.engine.console_rollback(h.tab).await.unwrap();
            transaction(&h.state(h.tab), 0);
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM [{}]", h.table)).await, "4");
            transaction(&h.ok(h.tab, "SELECT @@TRANCOUNT, XACT_STATE(), DB_NAME()").await, 0);
            transaction(&h.ok(h.tab, "SET IMPLICIT_TRANSACTIONS OFF").await, 0);

            let name = h.procedure();
            h.ok(h.observer, &format!("CREATE PROCEDURE dbo.[{name}] @n int AS UPDATE [{}] SET n=@n", h.table)).await;
            for call in [format!("EXEC dbo.[{name}] @n=6"), format!("dbo.[{name}] @n=6"), format!("{name} @n=6")] {
                transaction(&h.ok(h.tab, &call).await, 0);
                assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM [{}]", h.table)).await, "6");
            }
        }
        .boxed()
    })
    .await;
}

#[tokio::test]
async fn cancellation_does_not_claim_committed_work_was_rolled_back() {
    check(|h| async move {
        h.configure(h.tab, TxnMode::AutoCommit).await;
        for (sql, expected) in [
            (format!("UPDATE [{}] SET n=2\nGO\nWAITFOR DELAY '00:00:30'", h.table), "2"),
            (format!("BEGIN TRANSACTION; UPDATE [{}] SET n=3; COMMIT TRANSACTION; WAITFOR DELAY '00:00:30'", h.table), "3"),
        ] {
            let accepted = h.engine.console_run(h.tab, RunRequest::Script { text: sql, target: RunTarget::All, mode: RunMode::Run, params: Vec::new(), cells: Vec::new() }, None).await.unwrap();
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    let SessionState::Open { backend_pid } = h.state(h.tab).session else { continue };
                    if h.scalar(h.observer, &format!("SELECT COUNT_BIG(*) FROM sys.dm_exec_requests WHERE session_id={backend_pid} AND command='WAITFOR'")).await == "1" { break; }
                }
            }).await.unwrap();
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM [{}]", h.table)).await, expected);
            h.engine.console_cancel(h.tab).await;
            let state = h.finish(h.tab, accepted.run_id).await;
            assert!(matches!(state.run, RunState::Finished { outcome: RunOutcome::Cancelled, .. }));
            assert!(matches!(state.session, SessionState::Lost { transaction: TransactionLoss::Unknown, .. }), "Cancellation must not claim a confirmed rollback: {:?}", state.session);
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM [{}]", h.table)).await, expected);
        }
    }.boxed()).await;
}

const TRIGGER_COMMIT: &str = "WARNING: Server code such as a trigger committed the transaction during this batch, so Rollback cannot undo the writes made before that commit. A new transaction is open.";

#[tokio::test]
async fn a_trigger_that_commits_inside_a_held_transaction_warns_and_the_tab_stays_open() {
    check(|h| {
        async move {
            let trigger = h.object("TRIGGER");
            h.ok(h.observer, &format!("CREATE TRIGGER dbo.[{trigger}] ON dbo.[{}] AFTER UPDATE AS BEGIN SET NOCOUNT ON; COMMIT TRANSACTION; BEGIN TRANSACTION; END", h.table)).await;
            let (state, notices) = h.notices(h.tab, "BEGIN TRANSACTION").await;
            transaction(&state, 1);
            assert!(notices.is_empty(), "{notices:?}");
            let (state, notices) = h.notices(h.tab, &format!("UPDATE dbo.[{}] SET n=2 WHERE id=1", h.table)).await;
            assert!(matches!(state.run, RunState::Finished { outcome: RunOutcome::Ok, .. }), "{:?}", state.run);
            transaction(&state, 1);
            assert_eq!(notices, [TRIGGER_COMMIT]);
            h.engine.console_rollback(h.tab).await.unwrap();
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{}]", h.table)).await, "2", "Rollback undid a trigger-committed write");
            let (state, notices) = h.notices(h.tab, &format!("BEGIN TRANSACTION; UPDATE dbo.[{}] SET n=3 WHERE 1=0", h.table)).await;
            transaction(&state, 1);
            assert_eq!(notices, [TRIGGER_COMMIT], "A statement trigger fires for no rows");
            h.engine.console_rollback(h.tab).await.unwrap();
            let (state, notices) = h.notices(h.tab, &format!("UPDATE dbo.[{}] SET n=4 WHERE id=1", h.table)).await;
            transaction(&state, 0);
            assert!(notices.is_empty(), "Auto-commit held no transaction for the trigger to take: {notices:?}");
        }
        .boxed()
    })
    .await;
}

#[tokio::test]
async fn a_commit_the_batch_may_skip_warns_when_a_trigger_commits() {
    check(|h| {
        async move {
            let trigger = h.object("TRIGGER");
            h.ok(h.observer, &format!("CREATE TRIGGER dbo.[{trigger}] ON dbo.[{}] AFTER UPDATE AS BEGIN SET NOCOUNT ON; COMMIT TRANSACTION; BEGIN TRANSACTION; END", h.table)).await;
            let (state, notices) =
                h.notices(h.tab, &format!("BEGIN TRANSACTION; UPDATE dbo.[{}] SET n=2 WHERE id=1; IF 1=0 COMMIT", h.table)).await;
            assert!(matches!(state.run, RunState::Finished { outcome: RunOutcome::Ok, .. }), "{:?}", state.run);
            transaction(&state, 1);
            assert_eq!(
                notices,
                ["WARNING: The transaction was committed during this batch. If a trigger or procedure committed it, Rollback cannot undo the writes made before that commit. A new transaction is open."]
            );
            h.engine.console_rollback(h.tab).await.unwrap();
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{}]", h.table)).await, "2", "Rollback undid a trigger-committed write");
        }
        .boxed()
    })
    .await;
}

#[tokio::test]
async fn the_batch_own_commit_and_rollback_are_notices_and_a_batch_without_a_transaction_logs_none() {
    check(|h| {
        async move {
            let name = h.procedure();
            h.ok(h.observer, &format!("CREATE PROCEDURE dbo.[{name}] AS BEGIN BEGIN TRANSACTION; UPDATE dbo.[{}] SET n=n+1; COMMIT TRANSACTION END", h.table)).await;
            for (sql, depth, expected) in [
                (format!("UPDATE dbo.[{}] SET n=2; SELECT n FROM dbo.[{}]", h.table, h.table), 0, vec![]),
                (format!("EXEC dbo.[{name}]"), 0, vec![]),
                (format!("BEGIN TRANSACTION; UPDATE dbo.[{}] SET n=5", h.table), 1, vec![]),
                ("COMMIT TRANSACTION; BEGIN TRANSACTION".into(), 1, vec!["NOTICE: Transaction committed. A new transaction is open."]),
                ("IF @@TRANCOUNT > 0 ROLLBACK".into(), 0, vec!["WARNING: The transaction was rolled back during this batch, so its writes were undone."]),
                (format!("BEGIN TRANSACTION; UPDATE dbo.[{}] SET n=6; COMMIT", h.table), 0, vec!["NOTICE: Transaction committed."]),
            ] {
                let (state, notices) = h.notices(h.tab, &sql).await;
                assert!(matches!(state.run, RunState::Finished { outcome: RunOutcome::Ok, .. }), "{sql}: {:?}", state.run);
                transaction(&state, depth);
                assert_eq!(notices, expected, "{sql}");
            }
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{}]", h.table)).await, "6");
        }
        .boxed()
    })
    .await;
}

#[tokio::test]
async fn an_xact_abort_error_inside_a_transaction_warns_that_it_rolled_back_and_the_tab_goes_idle() {
    check(|h| {
        async move {
            let (state, notices) = h
                .notices(h.tab, &format!("SET XACT_ABORT ON; BEGIN TRANSACTION; UPDATE dbo.[{}] SET n=2", h.table))
                .await;
            transaction(&state, 1);
            assert!(notices.is_empty(), "{notices:?}");
            let (state, notices) = h.notices(h.tab, "SELECT 1/0").await;
            assert!(matches!(state.run, RunState::Finished { outcome: RunOutcome::Failed, .. }), "{:?}", state.run);
            transaction(&state, 0);
            assert_eq!(
                notices,
                ["WARNING: SQL Server rolled back the transaction during this batch, so its writes were undone."]
            );
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{}]", h.table)).await, "1");
            h.ok(h.tab, "SET XACT_ABORT OFF").await;
        }
        .boxed()
    })
    .await;
}

const BEGIN: &str = "Info: BEGIN TRANSACTION (implicit)";

fn update(table: &str, n: u32) -> String {
    format!("UPDATE dbo.[{table}] SET n={n} WHERE id=1")
}

/// The committed rows another session can read without waiting: a row the tab's open transaction holds is skipped.
fn committed(table: &str) -> String {
    format!("SELECT COUNT_BIG(*) FROM dbo.[{table}] WITH (READPAST)")
}

#[tokio::test]
async fn a_manual_update_stays_invisible_to_other_sessions_until_commit_and_rollback_undoes_it() {
    check(|h| {
        async move {
            let table = h.table.clone();
            h.configure(h.tab, TxnMode::Manual).await;
            let (state, log) = h.log(h.tab, &update(&table, 2)).await;
            assert!(matches!(state.run, RunState::Finished { outcome: RunOutcome::Ok, .. }), "{:?}", state.run);
            transaction(&state, 1);
            assert_eq!(log, [BEGIN]);
            assert_eq!(h.scalar(h.tab, "SELECT @@TRANCOUNT").await, "1", "the app began one transaction");
            assert_eq!(h.scalar(h.observer, &committed(&table)).await, "0", "another session reads no committed row");
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}] WITH (READUNCOMMITTED)")).await, "2");
            let open = [OpenTxn { tab_id: h.tab, has_writes: true }];
            let refused = h.engine.console_close(h.tab, false).await;
            assert!(matches!(&refused, Err(DisconnectError::OpenTransactions { tabs }) if tabs[..] == open), "{refused:?}");
            let refused = h.engine.disconnect(h.connection, false).await;
            assert!(matches!(&refused, Err(DisconnectError::OpenTransactions { tabs }) if tabs[..] == open), "{refused:?}");
            transaction(&h.state(h.tab), 1);
            h.engine.console_commit(h.tab, None).await.unwrap();
            transaction(&h.state(h.tab), 0);
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}]")).await, "2");

            transaction(&h.ok(h.tab, &update(&table, 3)).await, 1);
            h.engine.console_rollback(h.tab).await.unwrap();
            transaction(&h.state(h.tab), 0);
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}]")).await, "2");

            let (state, log) = h.log(h.tab, "SELECT 1").await;
            transaction(&state, 1);
            assert_eq!(log, [BEGIN], "a query opens the transaction too, as on PostgreSQL");
            h.engine.console_rollback(h.tab).await.unwrap();

            let mut edit = changes(&table);
            edit.updates.push(RowUpdate { key: vec![cell("id", "1")], set: vec![cell("n", "9")], expect: vec![] });
            let refused = h.engine.table_apply(h.tab, edit, None).await;
            assert!(
                matches!(&refused, Err(ApplyError::Unsupported { what }) if what.contains("Switch this tab to Auto-commit")),
                "{refused:?}"
            );
            transaction(&h.state(h.tab), 0);
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}]")).await, "2");
        }
        .boxed()
    })
    .await;
}

#[tokio::test]
async fn a_manual_batch_with_its_own_transaction_control_runs_natively() {
    check(|h| {
        async move {
            let table = h.table.clone();
            h.configure(h.tab, TxnMode::Manual).await;
            let (state, log) = h.log(h.tab, &format!("BEGIN TRANSACTION; {}; COMMIT", update(&table, 2))).await;
            transaction(&state, 0);
            assert_eq!(log, ["NOTICE: Transaction committed."], "no app BEGIN, so the batch's COMMIT ends it");
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}]")).await, "2");

            let (state, log) = h.log(h.tab, "BEGIN TRANSACTION").await;
            transaction(&state, 1);
            assert!(log.is_empty(), "{log:?}");
            assert_eq!(h.scalar(h.tab, "SELECT @@TRANCOUNT").await, "1", "a typed BEGIN does not nest in the app's");
            h.ok(h.tab, &update(&table, 3)).await;
            let (state, log) = h.log(h.tab, "COMMIT").await;
            transaction(&state, 0);
            assert_eq!(log, ["NOTICE: Transaction committed."]);
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}]")).await, "3");

            let (state, log) = h.log(h.tab, &update(&table, 4)).await;
            transaction(&state, 1);
            assert_eq!(log, [BEGIN]);
            let (state, log) = h.log(h.tab, "COMMIT TRANSACTION").await;
            transaction(&state, 0);
            assert_eq!(log, ["NOTICE: Transaction committed."], "a typed COMMIT ends the app's transaction");
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}]")).await, "4");

            let (state, log) =
                h.log(h.tab, &format!("SET NOCOUNT ON; BEGIN TRANSACTION; {}; COMMIT", update(&table, 5))).await;
            transaction(&state, 0);
            assert_eq!(
                log,
                ["NOTICE: Transaction committed."],
                "transaction control after the first statement counts too"
            );
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}]")).await, "5");

            let name = h.procedure();
            let (state, log) =
                h.log(h.tab, &format!("CREATE PROCEDURE dbo.[{name}] AS BEGIN TRANSACTION; SELECT 1; COMMIT")).await;
            transaction(&state, 1);
            assert_eq!(
                log,
                [BEGIN],
                "a stored body's COMMIT does not run, so the definition stays in the app's transaction"
            );
            h.engine.console_rollback(h.tab).await.unwrap();
            let defined = format!("SELECT COUNT_BIG(*) FROM sys.procedures WHERE name=N'{name}'");
            assert_eq!(h.scalar(h.observer, &defined).await, "0");
        }
        .boxed()
    })
    .await;
}

#[tokio::test]
async fn a_committing_trigger_in_manual_mode_warns_and_the_tab_stays_open() {
    check(|h| {
        async move {
            let table = h.table.clone();
            let trigger = h.object("TRIGGER");
            h.ok(h.observer, &format!("CREATE TRIGGER dbo.[{trigger}] ON dbo.[{table}] AFTER UPDATE AS BEGIN SET NOCOUNT ON; COMMIT TRANSACTION; BEGIN TRANSACTION; END")).await;
            h.configure(h.tab, TxnMode::Manual).await;
            let (state, log) = h.log(h.tab, &update(&table, 2)).await;
            assert!(matches!(state.run, RunState::Finished { outcome: RunOutcome::Ok, .. }), "{:?}", state.run);
            transaction(&state, 1);
            assert_eq!(log, [BEGIN, TRIGGER_COMMIT]);
            h.engine.console_rollback(h.tab).await.unwrap();
            transaction(&h.state(h.tab), 0);
            assert_eq!(
                h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}]")).await,
                "2",
                "the trigger committed the app's transaction, as the warning said"
            );
        }
        .boxed()
    })
    .await;
}

#[tokio::test]
async fn an_xact_abort_error_in_manual_mode_rolls_back_warns_and_ends_idle() {
    check(|h| {
        async move {
            let table = h.table.clone();
            h.configure(h.tab, TxnMode::Manual).await;
            let (state, log) = h.log(h.tab, &format!("SET XACT_ABORT ON; {}", update(&table, 2))).await;
            transaction(&state, 1);
            assert_eq!(log, [BEGIN]);
            let (state, log) = h.log(h.tab, "SELECT 1/0").await;
            assert!(matches!(state.run, RunState::Finished { outcome: RunOutcome::Failed, .. }), "{:?}", state.run);
            transaction(&state, 0);
            assert_eq!(
                log,
                ["WARNING: SQL Server rolled back the transaction during this batch, so its writes were undone."]
            );
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}]")).await, "1");
            h.ok(h.tab, "SET XACT_ABORT OFF").await;
        }
        .boxed()
    })
    .await;
}

#[tokio::test]
async fn manual_explain_analyze_runs_inside_the_app_transaction() {
    check(|h| {
        async move {
            let table = h.table.clone();
            h.configure(h.tab, TxnMode::Manual).await;
            let state = h.confirmed(h.tab, &update(&table, 2), RunMode::ExplainAnalyze).await;
            assert!(matches!(state.run, RunState::Finished { outcome: RunOutcome::Ok, .. }), "{:?}", state.run);
            transaction(&state, 1);
            assert_eq!(h.scalar(h.observer, &committed(&table)).await, "0");
            h.engine.console_rollback(h.tab).await.unwrap();
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}]")).await, "1");
        }
        .boxed()
    })
    .await;
}

#[tokio::test]
async fn a_manual_write_on_production_asks_before_the_app_begins() {
    check(|h| {
        async move {
            let table = h.table.clone();
            let production = h.engine.save_connection(draft(Some(Environment::Production))).await.unwrap().id;
            h.engine.connect(production).await.unwrap();
            let tab = TabId(uuid::Uuid::new_v4());
            h.configure_on(production, tab, TxnMode::Manual).await;
            let asked = h.engine.console_run(tab, script(&update(&table, 2), RunMode::Run), None).await;
            assert!(
                matches!(&asked, Err(RunError::ConfirmWrites { confirmation }) if confirmation.on_production),
                "{asked:?}"
            );
            assert_eq!(h.state(tab).txn, TxnState::Idle, "a refused write sends no BEGIN");
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}]")).await, "1");
            transaction(&h.confirmed(tab, &update(&table, 2), RunMode::Run).await, 1);
            assert_eq!(h.scalar(h.observer, &committed(&table)).await, "0");
            h.engine.console_commit(tab, None).await.unwrap();
            assert_eq!(h.scalar(h.observer, &format!("SELECT n FROM dbo.[{table}]")).await, "2");
            h.engine.console_close(tab, true).await.unwrap();
        }
        .boxed()
    })
    .await;
}
