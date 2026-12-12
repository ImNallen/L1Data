use super::*;
use crate::model::{CellReference, CompletionContext, DocOffset, DocRange, ParamValue, RunTarget};
use crate::text::{cell_references, completion_context};

const PG: DatabaseKind = DatabaseKind::Postgres;
const MS: DatabaseKind = DatabaseKind::SqlServer;
const A: (&str, &str) = ("a", "SELECT 1 AS n;");

fn cells(pairs: &[(&str, &str)]) -> Vec<CellSource> {
    pairs.iter().map(|(name, text)| CellSource { name: (*name).into(), text: (*text).into() }).collect()
}

fn values(pairs: &[(&str, &str)]) -> params::Values {
    params::Values::new(
        pairs.iter().map(|(name, value)| ParamValue { name: (*name).into(), value: Some((*value).into()) }).collect(),
    )
    .unwrap()
}

fn prepared(
    kind: DatabaseKind,
    text: &str,
    pairs: &[(&str, &str)],
    values: &params::Values,
) -> Result<params::Prepared, RunError> {
    params::prepare(text.into(), RunTarget::All, kind, values, &cells(pairs))
}

/// Each unit the run sends, and the titles of the cells it inlined.
fn run_with(
    kind: DatabaseKind,
    text: &str,
    pairs: &[(&str, &str)],
    values: &params::Values,
) -> Result<(Vec<String>, Vec<String>), String> {
    match prepared(kind, text, pairs, values).and_then(params::Prepared::executable) {
        Ok((script, sources, _)) => Ok((
            script.spans.iter().map(|s| s.text(&script.text).to_owned()).collect(),
            sources.into_iter().map(|c| c.name).collect(),
        )),
        Err(RunError::Reference { message }) => Err(message),
        Err(other) => panic!("{other:?}"),
    }
}

fn run(kind: DatabaseKind, text: &str, pairs: &[(&str, &str)]) -> Result<(Vec<String>, Vec<String>), String> {
    run_with(kind, text, pairs, &params::Values::default())
}

fn one_with(kind: DatabaseKind, text: &str, pairs: &[(&str, &str)], values: &params::Values) -> String {
    let (units, _) = run_with(kind, text, pairs, values).unwrap();
    assert_eq!(units.len(), 1, "{units:?}");
    units.into_iter().next().unwrap()
}

fn one(kind: DatabaseKind, text: &str, pairs: &[(&str, &str)]) -> String {
    one_with(kind, text, pairs, &params::Values::default())
}

/// The names a run of `text` asks for, through every cell it reaches.
fn discovered(kind: DatabaseKind, text: &str, pairs: &[(&str, &str)]) -> Vec<String> {
    prepared(kind, text, pairs, &params::Values::default()).unwrap().params().into_iter().map(|p| p.name).collect()
}

fn refusal(kind: DatabaseKind, text: &str, pairs: &[(&str, &str)]) -> String {
    run(kind, text, pairs).unwrap_err()
}

fn titles(kind: DatabaseKind, text: &str) -> Vec<&str> {
    find(text, kind).into_iter().map(|(_, title)| title).collect()
}

#[test]
fn a_reference_is_a_title_in_double_braces() {
    assert_eq!(
        titles(PG, "select * from {{ Untitled-1.sql }} join {{revenue by region}} using (id)"),
        ["Untitled-1.sql", "revenue by region"]
    );
    for text in ["{{}}", "{{   }}", "{{a\n}}", "{{a\r}}", "{a}", "{{a}", "{{a} }"] {
        assert_eq!(titles(PG, text), Vec::<&str>::new(), "{text:?}");
        assert_eq!(titles(MS, text), Vec::<&str>::new(), "{text:?}");
    }
    assert_eq!(titles(PG, "{{a}}}"), ["a"]);
}

