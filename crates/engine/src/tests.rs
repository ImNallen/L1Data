use super::*;
use crate::connection::{CatalogSlot, ConnSlot, DbSlot, Instance};
use crate::secrets::SecretSlot;
use crate::view::{ConnectionView, Known};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

async fn engine() -> (Arc<Engine>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open(EngineConfig {
        data_dir: dir.path().join("nested"),
        keys: Arc::new(MemoryKeyStore::default()),
        agent_path: AgentPath::Fixed("".into()),
        az_binary: None,
        user_known_hosts: None,
        updates: Arc::new(crate::ScriptedTransport::named("off").unwrap()),
    })
    .await
    .unwrap();
    (engine, dir)
}

fn draft(name: &str) -> ConnectionDraft {
    ConnectionDraft {
        database_kind: crate::model::DatabaseKind::Postgres,
        id: None,
        name: name.into(),
        host: "localhost".into(),
        port: 5433,
        database: "shop".into(),
        user: "l1data".into(),
        ssl_mode: SslMode::Prefer,
        ca_cert_path: None,
        password: PasswordInput::Set("pw".into()),
        color: None,
        ssh: None,
        environment: None,
        sql_server_auth: None,
        assistant_read_only: false,
    }
}

#[tokio::test]
async fn boot_counts_the_saved_connections_it_cannot_read() {
    let (engine, _dir) = engine().await;
    let kept = engine.save_connection(draft("kept")).await.unwrap();
    engine.shared.store.with_saved(|c, _| {
        c.execute(r#"INSERT INTO connections (id, json) VALUES ('newer', '{"sslMode":"VerifyPinned"}')"#, []).unwrap()
    });
    let boot = engine.boot();
    assert_eq!(
        (boot.connections.iter().map(|c| c.id).collect::<Vec<_>>(), boot.unreadable_connections),
        (vec![kept.id], 1)
    );
}

#[tokio::test]
async fn a_panic_while_a_lock_is_held_does_not_break_later_calls() {
    let (engine, _dir) = engine().await;
    let kept = engine.save_connection(draft("kept")).await.unwrap();
    let shared = engine.shared.clone();
    let panicked = std::thread::spawn(move || {
        let _held = shared.connections.write();
        panic!("a bug while the connections lock is held");
    })
    .join();
    assert!(panicked.is_err());
    let boot = engine.boot();
    assert_eq!(boot.connections.iter().map(|c| c.id).collect::<Vec<_>>(), vec![kept.id]);
    let added = engine.save_connection(draft("added")).await.unwrap();
    assert_eq!(engine.boot().connections.len(), 2, "saving still works: {added:?}");
}

#[tokio::test]
async fn a_sign_in_method_from_a_newer_build_loads_but_never_connects_or_saves() {
    let (engine, _dir) = engine().await;
    let login = ConnectionDraft {
        database_kind: DatabaseKind::SqlServer,
        port: 1,
        password: PasswordInput::Clear,
        sql_server_auth: Some(SqlServerAuth::SqlLogin),
        assistant_read_only: false,
        ..draft("newer")
    };
    let saved = engine.save_connection(login.clone()).await.unwrap();
    engine
        .shared
        .store
        .upsert_connection(&ConnectionConfig { sql_server_auth: Some(SqlServerAuth::Unknown), ..saved.clone() })
        .unwrap();
    assert_eq!(
        engine.boot().connections.iter().map(|c| c.sql_server_auth).collect::<Vec<_>>(),
        [Some(SqlServerAuth::Unknown)]
    );
    let Err(ConnectError::Auth { message }) = engine.connect(saved.id).await else {
        panic!("a newer method must not connect as another one")
    };
    assert!(message.contains("newer version of L1 Data"), "{message}");
    let newer = ConnectionDraft { id: Some(saved.id), sql_server_auth: Some(SqlServerAuth::Unknown), ..login };
    let Err(ConnectError::Auth { message }) = engine.test_connection(newer.clone()).await else {
        panic!("a newer method must not test as another one")
    };
    assert!(message.contains("newer version of L1 Data"), "{message}");
    let Err(SaveError::Invalid { message }) = engine.save_connection(newer.clone()).await else {
        panic!("a newer method must not be rewritten")
    };
    assert!(message.contains("newer version of L1 Data"), "{message}");
    let Err(SaveError::Invalid { message }) =
        engine.save_connection(ConnectionDraft { sql_server_auth: None, ..newer.clone() }).await
    else {
        panic!("a save that names no method must not replace a newer one")
    };
    assert!(message.contains("newer version of L1 Data"), "{message}");
    let chosen = engine
        .save_connection(ConnectionDraft { sql_server_auth: Some(SqlServerAuth::SqlLogin), ..newer })
        .await
        .unwrap();
    assert_eq!(chosen.sql_server_auth, Some(SqlServerAuth::SqlLogin), "naming a method replaces the newer one");
}

#[tokio::test]
async fn open_creates_data_dir_and_boots_empty() {
    let (engine, _dir) = engine().await;
    assert!(engine.data_dir().is_dir());
    let boot = engine.boot();
    assert!(boot.connections.is_empty() && boot.consoles.is_empty());
    assert_eq!(boot.settings.max_rows, 200_000);
}

#[tokio::test]
async fn postgres_header_sort_does_not_require_a_connection_or_catalog() {
    let (engine, _dir) = engine().await;
    let config =
        engine.save_connection(ConnectionDraft { password: PasswordInput::Clear, ..draft("sort") }).await.unwrap();
    let db = DatabaseRef { connection_id: config.id, database: "shop".into() };
    let inspected = engine.table_order(db.clone(), "public", "orders", "ID DESC", TableOrderEdit::Inspect).unwrap();
    assert_eq!(inspected.sql, "ID DESC");
    let keys = inspected.keys.unwrap();
    assert_eq!((keys[0].column.as_str(), keys[0].desc), ("id", true));
    let sorted = engine
        .table_order(
            db.clone(),
            "public",
            "orders",
            "ID DESC",
            TableOrderEdit::Cycle { column: "id".into(), additive: true },
        )
        .unwrap();
    assert!(sorted.sql.is_empty() && sorted.keys.unwrap().is_empty());
    let advanced = "lower(name) DESC";
    let sorted = engine
        .table_order(db, "public", "orders", advanced, TableOrderEdit::Cycle { column: "id".into(), additive: false })
        .unwrap();
    assert_eq!(sorted.sql, advanced);
    assert!(sorted.keys.is_none());
    engine.shutdown().await;
}

#[tokio::test]
async fn sql_server_header_sort_reports_an_unloaded_catalog_without_starting_work() {
    let (engine, _dir) = engine().await;
    let config = engine
        .save_connection(ConnectionDraft {
            database_kind: DatabaseKind::SqlServer,
            password: PasswordInput::Clear,
            ..draft("sort")
        })
        .await
        .unwrap();
    let db = DatabaseRef { connection_id: config.id, database: "shop".into() };
    let inspected = engine.table_order(db.clone(), "dbo", "orders", "ID DESC", TableOrderEdit::Inspect).unwrap();
    assert_eq!(inspected.sql, "ID DESC");
    assert!(inspected.keys.is_none());
    let sort_engine = engine.clone();
    let error = std::thread::spawn(move || {
        sort_engine.table_order(db, "dbo", "orders", "", TableOrderEdit::Cycle { column: "id".into(), additive: false })
    })
    .join()
    .unwrap()
    .unwrap_err();
    assert!(error.contains("Connect") && error.contains("refresh") && error.contains("catalog"), "{error}");
    assert!(engine.boot().live.is_empty());
    engine.shutdown().await;
}

#[tokio::test]
async fn boot_lists_stored_chats_newest_first_as_idle() {
    let (engine, _dir) = engine().await;
    let options = ChatOptions {
        provider: ProviderKind::Claude,
        model: ModelId("opus".into()),
        effort: None,
        permission: Permission::Auto,
    };
    let record = |title: &str, updated_at_ms| store::ChatRecord {
        title: title.into(),
        created_at_ms: 1,
        updated_at_ms,
        options: options.clone(),
        session: None,
        entry_count: 4,
        access: None,
        recap_floor: 0,
    };
    let (old, new) = (ChatId(uuid::Uuid::from_u128(1)), ChatId(uuid::Uuid::from_u128(2)));
    engine.shared.store.put_chat(old, &record("old", 10)).unwrap();
    engine.shared.store.put_chat(new, &record("new", 20)).unwrap();
    let state = |id, title: &str, updated_at_ms| ChatState {
        id,
        rev: 0,
        title: title.into(),
        updated_at_ms,
        options: options.clone(),
        status: ChatStatus::Idle,
        entry_count: 4,
    };
    assert_eq!(engine.boot().chats, vec![state(new, "new", 20), state(old, "old", 10)]);
}

#[tokio::test]
async fn a_notebook_opens_and_saves_through_the_engine_in_the_files_own_line_breaks() {
    let (engine, dir) = engine().await;
    let path = dir.path().join("q.sql");
    std::fs::write(&path, "select 1;\r\n").unwrap();
    let opened = engine.notebook_open(path.to_string_lossy().into_owned()).await.unwrap();
    assert_eq!((opened.name.as_str(), opened.notebook.plain, opened.notebook.cells.len()), ("q.sql", true, 1));
    assert_eq!(opened.notebook.cells[0].text, "select 1;\n");
    let saved = engine
        .notebook_save(SaveTarget::Bound { binding: opened.binding.clone(), overwrite: None }, opened.notebook.clone())
        .await
        .unwrap();
    assert_eq!((std::fs::read(&path).unwrap(), saved.plain), (b"select 1;\r\n".to_vec(), true));

    let mut two = opened.notebook.clone();
    two.header = NotebookHeader {
        connection: Some("local".into()),
        kind: Some(DatabaseKind::Postgres),
        database: Some("shop".into()),
        params: vec![],
        unknown: vec![],
    };
    two.cells.push(NotebookCell { text: "select 2;".into(), meta: CellMeta { manual: true, ..CellMeta::default() } });
    let saved =
        engine.notebook_save(SaveTarget::Bound { binding: saved.binding, overwrite: None }, two.clone()).await.unwrap();
    let disk = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        disk,
        "-- l1 notebook: connection=\"local\" kind=\"postgres\" database=\"shop\"\r\n-- %%\r\nselect 1;\r\n\r\n-- %% mode=\"manual\"\r\nselect 2;\r\n"
    );
    assert!(!saved.plain);
    let reopened = engine.notebook_open(saved.binding.path.clone()).await.unwrap();
    assert_eq!(
        (reopened.notebook, reopened.binding),
        (NotebookText { plain: false, ..two.clone() }, saved.binding.clone())
    );

    let stale = engine.notebook_save(SaveTarget::Bound { binding: opened.binding, overwrite: None }, two).await;
    assert!(matches!(stale, Err(FileWriteError::Changed { .. })), "{stale:?}");
    engine.shutdown().await;
}

