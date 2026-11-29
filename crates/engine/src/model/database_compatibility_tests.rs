
use super::*;

#[test]
fn old_connections_and_sent_context_load_as_postgres_and_unknown_kinds_fail() {
    let mut saved = serde_json::json!({"id":Uuid::nil(), "name":"legacy", "host":"localhost", "port":5432, "database":"shop", "user":"reader", "sslMode":"Prefer", "hasPassword":false});
    let config: ConnectionConfig = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(config.database_kind, DatabaseKind::Postgres);
    assert_eq!(serde_json::to_value(&config).unwrap()["databaseKind"], "Postgres");
    saved["databaseKind"] = serde_json::json!("SqlServer");
    assert_eq!(
        serde_json::from_value::<ConnectionConfig>(saved.clone()).unwrap().database_kind,
        DatabaseKind::SqlServer
    );
    saved["databaseKind"] = serde_json::json!("unknown");
    assert!(serde_json::from_value::<ConnectionConfig>(saved).is_err());
    let sent: SentContext = serde_json::from_value(serde_json::json!({"db":{"connectionId":Uuid::nil(),"database":"shop"},"connectionName":"old", "tabTitle":"query"})).unwrap();
    assert_eq!(sent.database_kind, Some(DatabaseKind::Postgres));
    let entry: Entry = serde_json::from_value(serde_json::json!({"kind":"User", "atMs":0,"text":"question","context":{"db":{"connectionId":Uuid::nil(),"database":"shop"},"connectionName":"old", "tabTitle":"query"}})).unwrap();
    assert!(matches!(
        entry,
        Entry::User { context: Some(SentContext { database_kind: Some(DatabaseKind::Postgres), .. }), .. }
    ));
}

#[test]
fn connections_saved_before_tunnels_existed_load_without_one() {
    let saved = serde_json::json!({"databaseKind":"Postgres", "id":Uuid::nil(), "name":"legacy", "host":"localhost", "port":5432, "database":"shop", "user":"reader", "sslMode":"Prefer", "caCertPath":null, "hasPassword":true, "color":null});
    let config: ConnectionConfig = serde_json::from_value(saved).unwrap();
    assert_eq!(config.ssh, None);
    let tunnel = SshTunnel {
        host: "bastion".into(),
        port: 2222,
        user: "tunnel".into(),
        auth: SshAuth::Key { path: "~/.ssh/id_ed25519".into() },
        has_secret: true,
    };
    let stored = serde_json::to_value(ConnectionConfig { ssh: Some(tunnel.clone()), ..config }).unwrap();
    assert_eq!(
        stored["ssh"],
        serde_json::json!({"host":"bastion", "port":2222, "user":"tunnel", "auth":{"kind":"Key", "path":"~/.ssh/id_ed25519"}, "hasSecret":true})
    );
    assert_eq!(serde_json::from_value::<ConnectionConfig>(stored).unwrap().ssh, Some(tunnel));
}

#[test]
fn connections_saved_before_environments_load_as_not_set() {
    let saved = serde_json::json!({"databaseKind":"Postgres", "id":Uuid::nil(), "name":"legacy", "host":"localhost", "port":5432, "database":"shop", "user":"reader", "sslMode":"Prefer", "caCertPath":null, "hasPassword":true, "color":null, "ssh":null});
    assert_eq!(serde_json::from_value::<ConnectionConfig>(saved).unwrap().environment, None);
}

#[test]
fn a_production_connection_round_trips() {
    let saved = serde_json::json!({"databaseKind":"Postgres", "id":Uuid::nil(), "name":"prod-postgres", "host":"db.internal", "port":5432, "database":"shop", "user":"reader", "sslMode":"VerifyFull", "caCertPath":null, "hasPassword":true, "color":"red", "ssh":null, "environment":"Production", "sqlServerAuth":null, "assistantReadOnly":false});
    let config: ConnectionConfig = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(config.environment, Some(Environment::Production));
    assert_eq!(serde_json::to_value(&config).unwrap(), saved);
    let unset = serde_json::to_value(ConnectionConfig { environment: None, ..config }).unwrap();
    assert_eq!(unset["environment"], serde_json::Value::Null);
}

#[test]
fn sql_server_connections_saved_before_entra_load_as_sql_login() {
    let saved = serde_json::json!({"databaseKind":"SqlServer", "id":Uuid::nil(), "name":"legacy", "host":"localhost", "port":1433, "database":"shop", "user":"sa", "sslMode":"Require", "caCertPath":null, "hasPassword":true, "color":null, "ssh":null, "environment":null});
    assert_eq!(serde_json::from_value::<ConnectionConfig>(saved).unwrap().sql_server_auth, None);
}

#[test]
fn each_sql_server_auth_round_trips_and_a_newer_one_loads_as_unknown() {
    let mut saved = serde_json::json!({"databaseKind":"SqlServer", "id":Uuid::nil(), "name":"azure", "host":"db.example.net", "port":1433, "database":"shop", "user":"", "sslMode":"VerifyFull", "caCertPath":null, "hasPassword":false, "color":null, "ssh":null, "environment":null, "sqlServerAuth":null, "assistantReadOnly":false});
    for (wire, auth) in [
        (serde_json::Value::Null, None),
        ("SqlLogin".into(), Some(SqlServerAuth::SqlLogin)),
        ("EntraAzureCli".into(), Some(SqlServerAuth::EntraAzureCli)),
    ] {
        saved["sqlServerAuth"] = wire;
        let config: ConnectionConfig = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(config.sql_server_auth, auth);
        assert_eq!(serde_json::to_value(&config).unwrap(), saved);
    }
    for newer in [
        serde_json::json!("EntraDeviceCode"),
        serde_json::json!({"EntraServicePrincipal":{"clientId":"x"}}),
        serde_json::json!(7),
    ] {
        saved["sqlServerAuth"] = newer.clone();
        assert_eq!(
            serde_json::from_value::<ConnectionConfig>(saved.clone()).unwrap().sql_server_auth,
            Some(SqlServerAuth::Unknown),
            "{newer}"
        );
    }
}

/// The hand-written reader defaults these fields for old rows; the wire type must still require them.
#[test]
fn bindings_require_the_fields_old_rows_default() {
    let bindings = include_str!("../../../../src/ipc/bindings.ts");
    let block = |name: &str| {
        let start = bindings
            .find(&format!("export type {name} = {{"))
            .unwrap_or_else(|| panic!("{name} is not in bindings.ts"));
        &bindings[start..start + bindings[start..].find("};").unwrap()]
    };
    assert!(block("ConnectionConfig").contains("\tssh: SshTunnel | null,"), "{}", block("ConnectionConfig"));
    assert!(block("ConnectionDraft").contains("\tssh: SshTunnelDraft | null,"), "{}", block("ConnectionDraft"));
    assert!(block("ConnectionConfig").contains("\tenvironment: Environment | null,"), "{}", block("ConnectionConfig"));
    assert!(block("ConnectionDraft").contains("\tenvironment: Environment | null,"), "{}", block("ConnectionDraft"));
    assert!(
        block("ConnectionConfig").contains("\tsqlServerAuth: SqlServerAuth | null,"),
        "{}",
        block("ConnectionConfig")
    );
    assert!(
        block("ConnectionDraft").contains("\tsqlServerAuth: SqlServerAuth | null,"),
        "{}",
        block("ConnectionDraft")
    );
}
