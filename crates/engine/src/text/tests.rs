use super::*;
fn script_outline(text: &str, cursor: DocOffset) -> ScriptOutline {
    super::script_outline(text, cursor, DatabaseKind::Postgres)
}

fn r(from: u32, to: u32) -> DocRange {
    DocRange { from: DocOffset(from), to: DocOffset(to) }
}

#[test]
fn tsql_format_edit_keeps_dml_cursor_and_selection_scope_with_utf16_offsets() {
    let text = "-- 😀\nSELECT  1;\nGO -- boundary\ninsert dbo.t(id) select id from s; update dbo.t set n=@n where id=1;\nGO\nDELETE FROM t WHERE id=2;\n";
    let map = OffsetMap::new(text);
    let start = text.find("insert").unwrap();
    let end = text.find(";\nGO\n").unwrap() + 1;
    let expected = "INSERT dbo.t(id)\nSELECT id\nFROM s;\nUPDATE dbo.t\nSET n = @n\nWHERE id = 1;";
    for target in [cursor_at(text, "set"), RunTarget::Selection { from: map.to_utf16(start), to: map.to_utf16(end) }] {
        let edit = format_edit(text, target, DatabaseKind::SqlServer).unwrap();
        assert_eq!(edit.from, map.to_utf16(start));
        assert_eq!(edit.to, map.to_utf16(end));
        assert_eq!(edit.insert, expected);
    }
    let selection = RunTarget::Selection { from: map.to_utf16(start), to: map.to_utf16(text.trim_end().len()) };
    let edit = format_edit(text, selection, DatabaseKind::SqlServer).unwrap();
    assert_eq!(edit.from, map.to_utf16(start));
    assert_eq!(edit.insert, format!("{expected}\nGO\nDELETE FROM t\nWHERE id = 2;"));
    let edit = format_edit(text, RunTarget::All, DatabaseKind::SqlServer).unwrap();
    assert_eq!(edit.insert, format!("-- 😀\nSELECT 1;\nGO -- boundary\n{expected}\nGO\nDELETE FROM t\nWHERE id = 2;"));
    let fragment = RunTarget::Selection { from: map.to_utf16(start + 3), to: map.to_utf16(start + 8) };
    let edit = format_edit(text, fragment, DatabaseKind::SqlServer).unwrap();
    assert_eq!((edit.from, edit.to, edit.insert.as_str()), (map.to_utf16(start), map.to_utf16(end), expected));
    let unsupported = "UPDATE t SET n=1; EXEC dbo.p";
    assert!(matches!(
        format_edit(unsupported, cursor_at(unsupported, "UPDATE"), DatabaseKind::SqlServer),
        Err(FormatError::Unsupported)
    ));
    let go_line = "SELECT a, go FROM t";
    assert!(matches!(format_edit(go_line, RunTarget::All, DatabaseKind::SqlServer), Err(FormatError::Unsafe)));
}

/// The document after the edit `format_edit` returns for a selection of `needle`.
fn tsql_format_selected(text: &str, needle: &str) -> Result<String, FormatError> {
    let map = OffsetMap::new(text);
    let from = text.find(needle).unwrap();
    let target = RunTarget::Selection { from: map.to_utf16(from), to: map.to_utf16(from + needle.len()) };
    let edit = format_edit(text, target, DatabaseKind::SqlServer)?;
    Ok(format!("{}{}{}", &text[..map.to_byte(edit.from)], edit.insert, &text[map.to_byte(edit.to)..]))
}

#[test]
fn a_tsql_selection_inside_a_string_comment_or_name_formats_the_batch_around_it() {
    let inner = "select   1   from   t";
    for text in [
        "select 'x' as a, 'select   1   from   t' as b",
        "select a /* select   1   from   t */ from t",
        "select a -- select   1   from   t\nfrom t",
        "select [select   1   from   t] from t",
    ] {
        let all = format_edit(text, RunTarget::All, DatabaseKind::SqlServer).unwrap().insert;
        assert!(all.contains(inner), "{all:?}");
        assert_eq!(tsql_format_selected(text, inner).as_ref(), Ok(&all), "{text:?}");
    }
}