#[test]
fn strings_comments_quoted_names_and_dollar_quotes_hide_references() {
    assert_eq!(
        titles(PG, "select '{{a}}', E'{{a}}', \"{{a}}\", $${{a}}$$, $t$ {{a}} $t$ -- {{a}}\n/* {{a}} */ from {{b}}"),
        ["b"]
    );
    assert_eq!(titles(MS, "select N'{{a}}', '{{a}}', [{{a}}], \"{{a}}\" -- {{a}}\n/* {{a}} */ from {{b}}"), ["b"]);
    assert_eq!(
        one(PG, "SELECT '{{a}}' AS label, n FROM {{a}} x", &[A]),
        "WITH \"{{a}}\" AS (\nSELECT 1 AS n\n)\nSELECT '{{a}}' AS label, n FROM \"{{a}}\" x"
    );
}

#[test]
fn a_title_may_hold_quotes_and_dashes_without_hiding_the_sql_after_it() {
    let cells = [("bob's -- rows", "SELECT 1 AS n")];
    let (units, _) = run(PG, "SELECT * FROM {{bob's -- rows}} x;\nSELECT 2", &cells).unwrap();
    assert_eq!(
        units,
        ["WITH \"{{bob's -- rows}}\" AS (\nSELECT 1 AS n\n)\nSELECT * FROM \"{{bob's -- rows}}\" x", "SELECT 2"]
    );
    assert_eq!(
        one(MS, "SELECT * FROM {{bob's -- rows}} x", &cells),
        "WITH [{{bob's -- rows}}] AS (\nSELECT 1 AS n\n)\nSELECT * FROM [{{bob's -- rows}}] x"
    );
    assert_eq!(discovered(PG, "SELECT * FROM {{a :b $1}} WHERE n = :v", &[("a :b $1", "SELECT 1 AS n")]), [":v"]);
    assert!(discovered(MS, "SELECT * FROM {{@a}}", &[("@a", "SELECT 1 AS n")]).is_empty());
}

#[test]
fn a_reference_becomes_a_cte_named_after_its_braces() {
    assert_eq!(
        one(PG, "SELECT * FROM {{a}} x WHERE x.n > 0", &[A]),
        "WITH \"{{a}}\" AS (\nSELECT 1 AS n\n)\nSELECT * FROM \"{{a}}\" x WHERE x.n > 0"
    );
    assert_eq!(run(PG, "SELECT * FROM {{a}} x", &[A, ("b", "SELECT 2")]).unwrap().1, ["a"]);
}

#[test]
fn a_from_item_without_an_alias_takes_the_title_as_its_alias() {
    let expanded = |text| one(PG, text, &[A]).split_once("\n)\n").unwrap().1.to_owned();
    assert_eq!(expanded("SELECT a.n FROM {{a}}"), "SELECT a.n FROM \"{{a}}\" AS \"a\"");
    assert_eq!(expanded("SELECT * FROM {{a}} WHERE n > 0"), "SELECT * FROM \"{{a}}\" AS \"a\" WHERE n > 0");
    assert_eq!(
        expanded("SELECT * FROM t JOIN {{a}} ON true, {{ a }}"),
        "SELECT * FROM t JOIN \"{{a}}\" AS \"a\" ON true, \"{{a}}\" AS \"a\""
    );
    assert_eq!(expanded("SELECT * FROM {{a}} AS q"), "SELECT * FROM \"{{a}}\" AS q");
    assert_eq!(expanded("SELECT * FROM {{a}} \"Q\""), "SELECT * FROM \"{{a}}\" \"Q\"");
    assert_eq!(expanded("TABLE {{a}}"), "TABLE \"{{a}}\"");
    assert!(one(MS, "SELECT a.n FROM {{a}}", &[A]).ends_with("SELECT a.n FROM [{{a}}] AS [a]"));
}

#[test]
fn chains_and_diamonds_define_each_cell_once_after_the_cells_it_reads() {
    let pairs = [
        ("top", "SELECT * FROM {{left}} JOIN {{right}} USING (n)"),
        ("left", "SELECT n FROM {{base}}"),
        ("right", "SELECT n FROM {{base}} WHERE n > 0"),
        ("base", "SELECT 1 AS n"),
    ];
    let (units, sources) = run(PG, "SELECT * FROM {{top}} t", &pairs).unwrap();
    assert_eq!(
        units,
        [
            "WITH \"{{base}}\" AS (\nSELECT 1 AS n\n),\n\"{{left}}\" AS (\nSELECT n FROM \"{{base}}\" AS \"base\"\n),\n\"{{right}}\" AS (\nSELECT n FROM \"{{base}}\" AS \"base\" WHERE n > 0\n),\n\"{{top}}\" AS (\nSELECT * FROM \"{{left}}\" AS \"left\" JOIN \"{{right}}\" AS \"right\" USING (n)\n)\nSELECT * FROM \"{{top}}\" t"
        ]
    );
    assert_eq!(sources, ["base", "left", "right", "top"]);
}