const PLAINTEXT: &str = "plaintext-hunter2";

fn db_bytes(dir: &Path) -> Vec<u8> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(DB_FILE))
        .flat_map(|p| std::fs::read(p).unwrap())
        .collect()
}

struct NoKeychain;

impl KeyStore for NoKeychain {
    fn load(&self) -> Result<Option<[u8; 32]>, SecretError> {
        Err(SecretError("keychain touched".into()))
    }

    fn save(&self, _: &[u8; 32]) -> Result<(), SecretError> {
        Err(SecretError("keychain touched".into()))
    }
}

#[tokio::test]
async fn passwordless_save_clear_and_delete_never_touch_the_keychain() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open(EngineConfig {
        data_dir: dir.path().to_owned(),
        keys: Arc::new(NoKeychain),
        agent_path: AgentPath::Fixed("".into()),
        az_binary: None,
        user_known_hosts: None,
        updates: Arc::new(crate::ScriptedTransport::named("off").unwrap()),
    })
    .await
    .unwrap();
    let saved =
        engine.save_connection(ConnectionDraft { password: PasswordInput::Clear, ..draft("dev") }).await.unwrap();
    let kept = engine
        .save_connection(ConnectionDraft { id: Some(saved.id), password: PasswordInput::Keep, ..draft("dev") })
        .await
        .unwrap();
    assert!(!kept.has_password);
    engine.delete_connection(saved.id).await.unwrap();
    let err = engine.save_connection(draft("dev")).await.unwrap_err();
    assert!(matches!(err, SaveError::Keychain { ref message } if message == "keychain touched"));
}