#[test]
fn a_tsql_selection_formats_every_batch_it_touches_and_no_other() {
    let text = "select  1 from a\nGO\nselect  2 from b\nGO\nselect  3 from c\n";
    assert_eq!(
        tsql_format_selected(text, "from a\nGO\nselect").as_deref(),
        Ok("SELECT 1\nFROM a\nGO\nSELECT 2\nFROM b\nGO\nselect  3 from c\n")
    );
    assert!(matches!(tsql_format_selected(text, "\nGO\n"), Err(FormatError::NothingToFormat)));
}

#[test]
fn a_tsql_batch_on_one_line_takes_the_documents_crlf_line_breaks() {
    let text = "select 1\r\nGO\r\nselect  a from t";
    let edit = format_edit(text, cursor_at(text, "a from"), DatabaseKind::SqlServer).unwrap();
    assert_eq!(edit.insert, "SELECT a\r\nFROM t");
}

#[test]
fn a_name_is_quoted_only_where_the_bare_word_would_read_differently() {
    let pg = |name| quote_if_needed(DatabaseKind::Postgres, name);
    assert_eq!(
        ["orders", "order$1", "Line Items", "a\"b", "order", "Orders", "left", "int", "café"].map(pg),
        ["orders", "order$1", "\"Line Items\"", "\"a\"\"b\"", "\"order\"", "\"Orders\"", "\"left\"", "int", "\"café\""]
    );
    let pg_call = |name| quote_function_if_needed(DatabaseKind::Postgres, name);
    assert_eq!(["answer", "MyFunc", "int", "left"].map(pg_call), ["answer", "\"MyFunc\"", "\"int\"", "left"]);
    let ms = |name| quote_if_needed(DatabaseKind::SqlServer, name);
    assert_eq!(
        ["Orders", "line items", "a]b", "order", "Order", "x#1", "9lives"].map(ms),
        ["Orders", "[line items]", "[a]]b]", "[order]", "[Order]", "x#1", "[9lives]"]
    );
}

#[test]
fn postgres_table_templates_keep_saved_browse_tabs_recognizable() {
    for (schema, table, expected) in [
        ("public", "orders", "SELECT * FROM public.orders"),
        ("_sales", "order$items", "SELECT * FROM _sales.order$items"),
        ("Sales", "line items", "SELECT * FROM \"Sales\".\"line items\""),
        ("public", "select", "SELECT * FROM public.\"select\""),
        ("current_schema", "a\"b", "SELECT * FROM \"current_schema\".\"a\"\"b\""),
    ] {
        let script = table_script(DatabaseKind::Postgres, schema, table);
        assert_eq!(script.text, expected);
        assert_eq!(script.accepted_texts, [expected.to_owned(), format!("{expected};")]);
    }
    let script = table_script(DatabaseKind::SqlServer, "dbo", "orders");
    assert_eq!(script.text, "SELECT * FROM [dbo].[orders]");
    assert_eq!(script.accepted_texts, ["SELECT * FROM [dbo].[orders]"]);
}

#[test]
fn script_outline_lists_every_statement_and_preselects_the_one_under_the_cursor() {
    let text = "select 1 as one;\nselect * from public.orders limit 3;\nselect 'third' as three;";
    assert_eq!(
        script_outline(text, DocOffset(30)),
        ScriptOutline {
            unit_kind: crate::model::ExecutionUnitKind::Statement,
            statements: vec![r(0, 15), r(17, 52), r(54, 77)],
            at_cursor: Some(1)
        }
    );
}

#[test]
fn script_outline_at_trailing_whitespace_picks_the_previous_statement() {
    let text = "select 1;   \n\nselect 2";
    assert_eq!(
        script_outline(text, DocOffset(11)),
        ScriptOutline {
            unit_kind: crate::model::ExecutionUnitKind::Statement,
            statements: vec![r(0, 8), r(14, 22)],
            at_cursor: Some(0)
        }
    );
}

#[test]
fn script_outline_splits_the_users_doc_at_its_blank_line() {
    let text = "SELECT * FROM public.addresses\nWHERE id > 5\nAND id < 10\nORDER BY id DESC\n\nselect * from public.categories";
    assert_eq!(
        script_outline(text, DocOffset(80)),
        ScriptOutline {
            unit_kind: crate::model::ExecutionUnitKind::Statement,
            statements: vec![r(0, 72), r(74, 105)],
            at_cursor: Some(1)
        }
    );
    assert_eq!(script_outline(text, DocOffset(35)).at_cursor, Some(0));
}