#[test]
fn only_the_units_with_references_change() {
    let none = params::Values::default();
    let text = "SELECT 1;\nSELECT * FROM {{a}} x;\nSELECT 3";
    let (expanded, sources, _) = prepared(PG, text, &[A], &none).unwrap().executable().unwrap();
    let units: Vec<&str> = expanded.spans.iter().map(|s| s.text(&expanded.text)).collect();
    assert_eq!(units, ["SELECT 1", "WITH \"{{a}}\" AS (\nSELECT 1 AS n\n)\nSELECT * FROM \"{{a}}\" x", "SELECT 3"]);
    assert_eq!(expanded.changed, [false, true, false]);
    let range = |from, to| DocRange { from: DocOffset(from), to: DocOffset(to) };
    assert_eq!(expanded.ranges, [range(0, 8), range(10, 31), range(33, 41)], "ranges point at the user's text");
    assert_eq!(sources, cells(&[A]));

    let (same, sources, _) = prepared(PG, "SELECT '{{a}}'", &[], &none).unwrap().executable().unwrap();
    assert_eq!((same.text.as_str(), same.changed, sources), ("SELECT '{{a}}'", vec![false], Vec::new()));
}

#[test]
fn parameters_bind_before_references_expand() {
    assert_eq!(
        one_with(PG, "SELECT * FROM {{a}} x WHERE x.n = :v", &[A], &values(&[(":v", "1")])),
        "WITH \"{{a}}\" AS (\nSELECT 1 AS n\n)\nSELECT * FROM \"{{a}}\" x WHERE x.n = E'1'"
    );
}

#[test]
fn a_referenced_cell_binds_its_parameters_from_the_same_values() {
    let values = values(&[(":x", "41"), ("$1", "7"), ("@x", "it's"), (":unused", "0")]);
    assert_eq!(
        one_with(PG, "SELECT * FROM {{a}} q WHERE q.n > :x", &[("a", "SELECT :x::int + $1::int AS n")], &values),
        "WITH \"{{a}}\" AS (\nSELECT E'41'::int + E'7'::int AS n\n)\nSELECT * FROM \"{{a}}\" q WHERE q.n > E'41'"
    );
    assert_eq!(
        one_with(MS, "SELECT * FROM {{a}} q", &[("a", "SELECT @x AS n")], &values),
        "WITH [{{a}}] AS (\nSELECT N'it''s' AS n\n)\nSELECT * FROM [{{a}}] q"
    );
    let (_, _, used) =
        prepared(PG, "SELECT * FROM {{a}} q", &[("a", "SELECT :x::int AS n")], &values).unwrap().executable().unwrap();
    assert_eq!(used, [":x"]);
    let missing = prepared(PG, "SELECT * FROM {{a}} q", &[("a", "SELECT :y::int AS n")], &values).unwrap();
    assert!(matches!(
        missing.executable(),
        Err(RunError::Unsupported { what }) if what == "Missing value for parameter :y."
    ));
}

#[test]
fn sql_server_binds_a_body_parameter_before_a_batch_declaration_can_shadow_it() {
    let pairs = [("a", "SELECT @x AS n")];
    let text = "DECLARE @x int = 1\nSELECT * FROM {{a}} q WHERE q.n > @x";
    assert_eq!(discovered(MS, text, &pairs), ["@x"], "the body's @x is the notebook's, not the batch's");
    assert_eq!(
        one_with(MS, text, &pairs, &values(&[("@x", "5")])),
        "DECLARE @x int = 1\n;WITH [{{a}}] AS (\nSELECT N'5' AS n\n)\nSELECT * FROM [{{a}}] q WHERE q.n > @x"
    );
}

