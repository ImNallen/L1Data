use super::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::collections::HashMap;

#[test]
fn struct_variant_fields_are_camel_case_and_tags_keep_variant_names() {
    let err = CatalogError::UnknownDatabase { database: "reporting".into() };
    assert_eq!(serde_json::to_value(err).unwrap(), json!({ "kind": "UnknownDatabase", "database": "reporting" }));
    let status = CatalogStatus::Ready { version: 3 };
    assert_eq!(serde_json::to_value(status).unwrap(), json!({ "kind": "Ready", "version": 3 }));
}

#[test]
fn tabs_saved_before_they_carried_a_database_load_with_none() {
    let tab: TabSnapshot = serde_json::from_value(json!({
            "kind": "Table", "id": "00000000-0000-0000-0000-000000000001", "connectionId": "00000000-0000-0000-0000-000000000002",
            "schema": "public", "table": "orders", "page": 0
        }))
        .unwrap();
    assert_eq!(tab.console.database, None);
    let console: ConsoleConfigSnapshot = serde_json::from_value(
        json!({ "connectionId": "00000000-0000-0000-0000-000000000002", "schema": null, "mode": "Manual" }),
    )
    .unwrap();
    assert_eq!((console.database, console.mode), (None, TxnMode::Manual));
}

const TAB: &str = "00000000-0000-0000-0000-000000000001";
const CONN: &str = "00000000-0000-0000-0000-000000000002";

fn uuid(s: &str) -> Uuid {
    s.parse().unwrap()
}

#[test]
fn an_old_table_tab_loads_as_an_auto_commit_tab_bound_to_its_table() {
    let tab: TabSnapshot = serde_json::from_value(json!({
        "kind": "Table", "id": TAB, "connectionId": CONN, "database": "shop",
        "schema": "public", "table": "orders", "page": 2, "query": { "orderBy": "id", "filters": [], "where": "" }
    }))
    .unwrap();
    assert_eq!((tab.id, tab.title.as_str(), tab.text), (TabId(uuid(TAB)), "orders", None));
    assert_eq!(
        (tab.console.connection_id, tab.console.database.as_deref(), tab.console.schema, tab.console.mode),
        (Some(ConnectionId(uuid(CONN))), Some("shop"), None, TxnMode::AutoCommit)
    );
    let query = TableQuery { order_by: "id".into(), ..Default::default() };
    assert_eq!(tab.table, Some(TableSnapshot { schema: "public".into(), table: "orders".into(), page: 2, query }));
}

#[test]
fn an_old_sql_tab_loads_with_its_text_and_no_table() {
    let tab: TabSnapshot = serde_json::from_value(json!({
        "kind": "Sql", "id": TAB, "title": "q.sql", "text": "select 1",
        "console": { "connectionId": CONN, "database": "reporting", "schema": null, "mode": "Manual" }
    }))
    .unwrap();
    assert_eq!((tab.title.as_str(), tab.text.as_deref(), tab.table), ("q.sql", Some("select 1"), None));
    assert_eq!((tab.console.database.as_deref(), tab.console.mode), (Some("reporting"), TxnMode::Manual));
}

