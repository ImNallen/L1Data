use super::*;
use crate::sql::Invalidates;

fn batches(text: &str) -> Vec<&str> {
    split_batches(text).unwrap().iter().map(|s| s.text(text)).collect()
}

fn selected(text: &str, target: ByteTarget) -> Vec<&str> {
    pick(text, target).unwrap().iter().map(|s| s.text(text)).collect()
}

#[test]
fn transaction_control_reads_only_keywords_the_batch_itself_runs() {
    let control =
        |begin, commit, rollback| TransactionControl { begin, commit, rollback, implicit: false, branches: false };
    let branching = |begin, commit, rollback| TransactionControl { branches: true, ..control(begin, commit, rollback) };
    for (text, expected) in [
        ("UPDATE t SET n = 1", control(false, false, false)),
        ("BEGIN TRANSACTION; UPDATE t SET n = 1; COMMIT", control(true, true, false)),
        ("begin distributed tran; commit work", control(true, true, false)),
        ("IF @@TRANCOUNT > 0 ROLLBACK", branching(false, false, true)),
        ("BEGIN TRANSACTION; UPDATE t SET n = 2; IF 1=0 COMMIT", branching(true, true, false)),
        ("SAVE TRAN s; UPDATE t SET n = 1; ROLLBACK TRAN s", control(false, false, false)),
        ("ROLLBACK TRANSACTION @s", control(false, false, false)),
        (
            "BEGIN TRY BEGIN TRANSACTION; UPDATE t SET n = 1; COMMIT END TRY BEGIN CATCH ROLLBACK END CATCH",
            branching(true, true, true),
        ),
        ("WHILE @@TRANCOUNT > 0 COMMIT", branching(false, true, false)),
        ("COMMIT; GOTO done; done: SELECT 1", branching(false, true, false)),
        ("RETURN; COMMIT", branching(false, true, false)),
        ("BEGIN TRANSACTION; UPDATE t SET n = CASE WHEN n > 0 THEN 1 ELSE 2 END; COMMIT", control(true, true, false)),
        ("SELECT TRY_CAST('1' AS int), [if], \"while\", 'GOTO'; COMMIT", control(false, true, false)),
        (
            "SET IMPLICIT_TRANSACTIONS ON; UPDATE t SET n = 1",
            TransactionControl { implicit: true, ..control(false, false, false) },
        ),
        ("SELECT 'COMMIT', N'ROLLBACK', [commit], \"rollback\", t.commit FROM t", control(false, false, false)),
        ("-- COMMIT\n/* ROLLBACK /* BEGIN TRAN */ */ SELECT 1", control(false, false, false)),
        ("EXEC (N'COMMIT; BEGIN TRANSACTION')", control(false, false, false)),
        ("BEGIN TRY SELECT 1 END TRY BEGIN CATCH SELECT 2 END CATCH", branching(false, false, false)),
        ("SELECT 'unclosed; COMMIT", control(false, false, false)),
        ("CREATE PROCEDURE p AS BEGIN TRANSACTION; UPDATE t SET n = 1; COMMIT", control(false, false, false)),
        ("-- note\nALTER PROC p AS IF 1=1 ROLLBACK", control(false, false, false)),
        ("CREATE OR ALTER TRIGGER tr ON t AFTER UPDATE AS COMMIT; BEGIN TRANSACTION", control(false, false, false)),
        ("CREATE TABLE t (n int); COMMIT", control(false, true, false)),
    ] {
        assert_eq!(transaction_control(text), expected, "{text}");
    }
}

#[test]
fn empty_binary_literal_is_a_valid_batch_and_formats_without_changing_it() {
    assert_eq!(selected("SELECT 0x", ByteTarget::All), ["SELECT 0x"]);
    assert_eq!(format("SELECT 0x", LineEnding::Lf).unwrap(), "SELECT 0x");
}

#[test]
fn only_go_splits_batches_and_preserves_variable_and_procedure_scope() {
    let declare = "DECLARE @x int = 1;\n\nSELECT @x; SELECT 2;";
    let procedure = "CREATE OR ALTER PROCEDURE [dbo].[p] AS\nBEGIN\nDECLARE @n int; SELECT @n;\nEND;";
    assert_eq!(batches(declare), [declare]);
    assert_eq!(batches(procedure), [procedure]);
    let text = format!("  {declare}\r\ngO -- next batch\r\n{procedure}  ");
    assert_eq!(batches(&text), [declare, procedure]);
    assert_eq!(batches("SELECT 1\rGO\rSELECT 2"), ["SELECT 1", "SELECT 2"]);
    assert!(batches("-- note\nGO\n/* nested /* x */ */\nGO\n;;").is_empty());
}