#[tokio::test]
async fn testing_an_entra_draft_never_reads_the_saved_password() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = |keys: Arc<dyn KeyStore>| EngineConfig {
        data_dir: dir.path().to_owned(),
        keys,
        agent_path: AgentPath::Fixed("".into()),
        az_binary: None,
        user_known_hosts: None,
        updates: Arc::new(crate::ScriptedTransport::named("off").unwrap()),
    };
    let login = ConnectionDraft {
        database_kind: DatabaseKind::SqlServer,
        port: 1,
        ssl_mode: SslMode::VerifyFull,
        sql_server_auth: Some(SqlServerAuth::SqlLogin),
        assistant_read_only: false,
        ..draft("azure")
    };
    let saved = {
        let engine = Engine::open(cfg(Arc::new(MemoryKeyStore::default()))).await.unwrap();
        let saved = engine.save_connection(login.clone()).await.unwrap();
        engine.shutdown().await;
        saved
    };
    assert!(saved.has_password);
    let engine = Engine::open(cfg(Arc::new(NoKeychain))).await.unwrap();
    let entra = ConnectionDraft {
        id: Some(saved.id),
        password: PasswordInput::Keep,
        sql_server_auth: Some(SqlServerAuth::EntraAzureCli),
        assistant_read_only: false,
        ..login
    };
    let tried = engine.test_connection(entra).await;
    assert!(matches!(tried, Err(ConnectError::Network { .. })), "the keychain was read: {tried:?}");
}

#[tokio::test]
async fn settings_a_newer_build_saved_load_as_the_defaults_and_stay_saved() {
    let (engine, dir) = engine().await;
    let newer = serde_json::json!({ "colorScheme": "Sepia", "maxRows": 5 });
    engine.shared.store.kv_set(KV_SETTINGS, &newer).unwrap();
    engine.shutdown().await;
    drop(engine);
    let config = EngineConfig {
        data_dir: dir.path().join("nested"),
        keys: Arc::new(MemoryKeyStore::default()),
        agent_path: AgentPath::Fixed("".into()),
        az_binary: None,
        user_known_hosts: None,
        updates: Arc::new(crate::ScriptedTransport::named("off").unwrap()),
    };
    let reopened = Engine::open(config).await.unwrap();
    assert_eq!(reopened.boot().settings.max_rows, Settings::default().max_rows);
    assert_eq!(reopened.shared.store.kv_get::<serde_json::Value>(KV_SETTINGS).unwrap(), Some(newer));
}