#[test]
fn discovery_reaches_parameters_through_chains_and_diamonds_once() {
    let pairs = [
        ("top", "SELECT * FROM {{left}} JOIN {{right}} USING (n) WHERE n < :top"),
        ("left", "SELECT n FROM {{base}} WHERE n > :low"),
        ("right", "SELECT n FROM {{base}} WHERE n <> :low"),
        ("base", "SELECT :base::int AS n"),
    ];
    assert_eq!(discovered(PG, "SELECT * FROM {{top}} t WHERE t.n = :own", &pairs), [":own", ":top", ":low", ":base"]);
}

#[test]
fn a_body_order_by_that_sql_server_drops_asks_for_nothing() {
    let dropped = [("a", "SELECT n FROM t ORDER BY CASE WHEN n = @first THEN 0 ELSE 1 END")];
    assert!(discovered(MS, "SELECT * FROM {{a}} x", &dropped).is_empty());
    assert!(run(MS, "SELECT * FROM {{a}} x", &dropped).is_ok());
    let kept = [("a", "SELECT TOP 5 n FROM t ORDER BY CASE WHEN n = @first THEN 0 ELSE 1 END")];
    assert_eq!(discovered(MS, "SELECT * FROM {{a}} x", &kept), ["@first"]);
    let ordered = [("a", "SELECT n FROM t ORDER BY n = :first")];
    assert_eq!(discovered(PG, "SELECT * FROM {{a}} x", &ordered), [":first"], "PostgreSQL keeps the ORDER BY");
}

#[test]
fn a_statement_with_its_own_with_list_gets_the_cell_ctes_first() {
    assert_eq!(
        one(PG, "WITH t AS (SELECT * FROM {{a}}) SELECT * FROM t", &[A]),
        "WITH \"{{a}}\" AS (\nSELECT 1 AS n\n), t AS (SELECT * FROM \"{{a}}\" AS \"a\") SELECT * FROM t"
    );
    assert_eq!(
        one(
            PG,
            "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 3) SELECT * FROM r JOIN {{a}} USING (n)",
            &[A]
        ),
        "WITH RECURSIVE \"{{a}}\" AS (\nSELECT 1 AS n\n), r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 3) SELECT * FROM r JOIN \"{{a}}\" AS \"a\" USING (n)"
    );
    assert_eq!(
        one(MS, "WITH t AS (SELECT * FROM {{a}}) SELECT * FROM t", &[A]),
        "WITH [{{a}}] AS (\nSELECT 1 AS n\n), t AS (SELECT * FROM [{{a}}] AS [a]) SELECT * FROM t"
    );
}

#[test]
fn the_with_goes_before_the_first_token_after_leading_comments() {
    assert_eq!(
        one(PG, "-- totals\n/* by region */ SELECT * FROM {{a}} x", &[A]),
        "-- totals\n/* by region */ WITH \"{{a}}\" AS (\nSELECT 1 AS n\n)\nSELECT * FROM \"{{a}}\" x"
    );
}

#[test]
fn a_body_that_ends_in_a_line_comment_cannot_swallow_the_closing_paren() {
    assert!(
        one(PG, "SELECT * FROM {{a}} x", &[("a", "SELECT 1 AS n -- one row")])
            .starts_with("WITH \"{{a}}\" AS (\nSELECT 1 AS n -- one row\n)\n")
    );
    assert!(
        one(MS, "SELECT * FROM {{a}} x", &[("a", "SELECT 1 AS n -- one row")])
            .starts_with("WITH [{{a}}] AS (\nSELECT 1 AS n\n)\n")
    );
}