#[test]
fn go_inside_every_tsql_quote_and_comment_form_stays_in_its_batch() {
    for text in [
        "SELECT 'first''\nGO\nlast';",
        "SELECT N'first''\nGO\nlast';",
        "SELECT n'GO';",
        "SELECT \"first\"\"\nGO\nlast\";",
        "SELECT [first]]\nGO\nlast];",
        "SELECT 1; -- GO\nSELECT 2;",
        "SELECT 1; /*\nGO\n/* nested */\nGO\n*/ SELECT 2;",
        "SELECT @GO, #GO, [GO], N'--GO', '/*GO*/';",
        "SELECT 'backslash\\'; SELECT 2;",
    ] {
        assert_eq!(batches(text), [text], "{text}");
    }
    assert_eq!(batches("SELECT 1\nGO /* next */ -- note\nSELECT 2"), ["SELECT 1", "SELECT 2"]);
    assert_eq!(batches("SELECT 1\nGO /* next\n/* nested */ */ SELECT 2"), ["SELECT 1", "SELECT 2"]);
}

#[test]
fn malformed_text_counts_and_sqlcmd_are_rejected_before_any_batch_runs() {
    for tail in [
        "GO 2",
        "go 0",
        "GO -1",
        "GO +3",
        "GO 1.5",
        "GO something",
        "GO /* comment */ 2",
        ":r file.sql",
        ":setvar name value",
        "!! echo shell",
        "SELECT $(name)",
        "SELECT prefix$(name)",
        "SELECT 'open",
        "SELECT N'open",
        "SELECT \"open",
        "SELECT [open",
        "/* open",
        "/* nested /* open */",
        "*/",
        "SELECT '\0'",
    ] {
        let text = format!("SELECT 1\nGO\n{tail}");
        assert!(split_batches(&text).is_err(), "accepted {tail:?}");
    }
    assert_eq!(batches("SELECT N':r file', [$(name)], 'GO 2' -- !!\n"), ["SELECT N':r file', [$(name)], 'GO 2' -- !!"]);
}

#[test]
fn spans_are_original_utf8_bytes_and_selections_never_expand() {
    let text = "-- café\nSELECT N'😀';\nGO\nSELECT [日本語] FROM [Å].[旅];\n";
    let spans = split_batches(text).unwrap();
    assert_eq!(spans[0].start, 0);
    assert_eq!(spans[0].end, text.find("\nGO").unwrap());
    assert_eq!(spans[1].text(text), "SELECT [日本語] FROM [Å].[旅];");
    let from = text.find("N'😀'").unwrap();
    let to = from + "N'😀'".len();
    assert_eq!(pick(text, ByteTarget::Selection { from, to }).unwrap(), [StmtSpan { start: from, end: to }]);
    let from = text.find("SELECT N").unwrap();
    let to = text.find(" FROM").unwrap();
    assert_eq!(selected(text, ByteTarget::Selection { from, to }), ["SELECT N'😀';", "SELECT [日本語]"]);
    assert_eq!(selected("'unclosed\nSELECT 1", ByteTarget::Selection { from: 10, to: 18 }), ["SELECT 1"]);
    assert!(pick(text, ByteTarget::Cursor(text.find('😀').unwrap() + 1)).is_err());
    assert!(pick(text, ByteTarget::Cursor(text.len() + 1)).is_err());
    assert!(pick(text, ByteTarget::Selection { from: 20, to: 1 }).is_err());
}

#[test]
fn cursor_picks_the_batch_but_not_the_trivia_between_batches() {
    let text =
        "-- header\nDECLARE @x int;\n\nSELECT @x;\n-- footer\n\nGO -- split\n\n/* header */\nSELECT 2;\n-- end\n";
    let spans = split_batches(text).unwrap();
    for needle in ["DECLARE", "\n\nSELECT", "SELECT @x"] {
        assert_eq!(pick(text, ByteTarget::Cursor(text.find(needle).unwrap())).unwrap(), [spans[0]], "{needle}");
    }
    for needle in ["-- header", "-- footer", "GO", "/* header */", "-- end"] {
        assert!(pick(text, ByteTarget::Cursor(text.find(needle).unwrap())).unwrap().is_empty(), "{needle}");
    }
    assert!(pick(text, ByteTarget::Cursor(text.len())).unwrap().is_empty());
    assert_eq!(selected("SELECT 1", ByteTarget::Selection { from: 2, to: 2 }), ["SELECT 1"]);
}