#[test]
fn a_tab_round_trips_its_text_mode_and_table() {
    let value = json!({
        "id": TAB, "title": "orders", "text": "select * from orders",
        "console": { "connectionId": CONN, "database": "shop", "schema": null, "mode": "Manual" },
        "table": { "schema": "public", "table": "orders", "page": 1, "query": { "orderBy": "", "filters": [], "where": "total > 0" } },
        "file": null, "collapsed": false, "map": null, "charts": [{"index":0,"kind":"Bar","x":null,"y":"total","visible":true}]
    });
    let tab: TabSnapshot = serde_json::from_value(value.clone()).unwrap();
    assert_eq!((tab.text.as_deref(), tab.console.mode), (Some("select * from orders"), TxnMode::Manual));
    assert_eq!(tab.table.as_ref().map(|t| (t.page, t.query.r#where.as_str())), Some((1, "total > 0")));
    assert_eq!(serde_json::to_value(&tab).unwrap(), value);

    let plain = json!({
        "id": TAB, "title": "Untitled-1.sql", "text": "",
        "console": { "connectionId": null, "database": null, "schema": null, "mode": "AutoCommit" }, "table": null, "file": null,
        "collapsed": true, "map": null, "charts": []
    });
    let tab: TabSnapshot = serde_json::from_value(plain.clone()).unwrap();
    assert_eq!(serde_json::to_value(&tab).unwrap(), plain);
    assert_eq!(tab.table, None);
}

fn file_tab(file: serde_json::Value) -> serde_json::Value {
    json!({
        "id": TAB, "title": "report.sql", "text": "select 1;\n",
        "console": { "connectionId": CONN, "database": "shop", "schema": null, "mode": "AutoCommit" }, "table": null,
        "file": file
    })
}

fn binding_json() -> serde_json::Value {
    json!({ "path": "/Users/a/report.sql", "stamp": "11:4a5e", "format": { "bom": true, "crlf": false } })
}

#[test]
fn a_tab_saved_before_files_existed_loads_as_scratch() {
    let mut old = file_tab(json!(null));
    assert_eq!(serde_json::from_value::<TabSnapshot>(old.clone()).unwrap().file, None);
    old.as_object_mut().unwrap().remove("file");
    let tab: TabSnapshot = serde_json::from_value(old).unwrap();
    assert_eq!((tab.title.as_str(), tab.text.as_deref(), tab.file), ("report.sql", Some("select 1;\n"), None));
}

#[test]
fn a_file_tab_round_trips() {
    let value = file_tab(json!({ "binding": binding_json(), "dirty": true }));
    let tab: TabSnapshot = serde_json::from_value(value.clone()).unwrap();
    let binding = FileBinding {
        path: "/Users/a/report.sql".into(),
        stamp: FileStamp("11:4a5e".into()),
        format: FileFormat { bom: true, crlf: false },
    };
    assert_eq!(tab.file, Some(FileSnapshot { binding, dirty: true }));
    let mut written = value;
    written["collapsed"] = json!(false);
    written["map"] = json!(null);
    written["charts"] = json!([]);
    assert_eq!(serde_json::to_value(&tab).unwrap(), written);
}

#[test]
fn a_tab_saved_before_collapse_loads_expanded_and_a_collapsed_tab_round_trips() {
    assert!(!serde_json::from_value::<TabSnapshot>(file_tab(json!(null))).unwrap().collapsed);
    let mut value = file_tab(json!(null));
    value["collapsed"] = json!(true);
    value["map"] = json!(null);
    value["charts"] = json!([]);
    let tab: TabSnapshot = serde_json::from_value(value.clone()).unwrap();
    assert!(tab.collapsed);
    assert_eq!(serde_json::to_value(&tab).unwrap(), value);
}

#[test]
fn unreadable_chart_settings_keep_the_sql() {
    let mut value = file_tab(json!(null));
    value["charts"] = json!([{"kind":"Future"}]);
    let tab: TabSnapshot = serde_json::from_value(value).unwrap();
    assert_eq!(tab.text.as_deref(), Some("select 1;\n"));
    assert!(tab.charts.is_empty());
}

#[test]
fn a_file_binding_this_build_cannot_read_drops_to_scratch_and_keeps_the_tab() {
    for file in [json!({ "binding": { "path": 3 } }), json!("x")] {
        let tab: TabSnapshot = serde_json::from_value(file_tab(file.clone())).unwrap();
        assert_eq!(
            (tab.title.as_str(), tab.text.as_deref(), tab.file),
            ("report.sql", Some("select 1;\n"), None),
            "{file}"
        );
    }
    let good = file_tab(json!({ "binding": binding_json(), "dirty": false }));
    let mut bad = file_tab(json!("x"));
    bad["id"] = json!(CONN);
    let workspace: Workspace = serde_json::from_value(
        json!({ "tabs": [bad, good], "active": TAB, "layout": serde_json::to_value(Layout::default()).unwrap() }),
    )
    .unwrap();
    let files: Vec<_> = workspace.tabs.iter().map(|t| t.file.as_ref().map(|f| f.binding.path.as_str())).collect();
    assert_eq!(files, vec![None, Some("/Users/a/report.sql")]);
}

#[test]
fn a_file_binding_with_fields_from_a_later_build_still_loads() {
    let mut binding = binding_json();
    binding["format"]["encoding"] = json!("utf-16");
    let tab: TabSnapshot =
        serde_json::from_value(file_tab(json!({ "binding": binding, "dirty": false, "watched": true }))).unwrap();
    let file = tab.file.expect("the binding survives fields this build does not know");
    assert_eq!((file.binding.format, file.dirty), (FileFormat { bom: true, crlf: false }, false));
}

fn map_tab(map: serde_json::Value) -> serde_json::Value {
    let mut tab = file_tab(json!(null));
    tab["title"] = json!("Schema map");
    tab["text"] = json!("");
    tab["console"]["schema"] = json!("sales");
    tab["map"] = map;
    tab
}

#[test]
fn a_map_cell_round_trips() {
    let mut value = map_tab(json!({ "columns": "Keys" }));
    value["charts"] = json!([]);
    value["collapsed"] = json!(false);
    let tab: TabSnapshot = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(tab.map, Some(MapCell { columns: MapColumns::Keys }));
    assert_eq!(serde_json::to_value(&tab).unwrap(), value);
}

#[test]
fn a_tab_saved_before_map_cells_or_with_a_null_map_loads_as_a_query_cell() {
    assert_eq!(serde_json::from_value::<TabSnapshot>(file_tab(json!(null))).unwrap().map, None);
    assert_eq!(serde_json::from_value::<TabSnapshot>(map_tab(json!(null))).unwrap().map, None);
}

#[test]
fn a_map_this_build_cannot_read_stays_a_map_with_the_defaults() {
    for map in [json!({ "columns": "Grid" }), json!("x"), json!(7), json!({})] {
        let tab: TabSnapshot = serde_json::from_value(map_tab(map.clone())).unwrap();
        assert_eq!(tab.map, Some(MapCell { columns: MapColumns::All }), "{map}");
    }
    let later: TabSnapshot =
        serde_json::from_value(map_tab(json!({ "columns": "Keys", "positions": { "orders": [1, 2] } }))).unwrap();
    assert_eq!(later.map, Some(MapCell { columns: MapColumns::Keys }), "fields a later build adds keep the columns");
}

/// Stable's `TabSnapshot` and `Workspace` from before file tabs. Update this copy only when a release changes
/// `Current`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StableTab {
    id: TabId,
    title: String,
    text: Option<String>,
    console: ConsoleConfigSnapshot,
    table: Option<TableSnapshot>,
}

#[derive(Deserialize)]
struct StableWorkspace {
    tabs: Vec<StableTab>,
    active: Option<TabId>,
    layout: Layout,
}

const NOTEBOOK: &str = "00000000-0000-0000-0000-000000000003";

fn notebook_json() -> serde_json::Value {
    json!({
        "id": NOTEBOOK, "title": "shop", "db": { "connectionId": CONN, "database": "shop" }, "cells": [TAB], "active": TAB,
        "shownAtMs": 1_700_000_000_000_u64, "params": [{ "name": ":region", "value": "EU" }, { "name": "@Since", "value": null }]
    })
}

#[test]
fn a_notebook_saved_before_params_loads_with_none() {
    let mut old = notebook_json();
    old.as_object_mut().unwrap().remove("params");
    let n: NotebookSnapshot = serde_json::from_value(old).unwrap();
    assert_eq!((n.cells.len(), n.params), (1, vec![]));
}

#[test]
fn a_param_this_build_cannot_read_drops_only_itself() {
    let mut value = notebook_json();
    value["params"] = json!([
        { "name": ":a", "value": "1" },
        { "name": ":b", "value": 7 },
        "x",
        { "name": ":a", "value": "again" },
        { "name": ":c", "value": null, "default": "later" }
    ]);
    let n: NotebookSnapshot = serde_json::from_value(value).unwrap();
    assert_eq!(
        n.params,
        [ParamValue { name: ":a".into(), value: Some("1".into()) }, ParamValue { name: ":c".into(), value: None }]
    );
}

#[test]
fn a_notebook_saved_before_shown_at_ms_or_file_loads_as_never_shown_with_no_file() {
    let mut old = notebook_json();
    old.as_object_mut().unwrap().retain(|k, _| k != "shownAtMs" && k != "file");
    let n: NotebookSnapshot = serde_json::from_value(old).unwrap();
    assert_eq!((n.title.as_str(), n.cells.len(), n.shown_at_ms, n.file), ("shop", 1, 0, None));
}

fn notebook_file_json() -> serde_json::Value {
    json!({
        "binding": binding_json(), "dirty": true, "plain": false,
        "unknown": { "header": [{ "key": "theme", "value": "dark" }], "cells": { TAB: [{ "key": "chart", "value": "bar" }] } }
    })
}

#[test]
fn a_notebook_file_round_trips_with_the_keys_this_build_does_not_read() {
    let mut value = notebook_json();
    value["file"] = notebook_file_json();
    let n: NotebookSnapshot = serde_json::from_value(value.clone()).unwrap();
    let file = n.file.clone().expect("the file binding loads");
    let pair = |key: &str, value: &str| MetaPair { key: key.into(), value: value.into() };
    assert_eq!((file.binding.path.as_str(), file.dirty, file.plain), ("/Users/a/report.sql", true, false));
    assert_eq!(
        file.unknown,
        UnknownKeys {
            header: vec![pair("theme", "dark")],
            cells: HashMap::from([(TabId(uuid(TAB)), vec![pair("chart", "bar")])])
        }
    );
    assert_eq!(serde_json::to_value(&n).unwrap(), value);
}

#[test]
fn a_notebook_file_this_build_cannot_read_drops_the_binding_and_keeps_the_notebook() {
    for file in [json!({ "binding": { "path": 3 } }), json!("x"), json!({ "binding": binding_json(), "dirty": false })]
    {
        let mut value = notebook_json();
        value["file"] = file.clone();
        let n: NotebookSnapshot = serde_json::from_value(value).unwrap();
        assert_eq!((n.title.as_str(), n.cells.len(), n.file), ("shop", 1, None), "{file}");
    }
    let mut later = notebook_file_json();
    later["watched"] = json!(true);
    let mut value = notebook_json();
    value["file"] = later;
    let n: NotebookSnapshot = serde_json::from_value(value).unwrap();
    assert!(n.file.is_some(), "fields a later build adds do not drop the binding");
}

/// The `NotebookSnapshot` reader of the build before notebook files. Update this copy only when a release changes
/// the reader.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BeforeFilesNotebook {
    id: NotebookId,
    cells: Vec<TabId>,
    #[serde(default)]
    shown_at_ms: u64,
}

#[test]
fn the_build_before_notebook_files_opens_a_file_notebooks_cells() {
    let mut value = notebook_json();
    value["file"] = notebook_file_json();
    let n: NotebookSnapshot = serde_json::from_value(value).unwrap();
    let before: BeforeFilesNotebook = serde_json::from_value(serde_json::to_value(&n).unwrap()).unwrap();
    assert_eq!(
        (before.id, before.cells, before.shown_at_ms),
        (NotebookId(uuid(NOTEBOOK)), vec![TabId(uuid(TAB))], 1_700_000_000_000)
    );
}

fn workspace_json(notebooks: serde_json::Value, shown: serde_json::Value) -> serde_json::Value {
    let tab = file_tab(json!({ "binding": binding_json(), "dirty": false }));
    json!({ "tabs": [tab], "active": TAB, "layout": serde_json::to_value(Layout::default()).unwrap(), "notebooks": notebooks, "shown": shown })
}

#[test]
fn a_workspace_saved_before_notebooks_loads_with_none() {
    let mut old = workspace_json(json!([]), json!(null));
    old.as_object_mut().unwrap().retain(|k, _| k != "notebooks" && k != "shown");
    let w: Workspace = serde_json::from_value(old).unwrap();
    assert_eq!((w.tabs.len(), w.active, w.notebooks.len(), w.shown), (1, Some(TabId(uuid(TAB))), 0, None));
}

#[test]
fn notebooks_round_trip_through_the_saved_workspace() {
    let w: Workspace = serde_json::from_value(workspace_json(json!([notebook_json()]), json!(NOTEBOOK))).unwrap();
    let notebook = NotebookSnapshot {
        id: NotebookId(uuid(NOTEBOOK)),
        title: "shop".into(),
        db: Some(DatabaseRef { connection_id: ConnectionId(uuid(CONN)), database: "shop".into() }),
        cells: vec![TabId(uuid(TAB))],
        active: Some(TabId(uuid(TAB))),
        shown_at_ms: 1_700_000_000_000,
        params: vec![
            ParamValue { name: ":region".into(), value: Some("EU".into()) },
            ParamValue { name: "@Since".into(), value: None },
        ],
        file: None,
    };
    assert_eq!((&w.notebooks, w.shown), (&vec![notebook], Some(NotebookId(uuid(NOTEBOOK)))));
    let again: Workspace = serde_json::from_value(serde_json::to_value(&w).unwrap()).unwrap();
    assert_eq!((again.notebooks, again.shown), (w.notebooks, w.shown));
}

#[test]
fn a_notebook_or_shown_this_build_cannot_read_is_dropped_and_the_cells_stay() {
    let later = json!({ "id": "00000000-0000-0000-0000-000000000004", "title": "file", "db": { "path": "/q/a.sql" }, "cells": [TAB], "active": null });
    let w: Workspace =
        serde_json::from_value(workspace_json(json!([later, notebook_json(), 7]), json!({ "kind": "File" }))).unwrap();
    assert_eq!(w.notebooks.iter().map(|n| n.id).collect::<Vec<_>>(), [NotebookId(uuid(NOTEBOOK))]);
    assert_eq!((w.tabs.len(), w.shown), (1, None));
}

#[test]
fn the_previous_stable_build_loads_a_workspace_this_build_wrote() {
    let tab: TabSnapshot = serde_json::from_value(file_tab(json!(null))).unwrap();
    let mut notebook = notebook_json();
    notebook["file"] = notebook_file_json();
    let notebooks = vec![serde_json::from_value(notebook).unwrap()];
    let workspace = Workspace {
        tabs: vec![tab],
        active: Some(TabId(uuid(TAB))),
        notebooks,
        shown: Some(NotebookId(uuid(NOTEBOOK))),
        ..Workspace::default()
    };
    let stable: StableWorkspace = serde_json::from_value(serde_json::to_value(&workspace).unwrap()).unwrap();
    let tab = &stable.tabs[0];
    assert_eq!(
        (tab.id, tab.title.as_str(), tab.text.as_deref()),
        (TabId(uuid(TAB)), "report.sql", Some("select 1;\n"))
    );
    assert_eq!((tab.console.connection_id, &tab.table), (Some(ConnectionId(uuid(CONN))), &None));
    assert_eq!((stable.active, stable.layout.sidebar), (Some(TabId(uuid(TAB))), true));
}

#[test]
fn the_previous_stable_build_opens_a_map_cell_as_an_empty_query_cell() {
    let tab: TabSnapshot = serde_json::from_value(map_tab(json!({ "columns": "Keys" }))).unwrap();
    let workspace = Workspace { tabs: vec![tab], active: Some(TabId(uuid(TAB))), ..Workspace::default() };
    let stable: StableWorkspace = serde_json::from_value(serde_json::to_value(&workspace).unwrap()).unwrap();
    let tab = &stable.tabs[0];
    assert_eq!((tab.id, tab.title.as_str(), tab.text.as_deref()), (TabId(uuid(TAB)), "Schema map", Some("")));
    assert_eq!((tab.console.schema.as_deref(), &tab.table), (Some("sales"), &None));
}

#[test]
fn file_errors_are_tagged_by_kind_with_camel_case_fields() {
    assert_eq!(
        serde_json::to_value(FileReadError::TooLarge { bytes: 5, limit: 4 }).unwrap(),
        json!({ "kind": "TooLarge", "bytes": 5, "limit": 4 })
    );
    assert_eq!(
        serde_json::to_value(FileReadError::NotUtf8 { offset: 3 }).unwrap(),
        json!({ "kind": "NotUtf8", "offset": 3 })
    );
    let changed = FileWriteError::Changed { disk: FileStamp("1:ab".into()) };
    assert_eq!(serde_json::to_value(changed).unwrap(), json!({ "kind": "Changed", "disk": "1:ab" }));
    assert_eq!(serde_json::to_value(FileWriteError::NotFound).unwrap(), json!({ "kind": "NotFound" }));
    let taken = FileWriteError::OpenInAnotherNotebook { path: "/a.sql".into() };
    assert_eq!(serde_json::to_value(taken).unwrap(), json!({ "kind": "OpenInAnotherNotebook", "path": "/a.sql" }));
}

#[test]
fn save_targets_deserialize_from_the_wire() {
    let bound: SaveTarget =
        serde_json::from_value(json!({ "kind": "Bound", "binding": binding_json(), "overwrite": null })).unwrap();
    assert!(
        matches!(&bound, SaveTarget::Bound { binding, overwrite: None } if binding.path == "/Users/a/report.sql" && binding.format.bom),
        "{bound:?}"
    );
    let consent: SaveTarget =
        serde_json::from_value(json!({ "kind": "Bound", "binding": binding_json(), "overwrite": "2:cd" })).unwrap();
    assert!(
        matches!(&consent, SaveTarget::Bound { overwrite: Some(FileStamp(disk)), .. } if disk == "2:cd"),
        "{consent:?}"
    );
    let new: SaveTarget =
        serde_json::from_value(json!({ "kind": "New", "path": "/a.sql", "format": null, "taken": ["/b.sql"] }))
            .unwrap();
    assert!(
        matches!(&new, SaveTarget::New { path, format: None, taken } if path == "/a.sql" && taken == &["/b.sql"]),
        "{new:?}"
    );
}

#[test]
fn settings_saved_before_theme_existed_load_with_default_themes() {
    let s: Settings = serde_json::from_value(json!({
        "maxRows": 10, "maxResultBytes": 20, "tablePageSize": 30, "stopOnError": false
    }))
    .unwrap();
    assert_eq!((s.max_rows, s.table_page_size, s.stop_on_error, s.color_scheme), (10, 30, false, ColorScheme::System));
    assert_eq!((s.light_theme.as_str(), s.dark_theme.as_str(), s.custom_themes.len()), ("l1-light", "l1-dark", 0));
    assert_eq!(
        (s.interface_font, s.code_font, s.density, s.panel_motion_ms),
        (
            FontSetting { family: "Inter".into(), size: 13 },
            FontSetting { family: "JetBrains Mono".into(), size: 13 },
            Density::Standard,
            150
        )
    );
    assert!(!s.tint_connections);
    assert_eq!((s.reduce_motion, Settings::default().reduce_motion), (ReduceMotion::System, ReduceMotion::System));
    assert_eq!(s.assistant_access, AssistantAccess::SchemaOnly);
    assert_eq!(Settings::default().assistant_access, AssistantAccess::SchemaOnly);
    let full = Settings { assistant_access: AssistantAccess::Full, ..Settings::default() };
    let round: Settings = serde_json::from_value(serde_json::to_value(full).unwrap()).unwrap();
    assert_eq!(round.assistant_access, AssistantAccess::Full);
}

#[test]
fn settings_round_trip_appearance_fields() {
    let s = Settings {
        interface_font: FontSetting { family: "System".into(), size: 15 },
        code_font: FontSetting { family: "Menlo".into(), size: 11 },
        density: Density::Compact,
        panel_motion_ms: 0,
        reduce_motion: ReduceMotion::On,
        tint_connections: true,
        ..Settings::default()
    };
    let value = serde_json::to_value(&s).unwrap();
    assert_eq!(value["interfaceFont"], json!({ "family": "System", "size": 15 }));
    assert_eq!((value["density"].clone(), value["panelMotionMs"].clone()), (json!("Compact"), json!(0)));
    assert_eq!((value["reduceMotion"].clone(), value["tintConnections"].clone()), (json!("On"), json!(true)));
    let round: Settings = serde_json::from_value(value).unwrap();
    assert_eq!(
        (round.code_font, round.density, round.panel_motion_ms),
        (FontSetting { family: "Menlo".into(), size: 11 }, Density::Compact, 0)
    );
    assert_eq!(round.reduce_motion, ReduceMotion::On);
    assert!(round.tint_connections);
    let off: Settings = serde_json::from_value(json!({
        "maxRows": 10, "maxResultBytes": 20, "tablePageSize": 30, "stopOnError": false, "reduceMotion": "Off"
    }))
    .unwrap();
    assert_eq!(off.reduce_motion, ReduceMotion::Off);
}

#[test]
fn settings_saved_with_the_old_theme_key_keep_their_scheme() {
    let s: Settings = serde_json::from_value(json!({
        "maxRows": 10, "maxResultBytes": 20, "tablePageSize": 30, "stopOnError": false, "theme": "Dark"
    }))
    .unwrap();
    assert_eq!(
        (s.color_scheme, s.light_theme.as_str(), s.dark_theme.as_str()),
        (ColorScheme::Dark, "l1-light", "l1-dark")
    );
}

#[test]
fn settings_round_trip_custom_themes() {
    let variant = |id: &str, name: &str, appearance, background: &str| CustomThemeVariant {
        id: id.into(),
        name: name.into(),
        appearance,
        colors: BTreeMap::from([("background".into(), background.into()), ("accent".into(), "#e0a040".into())]),
    };
    let custom = CustomTheme {
        id: "custom-1".into(),
        name: "Dusk".into(),
        variants: vec![
            variant("custom-1-0", "Dusk Day", Appearance::Light, "#fafafa"),
            variant("custom-1-1", "Dusk Night", Appearance::Dark, "#101018"),
        ],
    };
    let s = Settings {
        color_scheme: ColorScheme::Light,
        dark_theme: "custom-1-1".into(),
        custom_themes: vec![custom.clone()],
        ..Settings::default()
    };
    let value = serde_json::to_value(&s).unwrap();
    assert_eq!(value["customThemes"][0]["name"], json!("Dusk"));
    assert_eq!(
        value["customThemes"][0]["variants"][1],
        json!({
            "id": "custom-1-1", "name": "Dusk Night", "appearance": "dark", "colors": { "accent": "#e0a040", "background": "#101018" }
        })
    );
    assert_eq!(value["colorScheme"], json!("Light"));
    let round: Settings = serde_json::from_value(value).unwrap();
    assert_eq!(
        (round.color_scheme, round.dark_theme.as_str(), round.custom_themes),
        (ColorScheme::Light, "custom-1-1", vec![custom])
    );
}

#[test]
fn run_request_tags_are_camel_case() {
    let req: RunRequest = serde_json::from_value(json!({
        "kind": "tablePage", "schema": "public", "table": "orders", "page": 2
    }))
    .unwrap();
    assert!(matches!(req, RunRequest::TablePage { page: 2, .. }));

    let target: RunTarget = serde_json::from_value(json!({ "kind": "cursor", "offset": 7 })).unwrap();
    assert!(matches!(target, RunTarget::Cursor { offset: DocOffset(7) }));
}

#[test]
fn nested_connect_error_keeps_its_own_tag() {
    let err = RunError::Connect { error: ConnectError::MissingPassword };
    assert_eq!(
        serde_json::to_value(err).unwrap(),
        json!({ "kind": "Connect", "error": { "kind": "MissingPassword" } })
    );
}

#[test]
fn ssh_errors_keep_their_own_tag_inside_a_connect_error() {
    let unknown = SshError::HostKeyUnknown {
        host: "bastion".into(),
        port: 22,
        algorithm: "ssh-ed25519".into(),
        fingerprint: "SHA256:x".into(),
        trust: HostKeyId(3),
    };
    assert_eq!(
        serde_json::to_value(RunError::Connect { error: ConnectError::Ssh { error: unknown } }).unwrap(),
        json!({ "kind": "Connect", "error": { "kind": "Ssh", "error": { "kind": "HostKeyUnknown", "host": "bastion", "port": 22, "algorithm": "ssh-ed25519", "fingerprint": "SHA256:x", "trust": 3 } } })
    );
    let changed = SshError::HostKeyChanged {
        host: "b".into(),
        port: 2222,
        algorithm: "ssh-rsa".into(),
        fingerprint: "SHA256:y".into(),
        known_at: "/k:4".into(),
    };
    assert_eq!(serde_json::to_value(changed).unwrap()["knownAt"], "/k:4");
}

#[test]
fn layout_saved_before_panel_widths_existed_still_loads() {
    let tab: TabSnapshot = serde_json::from_value(json!({
            "kind": "Table", "id": "00000000-0000-0000-0000-000000000001", "connectionId": "00000000-0000-0000-0000-000000000002",
            "schema": "public", "table": "orders", "page": 3, "query": { "sort": [{ "column": "total", "desc": true }], "where": "x" }
        }))
        .unwrap();
    let kept = TableQuery { r#where: "x".into(), ..Default::default() };
    assert_eq!(tab.table.map(|t| (t.page, t.query)), Some((3, kept)), "an old query shape keeps what still fits");

    let layout: Layout = serde_json::from_value(json!({
        "sidebar": false, "results": false, "rightPanel": "History", "resultsHeight": 280
    }))
    .unwrap();
    assert!(!layout.sidebar);
    assert!(!layout.results);
    assert_eq!(layout.right_panel, Some(RightPanel::Assistant), "a removed panel opens the assistant");
    let schema: Layout = serde_json::from_value(
        json!({ "sidebar": true, "results": true, "rightPanel": "Schema", "resultsHeight": 280 }),
    )
    .unwrap();
    assert_eq!(schema.right_panel, Some(RightPanel::Assistant));
    assert_eq!(layout.results_height, 280);
    assert_eq!(layout.sidebar_width, 280);
    assert_eq!(layout.sidebar_split, 50);
    assert_eq!(layout.right_panel_width, 341);
}

const CHAT: &str = "00000000-0000-0000-0000-000000000003";

#[test]
fn layout_saved_before_the_assistant_chat_existed_loads_with_none() {
    let saved = json!({ "sidebar": true, "results": true, "rightPanel": "Assistant", "resultsHeight": 320, "sidebarWidth": 256, "rightPanelWidth": 341 });
    let layout: Layout = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(layout.assistant_chat, None);
    let mut with_chat = saved;
    with_chat["assistantChat"] = json!(CHAT);
    let layout: Layout = serde_json::from_value(with_chat).unwrap();
    assert_eq!(layout.assistant_chat, Some(ChatId(uuid(CHAT))));
}

fn claude(enabled: bool, display_name: &str, binary_path: &str, config_dir: &str, launch_args: &str) -> ProviderConfig {
    ProviderConfig {
        provider: ProviderKind::Claude,
        enabled,
        display_name: display_name.into(),
        binary_path: binary_path.into(),
        config_dir: config_dir.into(),
        launch_args: launch_args.into(),
    }
}

#[test]
fn settings_saved_before_providers_existed_load_the_claude_default() {
    let s: Settings = serde_json::from_value(json!({
        "maxRows": 10, "maxResultBytes": 20, "tablePageSize": 30, "stopOnError": false
    }))
    .unwrap();
    assert_eq!(s.providers, vec![claude(true, "Claude", "", "", "")]);
    assert_eq!(s.provider_health_check_secs, 300);
}

#[test]
fn a_duplicate_provider_is_dropped_and_the_first_kept() {
    let first = json!({ "provider": "Claude", "enabled": false, "displayName": "Work", "binaryPath": "~/bin/claude", "configDir": "~/.claude-work", "launchArgs": "--debug" });
    let s: Settings = serde_json::from_value(json!({
            "maxRows": 10, "maxResultBytes": 20, "tablePageSize": 30, "stopOnError": false, "providerHealthCheckSecs": 0,
            "providers": [first, { "provider": "Claude", "enabled": true, "displayName": "Second", "binaryPath": "", "configDir": "", "launchArgs": "" }]
        }))
        .unwrap();
    assert_eq!(s.providers, vec![claude(false, "Work", "~/bin/claude", "~/.claude-work", "--debug")]);
    assert_eq!(s.provider_health_check_secs, 0);
    let value = serde_json::to_value(&s).unwrap();
    assert_eq!((value["providers"].clone(), value["providerHealthCheckSecs"].clone()), (json!([first]), json!(0)));
}

#[test]
fn a_provider_config_saved_without_launch_args_loads_with_an_empty_string() {
    let config: ProviderConfig =
            serde_json::from_value(json!({ "provider": "Claude", "enabled": false, "displayName": "Claude", "binaryPath": "/opt/claude", "configDir": "" })).unwrap();
    assert_eq!(config, claude(false, "Claude", "/opt/claude", "", ""));
    let err = serde_json::from_value::<ProviderConfig>(json!({ "enabled": true })).unwrap_err();
    assert_eq!(err.to_string(), "missing field `provider`");
}

#[test]
fn provider_changed_keeps_its_own_tag() {
    let state = ProviderState {
        provider: ProviderKind::Claude,
        rev: 4,
        info: ProviderInfo {
            default_name: "Claude".into(),
            default_binary: "claude".into(),
            config_env: "CLAUDE_CONFIG_DIR".into(),
            config_dir_default: "~/.claude".into(),
            sign_in_command: "claude auth login".into(),
            owned_flags: vec!["--verbose".into()],
        },
        ignored_flags: vec!["--verbose".into()],
        checking: true,
        checked_at_ms: Some(1700),
        outcome: Some(ProbeOutcome::SignedOut { version: "2.1.301".into() }),
    };
    assert_eq!(
        serde_json::to_value(AppEvent::ProviderChanged(state)).unwrap(),
        json!({
            "kind": "ProviderChanged", "provider": "Claude", "rev": 4,
            "info": {
                "defaultName": "Claude", "defaultBinary": "claude", "configEnv": "CLAUDE_CONFIG_DIR",
                "configDirDefault": "~/.claude", "signInCommand": "claude auth login", "ownedFlags": ["--verbose"]
            },
            "ignoredFlags": ["--verbose"],
            "checking": true, "checkedAtMs": 1700, "outcome": { "kind": "SignedOut", "version": "2.1.301" }
        })
    );
}

#[test]
fn update_changed_keeps_its_own_tag() {
    let state = |status| UpdateState {
        rev: 3,
        track: UpdateTrack::Nightly,
        current_version: "0.1.1-nightly.20261023.5".into(),
        status,
        checked_at_ms: Some(1700),
    };
    assert_eq!(
        serde_json::to_value(AppEvent::UpdateChanged(state(UpdateStatus::Downloading {
            version: "0.1.0".into(),
            downgrade: true,
            percent: Some(40),
            changes: vec![ReleaseChanges {
                version: "0.1.0".into(),
                items: vec![ChangeItem { title: "fix(ui): x".into(), author: None, pr: Some(7) }]
            }],
        })))
        .unwrap(),
        json!({
            "kind": "UpdateChanged", "rev": 3, "track": "Nightly", "currentVersion": "0.1.1-nightly.20261023.5", "checkedAtMs": 1700,
            "status": {
                "kind": "Downloading", "version": "0.1.0", "downgrade": true, "percent": 40,
                "changes": [{ "version": "0.1.0", "items": [{ "title": "fix(ui): x", "author": null, "pr": 7 }] }]
            }
        })
    );
    assert_eq!(
        serde_json::to_value(state(UpdateStatus::Failed {
            failure: UpdateFailure::Other { message: "disk full".into() }
        }))
        .unwrap()["status"],
        json!({ "kind": "Failed", "failure": { "kind": "Other", "message": "disk full" } })
    );
}

#[test]
fn a_restart_impact_round_trips_as_the_acceptance() {
    let tab = TabId(Uuid::from_u128(1));
    let impact = RestartImpact {
        running: vec![tab],
        transactions: vec![OpenTxn { tab_id: tab, has_writes: true }],
        chats: vec![ChatId(Uuid::from_u128(2))],
    };
    let value = serde_json::to_value(&impact).unwrap();
    assert_eq!(value["transactions"], json!([{ "tabId": "00000000-0000-0000-0000-000000000001", "hasWrites": true }]));
    assert_eq!(serde_json::from_value::<RestartImpact>(value).unwrap(), impact);
}

#[test]
fn a_tool_entry_awaiting_approval_round_trips() {
    let value = json!({
        "kind": "Tool", "call": "toolu_01",
        "tool": { "kind": "RunQuery", "sql": "select pg_sleep(1)", "purpose": "wait", "relations": [] },
        "status": { "kind": "AwaitingApproval", "approval": 7, "reason": { "kind": "Unvetted", "functions": ["pg_sleep"] } }
    });
    let entry: Entry = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(
        entry,
        Entry::Tool {
            call: ToolCallId("toolu_01".into()),
            tool: ToolUse::RunQuery { sql: "select pg_sleep(1)".into(), purpose: "wait".into(), relations: vec![] },
            status: ToolStatus::AwaitingApproval {
                approval: ApprovalId(7),
                reason: ApprovalReason::Unvetted { functions: vec!["pg_sleep".into()] }
            },
        }
    );
    assert_eq!(serde_json::to_value(&entry).unwrap(), value);
}