#[test]
fn writes_and_parenthesized_queries_can_read_a_reference() {
    let insert = one(PG, "INSERT INTO t SELECT * FROM {{a}}", &[A]);
    assert_eq!(insert, "WITH \"{{a}}\" AS (\nSELECT 1 AS n\n)\nINSERT INTO t SELECT * FROM \"{{a}}\" AS \"a\"");
    assert_eq!(super::super::classify(&insert), crate::sql::StmtKind::Dml(crate::sql::DmlVerb::Insert));
    assert!(
        one(PG, "UPDATE t SET n = x.n FROM {{a}} x WHERE t.id = 1", &[A])
            .ends_with("\nUPDATE t SET n = x.n FROM \"{{a}}\" x WHERE t.id = 1")
    );
    assert!(
        one(PG, "(SELECT * FROM {{a}} x) UNION ALL (SELECT 2)", &[A])
            .ends_with("\n(SELECT * FROM \"{{a}}\" x) UNION ALL (SELECT 2)")
    );
    assert!(
        one(MS, "MERGE INTO t USING {{a}} s ON t.n = s.n WHEN MATCHED THEN DELETE;", &[A])
            .ends_with("\nMERGE INTO t USING [{{a}}] s ON t.n = s.n WHEN MATCHED THEN DELETE;")
    );
}

#[test]
fn a_reference_must_name_exactly_one_cell() {
    assert_eq!(refusal(PG, "SELECT * FROM {{nope}}", &[A]), "No cell is named nope.");
    assert_eq!(refusal(PG, "SELECT * FROM {{A}}", &[A]), "No cell is named A.");
    assert_eq!(
        refusal(PG, "SELECT * FROM {{a}}", &[A, ("a", "SELECT 2")]),
        "2 cells are named a. Rename one so the reference is clear."
    );
    assert_eq!(refusal(MS, "SELECT * FROM {{x}}", &[("y", "SELECT * FROM {{x}}")]), "No cell is named x.");
}

#[test]
fn a_cycle_is_refused_with_its_path() {
    assert_eq!(refusal(PG, "SELECT * FROM {{a}}", &[("a", "SELECT * FROM {{a}}")]), "a refers back to itself.");
    assert_eq!(
        refusal(PG, "SELECT * FROM {{a}}", &[("a", "SELECT * FROM {{b}}"), ("b", "SELECT * FROM {{a}}")]),
        "a refers back to itself through b."
    );
    assert_eq!(
        refusal(
            MS,
            "SELECT * FROM {{a}}",
            &[("a", "SELECT * FROM {{b}}"), ("b", "SELECT * FROM {{c}}"), ("c", "SELECT * FROM {{a}}")]
        ),
        "a refers back to itself through b and c."
    );
}

#[test]
fn a_body_must_be_one_query() {
    let body = |kind, text| refusal(kind, "SELECT * FROM {{a}}", &[("a", text)]);
    assert_eq!(body(PG, "  -- nothing\n"), "a is empty.");
    assert_eq!(body(PG, "SELECT 1; SELECT 2"), "a holds 2 statements. A reference needs one query.");
    for text in [
        "DELETE FROM t RETURNING *",
        "SHOW search_path",
        "EXPLAIN SELECT 1",
        "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
        "SELECT * INTO u FROM t",
    ] {
        assert_eq!(
            body(PG, text),
            "a is not a query. A reference needs one SELECT, WITH, VALUES, or TABLE query.",
            "{text}"
        );
    }
    assert_eq!(body(MS, ""), "a is empty.");
    assert_eq!(body(MS, "SELECT 1\nGO\nSELECT 2"), "a holds 2 batches. A reference needs one query.");
    assert_eq!(body(MS, "SELECT 1 SELECT 2"), "a holds more than one statement. A reference needs one query.");
    for text in ["UPDATE t SET n = 1", "SELECT n INTO #x FROM t", "EXEC sp_who", "VALUES (1)"] {
        assert_eq!(body(MS, text), "a is not a query. A reference needs one SELECT or WITH query.", "{text}");
    }
    assert!(run(MS, "SELECT * FROM {{a}}", &[("a", "SELECT 1;")]).is_ok());
}