#[test]
fn postgres_brackets_keep_their_existing_meaning() {
    assert_eq!(super::super::split_statements("SELECT ARRAY[1, 2]; SELECT 3").len(), 2);
    assert_eq!(batches("SELECT [a;b]; SELECT 3").len(), 1);
}

#[test]
fn batch_validation_rejects_use_but_preserves_quoted_text() {
    for text in [
        "USE master",
        "use [db]",
        "SELECT 1; USE master",
        "IF 1=1 USE master",
        "SELECT 1\nGO\nSELECT 2",
        "SELECT 'open",
        ":r file.sql",
        "GO 2",
    ] {
        assert!(validate_batch(text).is_err(), "accepted {text:?}");
    }
    for text in [
        "SELECT N'USE master', [USE], \"USE\", @USE, #USE",
        "SELECT useful FROM reuse",
        "/* USE master */ SELECT 1 -- USE tempdb",
    ] {
        assert!(validate_batch(text).is_ok(), "{text:?}");
    }
}

#[test]
fn planning_validates_all_picked_batches_before_returning_any() {
    let text = "SELECT 1\nGO\nUSE master\nGO\nSELECT 2";
    assert!(pick(text, ByteTarget::All).is_err());
    assert!(pick(text, ByteTarget::Selection { from: 0, to: text.len() }).is_err());
    assert_eq!(selected(text, ByteTarget::Cursor(0)), ["SELECT 1"]);
    let from = text.find("SELECT 2").unwrap();
    assert_eq!(selected(text, ByteTarget::Selection { from, to: text.len() }), ["SELECT 2"]);
    let text = "USE master\nSELECT 'unclosed\nSELECT 1";
    let from = text.rfind("SELECT 1").unwrap();
    assert_eq!(selected(text, ByteTarget::Selection { from, to: text.len() }), ["SELECT 1"]);
}

#[test]
fn transactions_are_distinct_from_procedural_blocks_and_quoted_words() {
    for text in [
        "BEGIN",
        "BEGIN SELECT 1; END",
        "BEGIN TRY SELECT 1 END TRY BEGIN CATCH SELECT 2 END CATCH",
        "SELECT [COMMIT], \"ROLLBACK\", N'BEGIN TRAN', @COMMIT; /* SAVE TRAN */",
    ] {
        assert!(!matches!(classify(text), StmtKind::Begin | StmtKind::Commit | StmtKind::Rollback));
    }
    for (text, kind) in [
        ("BEGIN TRAN", StmtKind::Begin),
        ("BEGIN /* x */ TRANSACTION named", StmtKind::Begin),
        ("BEGIN DISTRIBUTED TRANSACTION", StmtKind::Begin),
        ("COMMIT", StmtKind::Commit),
        ("COMMIT WORK", StmtKind::Commit),
        ("ROLLBACK TRANSACTION", StmtKind::Rollback),
        ("ROLLBACK TRAN [save]", StmtKind::RollbackTo),
        ("SAVE TRANSACTION [save]", StmtKind::Savepoint),
    ] {
        assert_eq!(classify(text), kind, "{text}");
    }
}

#[test]
fn advisory_classification_accounts_for_writes_and_ddl_later_in_a_batch() {
    assert_eq!(classify("DECLARE @x int = 1; SELECT @x"), StmtKind::Query);
    assert_eq!(classify("WITH c AS (SELECT 1 AS id) UPDATE t SET id = 1"), StmtKind::Dml(DmlVerb::Update));
    assert_eq!(classify("SELECT 1; CREATE OR ALTER PROCEDURE p AS SELECT 2"), StmtKind::Ddl("CREATE PROCEDURE".into()));
    assert_eq!(invalidates("SELECT 1; ALTER TABLE t ADD x int"), Invalidates::Catalog);
    assert_eq!(invalidates("CREATE TABLE t (id int); DROP DATABASE d"), Invalidates::Both);
    assert!(is_write("SELECT 1; INSERT INTO t VALUES (1)"));
    assert!(is_write("SELECT id INTO #copy FROM t"));
    assert!(is_write("EXEC p"));
    assert!(!is_write("SELECT [UPDATE], N'DROP TABLE t', @INSERT /* DELETE */"));
    // Measured: a text write after a SELECT runs as a second statement with no semicolon.
    for text in [
        "WRITETEXT dbo.t.c 0x00 'a'",
        "UPDATETEXT dbo.t.c 0x00 0 NULL 'a'",
        "SELECT 1 AS x WRITETEXT dbo.t.c 0x00 'a'",
        "SELECT 1 AS x UPDATETEXT dbo.t.c 0x00 0 NULL 'a'",
    ] {
        assert!(is_write(text), "{text}");
    }
}