#[tokio::test]
async fn refused_writes_return_the_store_error_and_settings_still_apply() {
    let (engine, dir) = engine().await;
    let db = rusqlite::Connection::open(dir.path().join("nested").join(DB_FILE)).unwrap();
    let refused = |message: &str| message.contains("disk is full");
    db.execute_batch(
        "CREATE TRIGGER refuse_access BEFORE INSERT ON kv WHEN NEW.key = 'assistant_access'
             BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;",
    )
    .unwrap();
    let full = Settings { assistant_access: AssistantAccess::Full, ..engine.settings() };
    assert!(matches!(engine.set_settings(full), Err(SettingsError::Unsaved { message }) if refused(&message)));
    assert_eq!(engine.settings().assistant_access, AssistantAccess::Full);

    db.execute_batch(
            "INSERT INTO history (at_ms, connection_id, connection_name, database, sql, elapsed_ms, outcome_json)
             VALUES (0, 'c', 'dev', 'shop', 'select 1', 1, '{\"kind\":\"Cancelled\"}');
             CREATE TRIGGER refuse_kv BEFORE INSERT ON kv BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;
             CREATE TRIGGER refuse_clear BEFORE DELETE ON history BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;",
        )
        .unwrap();
    let settings = engine.set_settings(Settings { max_rows: 10, ..engine.settings() });
    assert!(matches!(settings, Err(SettingsError::Unsaved { message }) if refused(&message)));
    assert_eq!(engine.settings().max_rows, 10);
    let workspace = engine.save_workspace(Workspace::default());
    assert!(matches!(workspace, Err(WorkspaceError::Store { message }) if refused(&message)));
    assert!(matches!(engine.clear_history(), Err(HistoryClearError::Store { message }) if refused(&message)));
}

#[tokio::test]
async fn connections_settings_and_workspace_persist_across_open() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(MemoryKeyStore::default());
    let cfg = || EngineConfig {
        data_dir: dir.path().to_owned(),
        keys: keys.clone(),
        agent_path: AgentPath::Fixed("".into()),
        az_binary: None,
        user_known_hosts: None,
        updates: Arc::new(crate::ScriptedTransport::named("off").unwrap()),
    };
    let password = |engine: &Engine, id| engine.shared.saved_secret(id, SecretSlot::Database).unwrap();
    let saved = {
        let engine = Engine::open(cfg()).await.unwrap();
        let saved = engine
            .save_connection(ConnectionDraft {
                password: PasswordInput::Set(PLAINTEXT.into()),
                environment: Some(Environment::Production),
                ..draft("dev")
            })
            .await
            .unwrap();
        assert!(saved.has_password);
        assert_eq!(password(&engine, saved.id).as_deref(), Some(PLAINTEXT));
        engine.set_settings(Settings { max_rows: 10, ..Settings::default() }).unwrap();
        engine
            .save_workspace(Workspace {
                layout: Layout { sidebar: false, ..Layout::default() },
                ..Workspace::default()
            })
            .unwrap();
        saved
    };
    let engine = Engine::open(cfg()).await.unwrap();
    let boot = engine.boot();
    assert_eq!(boot.connections.len(), 1);
    assert_eq!(boot.connections[0].id, saved.id);
    assert_eq!(boot.connections[0].environment, Some(Environment::Production));
    assert_eq!(boot.settings.max_rows, 10);
    assert!(!boot.workspace.layout.sidebar);
    assert_eq!(password(&engine, saved.id).as_deref(), Some(PLAINTEXT));
    assert!(!db_bytes(dir.path()).windows(PLAINTEXT.len()).any(|w| w == PLAINTEXT.as_bytes()));

    let renamed = engine
        .save_connection(ConnectionDraft {
            id: Some(saved.id),
            name: "renamed".into(),
            password: PasswordInput::Keep,
            ..draft("x")
        })
        .await
        .unwrap();
    assert!(renamed.has_password && renamed.name == "renamed");
    assert_eq!(renamed.environment, None, "the draft's environment replaces the saved one");
    assert_eq!(password(&engine, saved.id).as_deref(), Some(PLAINTEXT));
    let cleared = engine
        .save_connection(ConnectionDraft { id: Some(saved.id), password: PasswordInput::Clear, ..draft("x") })
        .await
        .unwrap();
    assert!(!cleared.has_password);
    assert_eq!(engine.shared.store.secret(saved.id, SecretSlot::Database).unwrap(), None);
    assert_eq!(password(&engine, saved.id), None);
    assert_eq!(engine.boot().connections.len(), 1);

    engine.delete_connection(saved.id).await.unwrap();
    assert!(engine.boot().connections.is_empty());
}

#[tokio::test]
async fn the_ssh_secret_follows_the_save_rules() {
    let (engine, _dir) = engine().await;
    let tunnel = |auth: SshAuth, secret| {
        Some(SshTunnelDraft { host: " bastion ".into(), port: 22, user: "tunnel ".into(), auth, secret })
    };
    let set = |s: &str| PasswordInput::Set(s.into());
    let saved = engine
        .save_connection(ConnectionDraft { ssh: tunnel(SshAuth::Password, set("pw")), ..draft("t") })
        .await
        .unwrap();
    let id = saved.id;
    let secret = || engine.shared.saved_secret(id, SecretSlot::Ssh).unwrap();
    let save = |ssh| {
        engine.save_connection(ConnectionDraft { id: Some(id), password: PasswordInput::Keep, ssh, ..draft("t") })
    };
    assert_eq!(
        saved.ssh,
        Some(SshTunnel {
            host: "bastion".into(),
            port: 22,
            user: "tunnel".into(),
            auth: SshAuth::Password,
            has_secret: true
        })
    );
    assert_eq!(secret().as_deref(), Some("pw"));

    assert!(save(tunnel(SshAuth::Password, PasswordInput::Keep)).await.unwrap().ssh.unwrap().has_secret);
    assert_eq!(secret().as_deref(), Some("pw"), "Keep keeps the secret while the auth kind is unchanged");

    let key = SshAuth::Key { path: " ~/.ssh/id_ed25519 ".into() };
    let switched = save(tunnel(key.clone(), PasswordInput::Keep)).await.unwrap().ssh.unwrap();
    assert_eq!((switched.auth, switched.has_secret), (SshAuth::Key { path: "~/.ssh/id_ed25519".into() }, false));
    assert_eq!(secret(), None, "a password is never kept as a passphrase");

    assert!(save(tunnel(key, set("l1data"))).await.unwrap().ssh.unwrap().has_secret);
    let agent = save(tunnel(SshAuth::Agent { socket: Some(" ".into()) }, set("ignored"))).await.unwrap().ssh.unwrap();
    assert_eq!((agent.auth, agent.has_secret), (SshAuth::Agent { socket: None }, false));
    assert_eq!(secret(), None, "agent auth holds no secret");

    save(tunnel(SshAuth::Password, set("pw2"))).await.unwrap();
    assert!(!save(tunnel(SshAuth::Password, PasswordInput::Clear)).await.unwrap().ssh.unwrap().has_secret);
    assert_eq!(secret(), None);

    save(tunnel(SshAuth::Password, set("pw3"))).await.unwrap();
    assert_eq!(save(None).await.unwrap().ssh, None);
    assert_eq!(secret(), None, "removing the tunnel deletes its secret");
    assert_eq!(
        engine.shared.saved_secret(id, SecretSlot::Database).unwrap().as_deref(),
        Some("pw"),
        "the database password is untouched"
    );

    save(tunnel(SshAuth::Password, set("pw4"))).await.unwrap();
    engine.delete_connection(id).await.unwrap();
    assert_eq!(engine.shared.store.secret(id, SecretSlot::Ssh).unwrap(), None);
}