#[test]
fn a_title_must_fit_an_identifier() {
    let fits = "x".repeat(59);
    assert!(run(PG, &format!("SELECT * FROM {{{{{fits}}}}}"), &[(&fits, "SELECT 1")]).is_ok());
    let long = "x".repeat(60);
    assert_eq!(
        refusal(PG, &format!("SELECT * FROM {{{{{long}}}}}"), &[(&long, "SELECT 1")]),
        format!("The title {long} is too long to reference. Keep it to 59 bytes.")
    );
    let long = "x".repeat(125);
    assert_eq!(
        refusal(MS, &format!("SELECT * FROM {{{{{long}}}}}"), &[(&long, "SELECT 1")]),
        format!("The title {long} is too long to reference. Keep it to 124 characters.")
    );
}

#[test]
fn only_queries_and_dml_can_hold_a_reference() {
    for text in
        ["CREATE TABLE t AS SELECT * FROM {{a}}", "EXPLAIN SELECT * FROM {{a}}", "COPY (SELECT * FROM {{a}}) TO STDOUT"]
    {
        assert_eq!(
            refusal(PG, text, &[A]),
            "A reference works only in SELECT, WITH, VALUES, TABLE, INSERT, UPDATE, DELETE, and MERGE statements.",
            "{text}"
        );
    }
    assert_eq!(
        refusal(MS, "DECLARE c CURSOR FOR SELECT * FROM {{a}}", &[A]),
        "A reference works only in SELECT, WITH, INSERT, UPDATE, DELETE, and MERGE statements."
    );
    assert_eq!(refusal(MS, "CREATE VIEW v AS SELECT * FROM {{a}}", &[A]), MODULE);
    assert_eq!(refusal(MS, "CREATE OR ALTER PROCEDURE p AS SELECT * FROM {{a}}", &[A]), MODULE);
}

#[test]
fn a_cte_name_the_statement_already_uses_is_refused() {
    assert_eq!(
        refusal(PG, "WITH \"{{a}}\" AS (SELECT 2) SELECT * FROM {{a}} x", &[A]),
        "This statement already has a CTE named {{a}}."
    );
    assert_eq!(
        refusal(
            PG,
            "WITH RECURSIVE orders AS (SELECT 1 AS n) SELECT * FROM orders, {{a}} x",
            &[("a", "SELECT * FROM Orders")]
        ),
        "a reads orders, which this WITH RECURSIVE also defines. Rename that CTE."
    );
    assert!(
        run(
            PG,
            "WITH RECURSIVE orders AS (SELECT 1 AS n) SELECT * FROM orders, {{a}} x",
            &[("a", "SELECT o.orders FROM public.orders o")]
        )
        .is_ok()
    );
    assert!(
        run(PG, "WITH orders AS (SELECT 1 AS n) SELECT * FROM orders, {{a}} x", &[("a", "SELECT * FROM orders")])
            .is_ok()
    );
}

#[test]
fn a_reference_must_read_the_same_whatever_standard_conforming_strings_is() {
    assert_eq!(refusal(PG, "SELECT 'a\\' || {{a}} || '", &[A]), STRINGS);
    assert!(run(PG, "SELECT E'a\\'' AS s, n FROM {{a}} x", &[A]).is_ok());
}

#[test]
fn sql_server_ends_the_statement_before_a_new_with() {
    assert_eq!(
        one(MS, "DECLARE @n int = 1\nSELECT * FROM {{a}} x WHERE x.n = @n", &[A]),
        "DECLARE @n int = 1\n;WITH [{{a}}] AS (\nSELECT 1 AS n\n)\nSELECT * FROM [{{a}}] x WHERE x.n = @n"
    );
    assert_eq!(
        one(MS, "SELECT 1;\nSELECT * FROM {{a}} x", &[A]),
        "SELECT 1;\nWITH [{{a}}] AS (\nSELECT 1 AS n\n)\nSELECT * FROM [{{a}}] x"
    );
    assert_eq!(
        one(MS, "IF 1 = 1\nBEGIN\n  SELECT * FROM {{a}} x\nEND", &[A]),
        "IF 1 = 1\nBEGIN\n  ;WITH [{{a}}] AS (\nSELECT 1 AS n\n)\nSELECT * FROM [{{a}}] x\nEND"
    );
    assert_eq!(
        one(MS, "SELECT * FROM {{a}} x\nSELECT * FROM {{b}} y", &[A, ("b", "SELECT 2 AS n")]),
        "WITH [{{a}}] AS (\nSELECT 1 AS n\n)\nSELECT * FROM [{{a}}] x\n;WITH [{{b}}] AS (\nSELECT 2 AS n\n)\nSELECT * FROM [{{b}}] y"
    );
    assert!(
        one(MS, "SELECT 1\n;WITH t AS (SELECT * FROM {{a}}) SELECT * FROM t", &[A])
            .starts_with("SELECT 1\n;WITH [{{a}}] AS (")
    );
}