#[test]
fn refresh_obligations_accumulate_independently_of_batch_classification() {
    for (text, expected) in [
        ("SELECT 1", Invalidates::Nothing),
        ("CREATE TABLE t (id int)", Invalidates::Catalog),
        ("DROP DATABASE IF EXISTS d", Invalidates::DatabaseList),
        ("ALTER DATABASE d SET READ_WRITE; ALTER TABLE t ADD n int", Invalidates::Both),
        ("CREATE PROCEDURE p AS BEGIN DROP DATABASE IF EXISTS d; END", Invalidates::Both),
        ("CREATE OR ALTER PROCEDURE p AS BEGIN DROP DATABASE IF EXISTS d; END", Invalidates::Both),
        ("SELECT N'CREATE TABLE t'; /* ALTER DATABASE d */ SELECT [DROP], @CREATE", Invalidates::Nothing),
    ] {
        assert_eq!(invalidates(text), expected, "{text}");
    }
}

#[test]
fn opaque_execution_can_change_both_metadata_snapshots_and_counts_as_a_write() {
    for text in [
        "EXEC dbo.p",
        "execute sys.sp_executesql N'CREATE TABLE dbo.t (id int)'",
        "SELECT 1; EXEC sys.sp_rename N'dbo.t', N'renamed'",
        "DECLARE @sql nvarchar(max)=N'DROP DATABASE d'; EXEC(@sql)",
        "IF 1=1 EXECUTE @procedure",
        "EXECUTE AS USER = N'other'",
        "dbo.p @x=1",
        "p",
        "/* header /* nested */ */ [dbo].[p] @x=N'readable'",
        "-- header\n\"dbo\".\"p\"",
        ";; #temporary_procedure",
        "dbo.旅",
    ] {
        assert_eq!(invalidates(text), Invalidates::Both, "{text}");
        assert!(is_write(text), "{text}");
    }
}

#[test]
fn ordinary_statements_and_quoted_execution_words_do_not_imply_opaque_calls() {
    for text in [
        "",
        ";; -- EXEC dbo.p\n/* EXECUTE dbo.p */",
        "SELECT 1",
        "SELECT [EXEC], \"EXECUTE\", N'EXEC dbo.p', 'EXECUTE dbo.p', @EXEC, #EXECUTE",
        "SELECT 1 AS execution_count /* nested /* EXEC */ EXECUTE */ -- EXEC dbo.p",
        "DECLARE @sql nvarchar(max)=N'EXEC dbo.p'",
        "PRINT N'EXECUTE dbo.p'",
        "SET NOCOUNT ON",
        "BEGIN TRANSACTION",
        "COMMIT TRANSACTION",
        "ROLLBACK TRANSACTION",
        "WITH c AS (SELECT 1 AS id) SELECT * FROM c",
        "IF 1=1 SELECT 1",
    ] {
        assert_eq!(invalidates(text), Invalidates::Nothing, "{text}");
        assert!(!is_write(text), "{text}");
    }
}