#[test]
fn script_outline_of_a_doc_without_statements_is_empty() {
    let none =
        ScriptOutline { unit_kind: crate::model::ExecutionUnitKind::Statement, statements: vec![], at_cursor: None };
    assert_eq!(script_outline("", DocOffset(0)), none);
    assert_eq!(script_outline("  -- nothing\n/* here */\n", DocOffset(5)), none);
}

#[test]
fn script_outline_ranges_and_cursor_are_utf16() {
    let text = "-- 😀é\nselect 1;\nselect 2;";
    assert_eq!(
        script_outline(text, DocOffset(18)),
        ScriptOutline {
            unit_kind: crate::model::ExecutionUnitKind::Statement,
            statements: vec![r(0, 15), r(17, 25)],
            at_cursor: Some(1)
        }
    );
}

#[test]
fn offsets_convert_the_same_in_any_order() {
    let text = "-- é\nselect '😀', 'ü';\nselect 2;";
    let map = OffsetMap::new(text);
    let bytes: Vec<usize> = text.char_indices().map(|(b, _)| b).chain([text.len()]).collect();
    for &b in bytes.iter().rev().chain(bytes.iter()).chain(bytes.iter().step_by(3).rev()) {
        let units = map.to_utf16(b);
        assert_eq!(units, OffsetMap::new(text).to_utf16(b), "to_utf16({b})");
        assert_eq!(map.to_byte(units), b, "to_byte({units:?})");
    }
    assert_eq!(map.to_byte(DocOffset(8)), OffsetMap::new(text).to_byte(DocOffset(8)));
}

#[test]
fn completion_context_reads_and_reports_utf16_offsets() {
    let text = "select '😀' as e, o.cu from orders o";
    let CompletionContext::Complete { from, qualifier, .. } =
        completion_context(text, DocOffset(22), DatabaseKind::Postgres)
    else {
        panic!("a column after o. completes");
    };
    assert_eq!(from, DocOffset(20));
    assert_eq!(qualifier, Some(crate::model::Qualifier::Relation { index: 0 }));
    assert_eq!(completion_context(text, DocOffset(10), DatabaseKind::Postgres), CompletionContext::None);
}

fn writes(text: &str, target: RunTarget, kind: DatabaseKind) -> Vec<&str> {
    let spans = pick(text, OffsetMap::new(text).target(target), kind).unwrap_or_default();
    spans.iter().map(|span| span.text(text)).filter(|sql| is_write(sql, kind)).collect()
}

fn cursor_at(text: &str, needle: &str) -> RunTarget {
    RunTarget::Cursor { offset: OffsetMap::new(text).to_utf16(text.find(needle).unwrap()) }
}

#[test]
fn only_the_postgres_statements_a_run_executes_that_write_count() {
    let pg = DatabaseKind::Postgres;
    assert_eq!(writes("select * from orders", RunTarget::All, pg), Vec::<&str>::new());
    assert_eq!(
        writes("update orders set n = 1 where id = 7", RunTarget::All, pg),
        ["update orders set n = 1 where id = 7"]
    );
    let script =
        "select 1;\nupdate orders set n = 1;\nselect 2;\ndelete from orders;\nwith x as (select 1) select * from x;";
    assert_eq!(writes(script, RunTarget::All, pg), ["update orders set n = 1", "delete from orders"]);
    assert_eq!(writes(script, cursor_at(script, "update"), pg), ["update orders set n = 1"]);
    assert_eq!(writes(script, cursor_at(script, "select 2"), pg), Vec::<&str>::new());
    let from = OffsetMap::new(script).to_utf16(script.find("select 2").unwrap());
    let to = OffsetMap::new(script).to_utf16(script.find("with").unwrap());
    assert_eq!(writes(script, RunTarget::Selection { from, to }, pg), ["delete from orders"]);
}