#[tokio::test]
async fn an_invalid_tunnel_is_rejected_before_any_secret_is_sealed() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open(EngineConfig {
        data_dir: dir.path().to_owned(),
        keys: Arc::new(NoKeychain),
        agent_path: AgentPath::Fixed("".into()),
        az_binary: None,
        user_known_hosts: None,
        updates: Arc::new(crate::ScriptedTransport::named("off").unwrap()),
    })
    .await
    .unwrap();
    let tunnel = SshTunnelDraft {
        host: "bastion".into(),
        port: 22,
        user: "tunnel".into(),
        auth: SshAuth::Password,
        secret: PasswordInput::Set("pw".into()),
    };
    for bad in [
        SshTunnelDraft { host: " ".into(), ..tunnel.clone() },
        SshTunnelDraft { port: 0, ..tunnel.clone() },
        SshTunnelDraft { user: "".into(), ..tunnel.clone() },
        SshTunnelDraft { auth: SshAuth::Key { path: " ".into() }, ..tunnel.clone() },
    ] {
        let err = engine.save_connection(ConnectionDraft { ssh: Some(bad.clone()), ..draft("x") }).await.unwrap_err();
        assert!(matches!(err, SaveError::Invalid { .. }), "{bad:?}: {err:?}");
    }
    assert!(engine.boot().connections.is_empty());
}

#[tokio::test]
async fn invalid_drafts_are_rejected() {
    let (engine, _dir) = engine().await;
    let err = engine.save_connection(ConnectionDraft { name: "  ".into(), ..draft("x") }).await.unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }));
    let err = engine.save_connection(ConnectionDraft { port: 0, ..draft("x") }).await.unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }));
    assert!(engine.boot().connections.is_empty());
}

#[tokio::test]
async fn format_edits_are_in_utf16_units_past_non_ascii_text() {
    let (engine, _dir) = engine().await;
    assert_eq!(
        engine.editor_format(
            "select 'café 😀';\nselect a,b from t;\n",
            RunTarget::Cursor { offset: DocOffset(20) },
            DatabaseKind::Postgres
        ),
        Ok(FormatEdit { from: DocOffset(18), to: DocOffset(35), insert: "SELECT a,\n  b\nFROM t".into() })
    );
    assert_eq!(
        engine.editor_format(
            "-- café 😀\nselect a,b from t",
            RunTarget::Cursor { offset: DocOffset(13) },
            DatabaseKind::Postgres
        ),
        Ok(FormatEdit {
            from: DocOffset(0), to: DocOffset(28), insert: "-- café 😀\nSELECT a,\n  b\nFROM t".into()
        }),
        "a leading comment is part of its statement"
    );
    assert_eq!(
        engine.editor_format(
            "select '漢字';\nselect 'é', x from t; select 2",
            RunTarget::Cursor { offset: DocOffset(15) },
            DatabaseKind::Postgres
        ),
        Ok(FormatEdit { from: DocOffset(13), to: DocOffset(33), insert: "SELECT 'é',\n  x\nFROM t".into() })
    );
}

#[tokio::test]
async fn format_covers_the_statements_a_selection_touches_and_keeps_the_text_between() {
    let (engine, _dir) = engine().await;
    let text = "select 1;\nselect a,b from t;";
    let both = FormatEdit { from: DocOffset(0), to: DocOffset(27), insert: "SELECT 1;\nSELECT a,\n  b\nFROM t".into() };
    assert_eq!(
        engine.editor_format(
            text,
            RunTarget::Selection { from: DocOffset(3), to: DocOffset(12) },
            DatabaseKind::Postgres
        ),
        Ok(both.clone())
    );
    assert_eq!(engine.editor_format(text, RunTarget::All, DatabaseKind::Postgres), Ok(both));
    assert_eq!(
        engine.editor_format(
            text,
            RunTarget::Selection { from: DocOffset(8), to: DocOffset(10) },
            DatabaseKind::Postgres
        ),
        Err(FormatError::NothingToFormat),
        "only the semicolon and the newline"
    );
    assert_eq!(
        engine.editor_format(
            "select 1;\n\nselect 2",
            RunTarget::Cursor { offset: DocOffset(10) },
            DatabaseKind::Postgres
        ),
        Err(FormatError::NothingToFormat)
    );
}