#[test]
fn select_into_creates_catalog_objects_without_treating_insert_or_output_into_as_ddl() {
    for text in [
        "SELECT 7 AS id INTO dbo.t",
        "IF 1=1 SELECT (SELECT 7) AS id INTO dbo.t",
        "WITH c AS (SELECT 7 AS id) SELECT id INTO reporting.dbo.t FROM c",
        "SELECT 1; SELECT N'value' AS v INTO #local",
        "BEGIN TRANSACTION; SELECT 7 AS id INTO dbo.t; COMMIT",
    ] {
        assert_eq!(invalidates(text), Invalidates::Catalog, "{text}");
        assert!(is_write(text), "{text}");
    }
    for text in [
        "SELECT 7 AS id",
        "SELECT N'INTO', [INTO], @INTO /* INTO dbo.t */",
        "SELECT 1; INSERT INTO dbo.t VALUES (1)",
        "SELECT 1 UPDATE t SET n=(SELECT 7) OUTPUT inserted.n INTO audit",
        "SELECT 1 DELETE FROM t OUTPUT deleted.n INTO audit",
        "INSERT INTO dbo.t SELECT 7",
        "UPDATE t SET n=(SELECT 7) OUTPUT inserted.n INTO audit",
        "MERGE INTO t USING (SELECT 7 AS n) s ON t.n=s.n WHEN MATCHED THEN UPDATE SET n=s.n OUTPUT inserted.n INTO audit;",
    ] {
        assert_eq!(invalidates(text), Invalidates::Nothing, "{text}");
    }
}

#[test]
fn only_plain_reads_run_again_for_an_export() {
    for read in [
        "SELECT * FROM dbo.orders WHERE note = N'BEGIN TRAN; COMMIT'",
        "DECLARE @n int = 3; SELECT TOP (@n) * FROM dbo.orders; SELECT 1 AS [next value for]",
        "WITH t AS (SELECT 1 AS x) SELECT x FROM t -- ROLLBACK",
        "SET DATEFORMAT dmy; SELECT CONVERT(datetime, N'02/01/2024')",
    ] {
        assert_eq!(rerun_refusal(read), None, "{read}");
    }
    for (batch, why) in [
        ("UPDATE dbo.orders SET total = 0", "may write"),
        ("SELECT * INTO #copy FROM dbo.orders", "may write"),
        ("EXEC dbo.report", "may write"),
        ("sp_who", "may write"),
        ("SELECT 1; BEGIN TRANSACTION", "begins or ends a transaction"),
        ("SELECT 1; COMMIT", "begins or ends a transaction"),
        ("SAVE TRAN s; SELECT 1", "begins or ends a transaction"),
        ("SET IMPLICIT_TRANSACTIONS ON; SELECT 1", "implicit transactions"),
        ("SELECT NEXT VALUE FOR dbo.ids", "advances a sequence"),
        ("SELECT * FROM OPENQUERY(remote, 'SELECT 1')", "another server"),
        ("SELECT * FROM OPENROWSET('SQLNCLI', 'x', 'SELECT 1') AS r", "another server"),
        ("SELECT * FROM OPENDATASOURCE('SQLNCLI', 'x').db.dbo.t", "another server"),
        ("SELECT 'unterminated", "may write"),
    ] {
        assert!(rerun_refusal(batch).is_some_and(|r| r.contains(why)), "{batch}: {:?}", rerun_refusal(batch));
    }
}

#[test]
fn only_reads_that_cannot_see_the_description_are_described() {
    for read in [
        "SELECT o.id, c.id FROM dbo.orders o JOIN dbo.customers c ON c.id = o.customer_id",
        "BEGIN TRAN; SELECT * FROM dbo.orders WITH (UPDLOCK); SELECT NEXT VALUE FOR dbo.ids",
        "SELECT N'@@ROWCOUNT USE' AS note -- @@ERROR",
        "SELECT [use] FROM t",
    ] {
        assert!(describes_first_result(read), "{read}");
    }
    for batch in [
        "UPDATE dbo.orders SET total = total; SELECT id FROM dbo.orders",
        "SELECT * INTO #copy FROM dbo.orders",
        "EXEC dbo.report",
        "sp_who",
        "CREATE TABLE dbo.t (id int); SELECT id FROM dbo.t",
        "USE reporting; SELECT id FROM dbo.customers",
        "SELECT @@ROWCOUNT AS n",
        "select @@error",
        "SELECT ROWCOUNT_BIG()",
        "SELECT 'unterminated",
    ] {
        assert!(!describes_first_result(batch), "{batch}");
    }
}