#[test]
fn only_the_sql_server_batches_a_run_executes_that_write_count() {
    let ms = DatabaseKind::SqlServer;
    assert_eq!(writes("SELECT * FROM dbo.orders", RunTarget::All, ms), Vec::<&str>::new());
    assert_eq!(writes("UPDATE dbo.orders SET n = 1", RunTarget::All, ms), ["UPDATE dbo.orders SET n = 1"]);
    let script = "SELECT 1\nGO\nUPDATE dbo.orders SET n = 1\nGO\nSELECT 2\nGO\nEXEC dbo.purge\nGO";
    assert_eq!(writes(script, RunTarget::All, ms), ["UPDATE dbo.orders SET n = 1", "EXEC dbo.purge"]);
    assert_eq!(writes(script, cursor_at(script, "UPDATE"), ms), ["UPDATE dbo.orders SET n = 1"]);
    assert_eq!(writes(script, cursor_at(script, "SELECT 2"), ms), Vec::<&str>::new());
    assert_eq!(
        writes("USE shop\nGO\nDELETE FROM dbo.orders", RunTarget::All, ms),
        Vec::<&str>::new(),
        "the run refuses USE, so it deletes nothing"
    );
}

#[test]
fn utf16_offsets_round_trip_past_emoji_and_cjk() {
    let text = "select '😀漢'; select x";
    let map = OffsetMap::new(text);
    let x = text.find("select x").unwrap();
    assert_eq!(map.to_utf16(x), DocOffset(14));
    assert_eq!(map.to_byte(DocOffset(14)), x);
    assert_eq!(map.to_byte(DocOffset(9)), 8, "inside the surrogate pair snaps to its start");
    assert_eq!(map.to_byte(DocOffset(999)), text.len());
    assert_eq!(map.to_utf16(999), DocOffset(text.encode_utf16().count() as u32));
}

#[test]
fn pg_position_is_one_based_chars_within_the_statement() {
    let text = "select 1;\nselect '😀', nope from t";
    let spans = crate::sql::split_statements(text);
    let map = OffsetMap::new(text);
    let stmt = spans[1].text(text);
    let nope_char = stmt[..stmt.find("nope").unwrap()].chars().count() as u32 + 1;
    let doc = map.pg_position(&spans[1], nope_char);
    let expected = text[..text.find("nope").unwrap()].encode_utf16().count() as u32;
    assert_eq!(doc, DocOffset(expected));
    assert_eq!(map.pg_position(&spans[0], 1), DocOffset(0));
    assert_eq!(map.pg_position(&spans[0], 0), DocOffset(0));
    assert_eq!(map.pg_position(&spans[0], 500), map.to_utf16(spans[0].end));
}

#[test]
fn tags() {
    assert_eq!(synthesize_tag(&StmtKind::Dml(DmlVerb::Insert), 3), "INSERT 0 3");
    assert_eq!(synthesize_tag(&StmtKind::Dml(DmlVerb::Update), 3), "UPDATE 3");
    assert_eq!(synthesize_tag(&StmtKind::Query, 6), "SELECT 6");
    assert_eq!(synthesize_tag(&StmtKind::Ddl("CREATE TABLE".into()), 0), "CREATE TABLE");
    assert_eq!(synthesize_tag(&StmtKind::Begin, 0), "BEGIN");
    assert_eq!(synthesize_tag(&StmtKind::Other("SET".into()), 0), "SET");
}