#[tokio::test]
async fn console_requires_a_known_connection_and_results_are_gone_without_a_run() {
    let (engine, _dir) = engine().await;
    let tab = TabId(uuid::Uuid::new_v4());
    let unknown = ConsoleConfig {
        connection_id: ConnectionId(uuid::Uuid::new_v4()),
        database: "shop".into(),
        schema: None,
        mode: TxnMode::AutoCommit,
    };
    assert!(matches!(engine.console_configure(tab, unknown).await, Err(ConfigureError::UnknownConnection)));
    let r = ResultRef { tab_id: tab, run_id: RunId(1), index: 0 };
    assert!(matches!(engine.result_page(r, 0, 10), Err(ResultError::Gone)));
    assert!(matches!(engine.result_find(r, "x".into(), ResultFindDirection::First).await, Err(ResultError::Gone)));
    assert!(matches!(
        engine
            .console_run(
                tab,
                RunRequest::Script {
                    text: "select 1".into(),
                    target: RunTarget::All,
                    mode: RunMode::Run,
                    params: Vec::new(),
                    cells: Vec::new()
                },
                None
            )
            .await,
        Err(RunError::NotConfigured)
    ));
    assert!(matches!(engine.console_commit(tab, None).await, Err(TxnError::NoTransaction)));
}

#[tokio::test]
async fn mssql_manual_configuration_is_accepted_without_connecting() {
    let (engine, _dir) = engine().await;
    let connection = engine
        .save_connection(ConnectionDraft { database_kind: DatabaseKind::SqlServer, ..draft("mssql") })
        .await
        .unwrap();
    let tab = TabId(uuid::Uuid::new_v4());
    let config = |mode| ConsoleConfig { connection_id: connection.id, database: "shop".into(), schema: None, mode };
    assert_eq!(engine.console_configure(tab, config(TxnMode::Manual)).await.unwrap().config.mode, TxnMode::Manual);
    assert_eq!(
        engine.console_configure(tab, config(TxnMode::AutoCommit)).await.unwrap().config.mode,
        TxnMode::AutoCommit
    );
    assert!(engine.shared.instance(connection.id).is_none());
}

#[tokio::test]
async fn mssql_count_revalidates_the_tab_after_awaiting_its_catalog() {
    for change in ["target", "close", "disconnect"] {
        let (engine, _dir) = engine().await;
        let refuser = Refuser::start();
        let config = engine
            .save_connection(ConnectionDraft {
                database_kind: DatabaseKind::SqlServer,
                host: "127.0.0.1".into(),
                port: refuser.port,
                ..draft("count setup race")
            })
            .await
            .unwrap();
        let db = DatabaseRef { connection_id: config.id, database: config.database.clone() };
        let catalog = Arc::new(Catalog {
            database_kind: DatabaseKind::SqlServer,
            db: db.clone(),
            version: 1,
            default_schema: Some("dbo".into()),
            schemas: Vec::new(),
            extensions: Vec::new(),
        });
        let home = DbSlot::new(db.clone());
        home.set(CatalogSlot::Ready(catalog.clone()));
        let instance = Arc::new(Instance::new(
            config.clone(),
            ServerInfo { version: "count fixture".into(), version_num: 0, encoding: "UTF8".into() },
            db.database.clone(),
            vec![connection::DatabaseInfo { name: db.database.clone(), system: false, access: DbAccess::Ok }],
            ConnectionView::initial(),
            home,
        ));
        engine.shared.set_connection(config.id, ConnSlot::Connected(instance.clone()));
        let tab = TabId(uuid::Uuid::new_v4());
        let c = ConsoleConfig {
            connection_id: config.id,
            database: db.database.clone(),
            schema: None,
            mode: TxnMode::AutoCommit,
        };
        engine.console_configure(tab, c.clone()).await.unwrap();
        let slot = instance.slot(&db.database).unwrap();
        let meta = slot.meta.lock().await;
        slot.set(CatalogSlot::Opening);
        let query = TableQuery {
            filters: vec![ColumnFilter { column: "id".into(), op: FilterOp::Eq, value: "1".into() }],
            ..Default::default()
        };
        let mut count = Box::pin(engine.exact_row_count(tab, db, "dbo".into(), "unused_count_table".into(), query));
        assert!(futures_util::poll!(count.as_mut()).is_pending(), "count must wait for the catalog");
        match change {
            "target" => {
                engine
                    .console_configure(tab, ConsoleConfig { database: "unconfigured_count_target".into(), ..c })
                    .await
                    .unwrap();
            }
            "close" => {
                engine.console_close(tab, true).await.unwrap();
            }
            "disconnect" => {
                engine.disconnect(config.id, true).await.unwrap();
            }
            _ => unreachable!(),
        }
        slot.set(CatalogSlot::Ready(catalog));
        drop(meta);
        let result = tokio::time::timeout(Duration::from_secs(5), count).await.unwrap();
        match change {
            "disconnect" => assert!(matches!(result, Err(CountError::NotConnected)), "{result:?}"),
            _ => assert!(
                matches!(result, Err(CountError::Failed { ref message }) if message.contains("target changed")),
                "{result:?}"
            ),
        }
        assert_eq!(refuser.accepted.load(Ordering::SeqCst), 0, "stale count must not open a native session");
        engine.shutdown().await;
    }
}