#[test]
fn sql_server_refuses_a_reference_in_a_statement_that_if_else_or_while_governs() {
    for text in [
        "IF 1 = 1 SELECT * FROM {{a}}",
        "IF 1 = 1 SELECT 1 ELSE SELECT * FROM {{a}}",
        "WHILE 1 = 0\n  INSERT INTO t SELECT * FROM {{a}}",
    ] {
        assert_eq!(refusal(MS, text, &[A]), CONTROL, "{text}");
    }
    assert!(run(MS, "IF 1 = 1 SELECT 1\nSELECT * FROM {{a}} x", &[A]).is_ok());
}

#[test]
fn sql_server_hoists_a_body_with_list_ahead_of_its_cte() {
    let pairs = [("a", "WITH big AS (SELECT n FROM t WHERE n > 1) SELECT n FROM big;")];
    assert_eq!(
        one(MS, "SELECT * FROM {{a}} x", &pairs),
        "WITH big AS (SELECT n FROM t WHERE n > 1),\n[{{a}}] AS (\nSELECT n FROM big\n)\nSELECT * FROM [{{a}}] x"
    );
    let pairs =
        [("a", "WITH t AS (SELECT 1 AS n) SELECT n FROM t"), ("b", "WITH t AS (SELECT 2 AS n) SELECT n FROM t")];
    let clash = "a defines the CTE t, and this statement also reads or defines t. Rename the CTE in a.";
    assert_eq!(refusal(MS, "SELECT * FROM {{a}} x JOIN dbo.u ON 1 = 1 JOIN T ON T.n = x.n", &pairs), clash);
    assert_eq!(refusal(MS, "SELECT * FROM {{a}} x, {{b}} y", &pairs), clash);
    assert_eq!(refusal(MS, "WITH t AS (SELECT 3 AS n) SELECT * FROM {{a}} x", &pairs), clash);
    assert!(
        run(MS, "SELECT t.n, x.t FROM {{a}} t JOIN dbo.t x ON 1 = 1\nSELECT * FROM t", &pairs).is_ok(),
        "an alias, a qualified table, or another statement cannot be shadowed"
    );
    assert_eq!(
        refusal(MS, "SELECT * FROM {{a}} x", &[("a", "WITH XMLNAMESPACES ('urn:x' AS x) SELECT 1 AS n")]),
        "a starts with a WITH list this app cannot read."
    );
}

#[test]
fn sql_server_drops_a_body_order_by_that_means_nothing_in_a_cte() {
    let body = |text: &str| {
        one(MS, "SELECT * FROM {{a}} x", &[("a", text)])
            .split_once(" AS (\n")
            .unwrap()
            .1
            .split_once("\n)\n")
            .unwrap()
            .0
            .to_owned()
    };
    assert_eq!(body("SELECT n FROM t ORDER BY n DESC"), "SELECT n FROM t");
    assert_eq!(body("SELECT n FROM t UNION SELECT n FROM u ORDER BY 1;"), "SELECT n FROM t UNION SELECT n FROM u");
    assert_eq!(body("WITH b AS (SELECT TOP 1 n FROM t ORDER BY n) SELECT n FROM b ORDER BY n"), "SELECT n FROM b");
    for kept in [
        "SELECT TOP 5 n FROM t ORDER BY n",
        "SELECT n FROM t ORDER BY n OFFSET 0 ROWS",
        "SELECT n FROM t ORDER BY n FOR XML PATH('')",
        "SELECT n, ROW_NUMBER() OVER (ORDER BY n) AS r FROM t",
    ] {
        assert_eq!(body(kept), kept);
    }
    assert!(
        one(PG, "SELECT * FROM {{a}} x", &[("a", "SELECT n FROM t ORDER BY n")])
            .contains("SELECT n FROM t ORDER BY n\n)")
    );
}