#[test]
fn browse_sql_quotes_identifiers_and_orders_by_pk() {
    let none = TableQuery::default();
    assert_eq!(
        browse_sql("public", "orders", &["id".into()], &none, Some((500, 1000))),
        r#"SELECT * FROM "public"."orders" ORDER BY "id" LIMIT 500 OFFSET 1000"#
    );
    assert_eq!(
        browse_sql("we\"ird", "T;x", &["a\"b".into(), "c".into()], &none, Some((10, 0))),
        r#"SELECT * FROM "we""ird"."T;x" ORDER BY "a""b", "c" LIMIT 10 OFFSET 0"#
    );
    assert_eq!(browse_sql("s", "t", &[], &none, Some((5, 0))), r#"SELECT * FROM "s"."t" LIMIT 5 OFFSET 0"#);
    assert_eq!(
        browse_sql("public", "orders", &["id".into()], &none, None),
        r#"SELECT * FROM "public"."orders" ORDER BY "id""#
    );
    assert_eq!(browse_sql("s", "t", &[], &none, None), r#"SELECT * FROM "s"."t""#);
}

fn filter(column: &str, op: FilterOp, value: &str) -> ColumnFilter {
    ColumnFilter { column: column.into(), op, value: value.into() }
}

#[test]
fn browse_sql_puts_the_order_by_text_before_the_pk_tiebreak() {
    let q = TableQuery { order_by: " lower(name) DESC NULLS LAST ".into(), ..Default::default() };
    assert_eq!(
        browse_sql("public", "customers", &["id".into(), "tenant".into()], &q, Some((50, 0))),
        "SELECT * FROM \"public\".\"customers\" ORDER BY lower(name) DESC NULLS LAST\n, \"id\", \"tenant\" LIMIT 50 OFFSET 0"
    );
}

#[test]
fn browse_sql_ands_the_where_text_with_column_filters() {
    let q = TableQuery {
        r#where: " created_at > now() - interval '7 days' ".into(),
        filters: vec![filter("region", FilterOp::Eq, "O'Hare"), filter("email", FilterOp::NotNull, "")],
        ..Default::default()
    };
    assert_eq!(
        browse_sql("public", "customers", &[], &q, Some((10, 0))),
        "SELECT * FROM \"public\".\"customers\" WHERE (created_at > now() - interval '7 days'\n) AND \"region\" = 'O''Hare' AND \"email\" IS NOT NULL LIMIT 10 OFFSET 0"
    );
    assert_eq!(
        count_sql("public", "customers", &q),
        "SELECT count(*) FROM \"public\".\"customers\" WHERE (created_at > now() - interval '7 days'\n) AND \"region\" = 'O''Hare' AND \"email\" IS NOT NULL"
    );
}

#[test]
fn every_filter_op_compiles_and_like_patterns_escape_wildcards() {
    let ops = [
        (FilterOp::Eq, r#""n" = '5'"#),
        (FilterOp::Ne, r#""n" <> '5'"#),
        (FilterOp::Lt, r#""n" < '5'"#),
        (FilterOp::Le, r#""n" <= '5'"#),
        (FilterOp::Gt, r#""n" > '5'"#),
        (FilterOp::Ge, r#""n" >= '5'"#),
        (FilterOp::Contains, r#""n"::text ILIKE '%5%'"#),
        (FilterOp::StartsWith, r#""n"::text ILIKE '5%'"#),
        (FilterOp::IsNull, r#""n" IS NULL"#),
        (FilterOp::NotNull, r#""n" IS NOT NULL"#),
    ];
    for (op, sql) in ops {
        assert_eq!(filter_sql(&filter("n", op, "5")), sql, "{op:?}");
    }
    assert_eq!(filter_sql(&filter("n", FilterOp::Contains, r"50%_a\b")), r#""n"::text ILIKE '%50\%\_a\\b%'"#);
}

fn cell(column: &str, value: Option<&str>) -> CellWrite {
    CellWrite { column: column.into(), value: value.map(Into::into) }
}

#[test]
fn edit_sql_quotes_names_and_values_and_writes_null() {
    assert_eq!(
        insert_sql("public", "customers", &[cell("name", Some("O'Neil")), cell("region", None)]),
        r#"INSERT INTO "public"."customers" ("name", "region") VALUES ('O''Neil', NULL)"#
    );
    assert_eq!(insert_sql("public", "customers", &[]), r#"INSERT INTO "public"."customers" DEFAULT VALUES"#);
    assert_eq!(
        update_sql(
            "public",
            "line items",
            &[cell("order_id", Some("7")), cell("sku", Some("A-1"))],
            &[cell("qty", Some("3")), cell("note", None)]
        ),
        r#"UPDATE "public"."line items" SET "qty" = '3', "note" = NULL WHERE "order_id" = '7' AND "sku" = 'A-1'"#
    );
    assert_eq!(
        delete_sql("public", "customers", &[cell("id", Some("42"))]),
        r#"DELETE FROM "public"."customers" WHERE "id" = '42'"#
    );
}