#[cfg(feature = "pg-tests")]
#[tokio::test]
async fn a_task_that_panics_holding_the_session_fails_its_run_and_frees_the_tab() {
    use crate::console::{SessionSlot, Work};

    async fn finished(engine: &Engine, tab: TabId, run_id: RunId) -> ConsoleState {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let state = engine.boot().consoles.into_iter().find(|s| s.tab_id == tab).unwrap();
                if matches!(state.run, RunState::Finished { run_id: r, .. } if r == run_id) {
                    break state;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the run ends")
    }
    let select = |n: u8| RunRequest::Script {
        text: format!("select {n}"),
        target: RunTarget::All,
        mode: RunMode::Run,
        params: Vec::new(),
        cells: Vec::new(),
    };

    let (engine, _dir) = engine().await;
    let url =
        std::env::var("L1_DATA_TEST_PG").unwrap_or_else(|_| "postgres://l1data:l1data@localhost:5433/shop".into());
    let saved = engine.save_connection(draft_from_url(&url, "panic").unwrap()).await.unwrap();
    let tab = TabId(uuid::Uuid::new_v4());
    engine
        .console_configure(
            tab,
            ConsoleConfig {
                connection_id: saved.id,
                database: saved.database.clone(),
                schema: None,
                mode: TxnMode::AutoCommit,
            },
        )
        .await
        .unwrap();
    let opened = engine.console_run(tab, select(1), None).await.unwrap();
    finished(&engine, tab, opened.run_id).await;

    let s = &engine.shared;
    let console = s.console(tab).unwrap();
    let run_id = s.next_run_id();
    let session = {
        let mut inner = console.inner.lock().await;
        let SessionSlot::Idle(idle) = &inner.session else { panic!("the first run left its session idle") };
        let target = writes::Target {
            saved: &saved,
            opened: idle.opened(),
            console: &inner.config,
            txn: inner.txn,
            unasked: &inner.unasked,
        };
        let checked = writes::check(&target, &["select 1"], None).unwrap();
        let (session, _stop) = console.take_session(&mut inner, run_id, Work::Run(checked)).unwrap();
        let range = DocRange { from: DocOffset(0), to: DocOffset(0) };
        inner.run = RunState::Running {
            run_id,
            started_at_ms: console::now_ms(),
            statements: [StmtStatus::Running, StmtStatus::Pending]
                .into_iter()
                .zip(0..)
                .map(|(status, index)| StatementRun { index, range, status, outputs: Vec::new() })
                .collect(),
        };
        console.publish(&mut inner, s);
        session
    };
    s.spawn_holding(console.clone(), run_id, async move {
        let _held = session;
        panic!("boom");
    });

    let state = finished(&engine, tab, run_id).await;
    let RunState::Finished { outcome: RunOutcome::Failed, statements, .. } = &state.run else {
        panic!("{:?}", state.run)
    };
    assert!(
        matches!(&statements[0].status, StmtStatus::Failed { error } if error.message.ends_with(": boom")),
        "{:?}",
        statements[0].status
    );
    assert!(matches!(statements[1].status, StmtStatus::Skipped), "{:?}", statements[1].status);
    assert!(matches!(state.session, SessionState::Lost { .. }) && state.work.is_none(), "{state:?}");

    let next = engine.console_run(tab, select(2), None).await.expect("the tab accepts another run");
    let state = finished(&engine, tab, next.run_id).await;
    assert!(matches!(state.run, RunState::Finished { outcome: RunOutcome::Ok, .. }), "{:?}", state.run);
    assert!(matches!(state.session, SessionState::Open { .. }), "{:?}", state.session);
    engine.shutdown().await;
}

#[tokio::test]
async fn a_view_edit_while_disconnected_is_refused() {
    let (engine, _dir) = engine().await;
    let config = engine.save_connection(draft("x")).await.unwrap();
    let edit = ViewEdit::Database { name: "reporting".into(), shown: true };
    assert!(matches!(engine.edit_view(config.id, edit).await, Err(CatalogError::NotConnected)));
    assert!(engine.shared.store.view(config.id).unwrap().is_none(), "nothing was persisted");
}

/// A listener that accepts and drops every connection, so a session open fails at once. The
/// count tells whether a task reached the network.
struct Refuser {
    port: u16,
    accepted: Arc<AtomicU64>,
}

impl Refuser {
    fn start() -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(AtomicU64::new(0));
        let count = accepted.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                drop(conn);
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        Self { port, accepted }
    }
}