#[test]
fn sql_server_refuses_what_a_cte_cannot_hold_or_tell_apart() {
    let hint = "a ends with an OPTION hint, which SQL Server does not allow inside a CTE. Move the hint to the statement that references a.";
    for text in [
        "SELECT n FROM t ORDER BY n OPTION (RECOMPILE)",
        "SELECT n FROM t OPTION (MAXDOP 1)",
        "WITH b AS (SELECT n FROM t) SELECT n FROM b OPTION (RECOMPILE)",
    ] {
        assert_eq!(refusal(MS, "SELECT * FROM {{a}} x", &[("a", text)]), hint, "{text}");
    }
    assert!(
        run(MS, "SELECT * FROM {{a}} x OPTION (RECOMPILE)", &[("a", "SELECT n FROM t")]).is_ok(),
        "the referencing statement keeps its own hint"
    );
    let cased = [("a", "SELECT 1 AS n"), ("A", "SELECT n FROM {{a}}")];
    let clash = "a and A differ only in case, which SQL Server can read as one name. Rename one.";
    assert_eq!(refusal(MS, "SELECT * FROM {{A}} x", &cased), clash);
    assert_eq!(refusal(MS, "SELECT * FROM {{a}} x, {{A}} y", &[("a", "SELECT 1 AS n"), ("A", "SELECT 2 AS n")]), clash);
    assert!(run(PG, "SELECT * FROM {{A}} x", &cased).is_ok(), "PostgreSQL keeps quoted names apart by case");
}

#[test]
fn formatting_keeps_a_reference_as_written() {
    let format = |kind, text| crate::text::format_edit(text, RunTarget::All, kind).unwrap().insert;
    assert_eq!(
        format(PG, "select * from {{ revenue by region }} r where r.total > 10"),
        "SELECT *\nFROM {{ revenue by region }} r\nWHERE r.total > 10"
    );
    assert_eq!(format(MS, "select * from {{ revenue by region }} r"), "SELECT *\nFROM {{ revenue by region }} r");
}

#[test]
fn cell_references_are_utf16_ranges_around_the_braces() {
    assert_eq!(
        cell_references("SELECT '😀', {{ a }}", PG),
        [CellReference { range: DocRange { from: DocOffset(13), to: DocOffset(20) }, name: "a".into() }]
    );
    assert_eq!(cell_references("SELECT [{{a}}], {{b}}", MS).into_iter().map(|r| r.name).collect::<Vec<_>>(), ["b"]);
}

#[test]
fn completion_offers_titles_inside_an_open_reference() {
    let at = |kind, text: &str, cursor: usize| completion_context(text, DocOffset(cursor as u32), kind);
    let reference = |from: u32| CompletionContext::Reference { from: DocOffset(from) };
    assert_eq!(at(PG, "SELECT * FROM {{rev", 19), reference(16));
    assert_eq!(at(PG, "SELECT * FROM {{  rev", 21), reference(18));
    assert_eq!(at(PG, "SELECT * FROM {{", 16), reference(16));
    assert_eq!(at(PG, "SELECT * FROM {{revenue}} r", 19), reference(16));
    assert_eq!(at(PG, "SELECT * FROM {{bob's", 21), reference(16));
    assert_eq!(at(PG, "SELECT 'é' FROM {{r", 19), reference(18));
    assert_eq!(at(MS, "SELECT * FROM {{rev", 19), reference(16));
    for (kind, text, cursor) in [
        (PG, "SELECT * FROM {{revenue}} ", 26),
        (PG, "SELECT '{{rev", 13),
        (PG, "-- {{rev", 8),
        (PG, "{{a\nSELECT ", 11),
        (MS, "SELECT * FROM [{{rev", 20),
        (PG, "SELECT * FROM {", 15),
    ] {
        assert!(!matches!(at(kind, text, cursor), CompletionContext::Reference { .. }), "{text:?}");
    }
}