#[test]
fn relation_names_preserve_case_quoting_temp_tables_and_cte_exclusions() {
    assert_eq!(
        relation_names("SELECT * FROM [Å].[旅]]人] JOIN \"Sales\".\"Order\" ON 1=1"),
        [
            NameRef { schema: Some("Å".into()), name: "旅]人".into() },
            NameRef { schema: Some("Sales".into()), name: "Order".into() },
        ]
    );
    assert_eq!(
        relation_names("INSERT INTO [dbo].[T] ([id]) SELECT id FROM #Temp"),
        [NameRef { schema: Some("dbo".into()), name: "T".into() }, NameRef { schema: None, name: "#Temp".into() },]
    );
    assert_eq!(
        relation_names("WITH C (id) AS (SELECT id FROM dbo.Source) SELECT * FROM C, dbo.Other JOIN dbo.f() ON 1=1"),
        [
            NameRef { schema: Some("dbo".into()), name: "Source".into() },
            NameRef { schema: Some("dbo".into()), name: "Other".into() },
        ]
    );
    assert!(relation_names("SELECT N'FROM bad' -- FROM worse\n").is_empty());
    assert!(relation_names("SELECT * FROM OtherDb.dbo.T").is_empty());
}

#[test]
fn unicode_identifiers_and_literals_are_quoted_without_case_folding() {
    assert_eq!(quote_ident("Å].旅"), "[Å]].旅]");
    assert_eq!(quote_ident(""), "[]");
    assert_eq!(quote_literal("旅's 😀\\"), "N'旅''s 😀\\'");
    assert_eq!(quote_literal(""), "N''");
    assert!(validate_expression("[旅]=N'😀' AND 名称=N'日本語'", false).is_ok());
}

#[test]
fn unicode_boundaries_cannot_hide_statement_tokens_or_panic_the_lexer() {
    for whitespace in ['\u{a0}', '\u{2003}', '\u{2028}', '\u{feff}'] {
        for fragment in
            [format!("id{whitespace}DESC{whitespace}DELETE{whitespace}t"), format!("id=1{whitespace}COMMIT")]
        {
            assert!(validate_expression(&fragment, true).is_err(), "{fragment:?}");
        }
    }
    for text in ["旅=名", "(旅)", "id+😀", ":旅", "SELECT $action", "SELECT $$pg$$"] {
        let _ = split_batches(text);
        let _ = validate_expression(text, false);
        let _ = format(text, LineEnding::Lf);
    }
}

#[test]
fn module_name_finds_the_created_name_past_comments() {
    let name = |text: &'static str| module_name(text).map(|n| (n.parts, &text[n.span]));
    let parts = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    assert_eq!(
        name("-- note\n/* CREATE VIEW x */ CREATE PROCEDURE oldname AS SELECT 1"),
        Some((parts(&["oldname"]), "oldname"))
    );
    assert_eq!(
        name("CREATE OR ALTER PROC [we]]ird s].[p]]q] AS SELECT 1"),
        Some((parts(&["we]ird s", "p]q"]), "[we]]ird s].[p]]q]"))
    );
    assert_eq!(
        name("create function \"a\"\"b\" . \"c\" () RETURNS int AS BEGIN RETURN 1 END"),
        Some((parts(&["a\"b", "c"]), "\"a\"\"b\" . \"c\""))
    );
    assert_eq!(name("CREATE TRIGGER dbo.t ON dbo.x AFTER INSERT AS SELECT 1"), Some((parts(&["dbo", "t"]), "dbo.t")));
    let text = "CREATE TRIGGER t ON /* x */ [old t] AFTER INSERT AS SELECT 1";
    let on = module_name(text).unwrap().on.unwrap();
    assert_eq!((on.0, &text[on.1]), (parts(&["old t"]), "[old t]"));
    assert_eq!(
        module_name("CREATE TRIGGER t ON DATABASE FOR CREATE_TABLE AS SELECT 1").unwrap().on.unwrap().0,
        parts(&["DATABASE"])
    );
    assert_eq!(module_name("CREATE PROCEDURE p AS SELECT 1").unwrap().on, None);
    assert_eq!(name("CREATE VIEW dbo./* gap */v AS SELECT 1"), Some((parts(&["dbo", "v"]), "dbo./* gap */v")));
    for text in [
        "ALTER VIEW dbo.v AS SELECT 1",
        "CREATE TABLE dbo.t (a int)",
        "CREATE PROCEDURE a.b.c AS SELECT 1",
        "CREATE PROCEDURE 'x' AS SELECT 1",
        "CREATE PROCEDURE p AS SELECT 'unclosed",
    ] {
        assert_eq!(module_name(text), None, "{text}");
    }
}