/// A connected instance whose home catalog is Ready and whose other databases point at
/// `refuser`, without a server: every network path these tests take fails fast.
async fn fake_connected(engine: &Arc<Engine>, refuser: &Refuser, databases: &[&str]) -> (ConnectionId, Arc<Instance>) {
    let config = engine
        .save_connection(ConnectionDraft {
            host: "127.0.0.1".into(),
            port: refuser.port,
            password: PasswordInput::Clear,
            ..draft("fake")
        })
        .await
        .unwrap();
    let home = config.database.clone();
    let db = DatabaseRef { connection_id: config.id, database: home.clone() };
    let slot = DbSlot::new(db.clone());
    slot.set(CatalogSlot::Ready(Arc::new(Catalog {
        database_kind: crate::model::DatabaseKind::Postgres,
        db,
        version: 1,
        default_schema: Some("public".into()),
        schemas: Vec::new(),
        extensions: Vec::new(),
    })));
    let list = std::iter::once(home.as_str())
        .chain(databases.iter().copied())
        .map(|name| connection::DatabaseInfo { name: name.into(), system: false, access: DbAccess::Ok })
        .collect();
    let server = ServerInfo { version: "16.0".into(), version_num: 160000, encoding: "UTF8".into() };
    let instance = Arc::new(Instance::new(config.clone(), server, home, list, ConnectionView::initial(), slot));
    engine.shared.set_connection(config.id, ConnSlot::Connected(instance.clone()));
    (config.id, instance)
}

fn probe_of(instance: &Instance, name: &str) -> Option<SchemaCount> {
    instance.probes.lock().get(name).cloned()
}

async fn wait_until(what: &str, done: impl Fn() -> bool) {
    let started = std::time::Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(5), "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Tauri runs a sync command inline on the main thread, outside its tokio runtime. The
/// engine's fire-and-forget entry points must work from there.
#[tokio::test]
async fn probe_databases_works_from_a_thread_without_a_runtime() {
    let (engine, _dir) = engine().await;
    let refuser = Refuser::start();
    let (id, instance) = fake_connected(&engine, &refuser, &["x"]).await;
    let caller = engine.clone();
    let joined = std::thread::spawn(move || caller.probe_databases(id, vec!["x".into()])).join();
    assert!(joined.is_ok(), "probe_databases panicked off the runtime");
    wait_until("the probe never finished", || {
        matches!(probe_of(&instance, "x"), Some(SchemaCount::Unavailable { .. }))
    })
    .await;
    assert_eq!(refuser.accepted.load(Ordering::SeqCst), 1);
}

/// Probe bookkeeping and the connection snapshot take the instance's locks from opposite
/// ends unless both follow the documented order. Both paths hammer the same instance; a
/// deadlock shows as a timeout.
#[tokio::test]
async fn probes_and_snapshots_never_deadlock() {
    let (engine, _dir) = engine().await;
    let refuser = Refuser::start();
    let (id, _instance) = fake_connected(&engine, &refuser, &["x"]).await;
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    for worker in 0..2 {
        let (engine, done_tx) = (engine.clone(), done_tx.clone());
        std::thread::spawn(move || {
            while std::time::Instant::now() < deadline {
                if worker == 0 {
                    engine.probe_databases(id, vec!["x".into()]);
                } else {
                    engine.shared.republish_connection(id);
                }
            }
            done_tx.send(()).unwrap();
        });
    }
    drop(done_tx);
    for _ in 0..2 {
        assert!(done_rx.recv_timeout(Duration::from_secs(5)).is_ok(), "a worker is deadlocked");
    }
}

/// Up to four probes run at once; the rest wait for a permit. A disconnect while they wait
/// must not let them open sessions afterwards.
#[tokio::test]
async fn probes_queued_behind_the_gate_open_no_session_after_a_disconnect() {
    let (engine, _dir) = engine().await;
    let refuser = Refuser::start();
    let (id, instance) = fake_connected(&engine, &refuser, &["x"]).await;
    let held = instance.probe_gate.acquire_many(connection::PROBE_PERMITS as u32).await.unwrap();
    engine.probe_databases(id, vec!["x".into()]);
    assert_eq!(probe_of(&instance, "x"), Some(SchemaCount::Probing));
    engine.disconnect(id, false).await.unwrap();
    drop(held);
    wait_until("the queued probe never took its permit", || {
        instance.probe_gate.available_permits() == connection::PROBE_PERMITS
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(refuser.accepted.load(Ordering::SeqCst), 0, "a probe connected after the disconnect");
}

/// Another thread's reconcile that read the view before an edit must not undo the edit's
/// slot once the edit's own reconcile has run.
#[tokio::test]
async fn a_concurrent_reconcile_cannot_undo_a_shown_database() {
    let (engine, _dir) = engine().await;
    let refuser = Refuser::start();
    let (id, instance) = fake_connected(&engine, &refuser, &["x"]).await;
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    let churn = {
        let engine = engine.clone();
        std::thread::spawn(move || {
            while std::time::Instant::now() < deadline {
                engine.shared.reconcile(id);
            }
        })
    };
    let known = Known { home: &instance.home, databases: &[], catalogs: &HashMap::new() };
    let shown = ConnectionView::initial().apply(&ViewEdit::Database { name: "x".into(), shown: true }, &known);
    let hidden = ConnectionView::initial();
    let mut lost = 0;
    while std::time::Instant::now() < deadline {
        for (view, want_slot) in [(&shown, true), (&hidden, false)] {
            *instance.view.write() = view.clone();
            engine.shared.reconcile(id);
            if instance.slot("x").is_some() != want_slot {
                lost += 1;
            }
        }
    }
    churn.join().unwrap();
    assert_eq!(lost, 0, "a stale reconcile undid an edit {lost} times");
}
