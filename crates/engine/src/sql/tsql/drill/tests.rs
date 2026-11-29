use super::*;

/// A key column's result type and its value in the clicked row.
type Value<'a> = (&'a str, Option<&'a str>);

fn drill(sql: &str, values: &[Value<'_>]) -> Result<String, Refusal> {
    let plan = plan(sql)?;
    assert_eq!(plan.columns().count(), values.len(), "one value per key in {sql}");
    let types: Vec<&str> = values.iter().map(|(t, _)| *t).collect();
    let values: Vec<Option<String>> = values.iter().map(|(_, v)| v.map(str::to_owned)).collect();
    plan.sql(&types, &values, "Untitled-1.sql")
}

fn text(value: &str) -> Value<'_> {
    ("nvarchar", Some(value))
}

fn columns(sql: &str) -> Vec<u16> {
    plan(sql).unwrap_or_else(|e| panic!("{sql}: {e}")).columns().collect()
}

#[test]
fn a_grouped_select_becomes_the_rows_of_its_group() {
    let cases: &[(&str, &[Value<'_>], &str)] = &[
        (
            "SELECT c.region, COUNT(*) FROM dbo.orders o JOIN dbo.customers c ON c.id = o.customer_id GROUP BY c.region",
            &[text("Europe")],
            "-- Rows behind Europe in Untitled-1.sql\nSELECT *\nFROM dbo.orders o JOIN dbo.customers c ON c.id = o.customer_id\nWHERE (c.region) = N'Europe'",
        ),
        (
            "select top (5) percent with ties [status], count(*) as n from orders where total > 10 group by [status] having count(*) > 1 order by 2 desc",
            &[text("paid")],
            "-- Rows behind paid in Untitled-1.sql\nSELECT *\nFROM orders\nWHERE (total > 10)\n  AND ([status]) = N'paid'",
        ),
        (
            "SELECT status, COUNT(*) FROM orders GROUP BY status ORDER BY 2 OFFSET 1 ROWS FETCH NEXT 2 ROWS ONLY;",
            &[("nvarchar", None)],
            "-- Rows behind NULL in Untitled-1.sql\nSELECT *\nFROM orders\nWHERE (status) IS NULL",
        ),
        (
            ";WITH paid AS (SELECT * FROM dbo.orders WHERE status = N'paid') SELECT DISTINCT CAST(created_at AS date) AS [day], SUM(total) FROM paid GROUP BY CAST(created_at AS DATE)",
            &[("date", Some("2026-03-01"))],
            "-- Rows behind 2026-03-01 in Untitled-1.sql\nWITH paid AS (SELECT * FROM dbo.orders WHERE status = N'paid')\nSELECT *\nFROM paid\nWHERE (CAST(created_at AS date)) = CONVERT(date, N'2026-03-01', 23)",
        ),
        (
            "SELECT n = COUNT(*), bucket = DATEADD(month, DATEDIFF(month, 0, created_at), 0) FROM orders WITH (NOLOCK) GROUP BY DATEADD(MONTH, DATEDIFF(MONTH, 0, created_at), 0)",
            &[("datetime", Some("2026-01-01 00:00:00.000"))],
            "-- Rows behind 2026-01-01 00:00:00.000 in Untitled-1.sql\nSELECT *\nFROM orders WITH (NOLOCK)\nWHERE (DATEADD(month, DATEDIFF(month, 0, created_at), 0)) = CONVERT(datetime, N'2026-01-01 00:00:00.000', 121)",
        ),
    ];
    for (sql, values, want) in cases {
        assert_eq!(drill(sql, values).as_deref(), Ok(*want), "{sql}");
    }
}

#[test]
fn a_with_prefix_and_comments_stay_as_written() {
    let sql = "-- revenue by month\nWITH paid (id, total, month) AS (SELECT id, total, MONTH(created_at) FROM dbo.orders /* GROUP BY 1 */), x AS (SELECT 1 AS one)\n\
                   SELECT p.month, /* the total */ SUM(p.total)\n\
                   FROM paid p -- only paid\n\
                   WHERE p.note <> N'FROM t GROUP BY x' -- a string that looks like SQL\n\
                   GROUP BY p.month";
    assert_eq!(
        drill(sql, &[("int", Some("3"))]).unwrap(),
        "-- Rows behind 3 in Untitled-1.sql\n\
             WITH paid (id, total, month) AS (SELECT id, total, MONTH(created_at) FROM dbo.orders /* GROUP BY 1 */), x AS (SELECT 1 AS one)\n\
             SELECT *\n\
             FROM paid p -- only paid\n\
             WHERE (p.note <> N'FROM t GROUP BY x' -- a string that looks like SQL\n)\n  \
             AND (p.month) = 3"
    );
}

#[test]
fn every_group_key_picks_the_rows() {
    let sql = "SELECT a, b, COUNT(*) FROM t GROUP BY a, b";
    assert_eq!(columns(sql), [0, 1]);
    assert_eq!(
        drill(sql, &[text("x"), ("int", None)]).unwrap(),
        "-- Rows behind x, NULL in Untitled-1.sql\nSELECT *\nFROM t\nWHERE (a) = N'x'\n  AND (b) IS NULL"
    );
    assert_eq!(columns("SELECT COUNT(*), b, a FROM t GROUP BY a, b, a"), [2, 1], "a repeated key compares once");
    assert_eq!(
        columns("SELECT SUM(x) total, UPPER(name) up FROM t GROUP BY upper(name)"),
        [1],
        "built-ins in any case"
    );
    assert_eq!(columns("SELECT [t].[Region] r, COUNT(*) FROM t GROUP BY \"Region\""), [0], "brackets and quotes alike");
    assert_eq!(columns("SELECT t.region, COUNT(*) FROM t GROUP BY region"), [0], "a bare key names the same column");
    assert_eq!(columns("SELECT region, COUNT(*) FROM t GROUP BY t.region"), [0]);
    assert_eq!(columns("SELECT CONVERT(DATE, x), COUNT(*) FROM t GROUP BY convert(date, x)"), [0]);
    assert_eq!(columns("SELECT YEAR(d) AS 'year', COUNT(*) FROM t GROUP BY YEAR(d)"), [0], "a string alias");
    assert_eq!(
        columns("SELECT COUNT(*), x COLLATE Latin1_General_BIN2 FROM t GROUP BY x COLLATE Latin1_General_BIN2"),
        [1]
    );
    assert_eq!(columns("SELECT CURRENT_TIMESTAMP now, x, COUNT(*) FROM t GROUP BY x"), [1]);
}

#[test]
fn a_name_differing_only_in_case_is_not_the_same_key() {
    assert_eq!(plan("SELECT Region, COUNT(*) FROM t GROUP BY region").map(|_| ()), Err(Refusal::NotSelected));
    assert_eq!(plan("SELECT t.Region, COUNT(*) FROM t GROUP BY region").map(|_| ()), Err(Refusal::NotSelected));
}

#[test]
fn each_value_is_a_literal_of_its_column_type() {
    let sql = "SELECT k, COUNT(*) FROM t GROUP BY k";
    let cases: &[(&str, &str, &str)] = &[
        ("nvarchar", "O'Brien 旅", "N'O''Brien 旅'"),
        ("varchar", "O'Brien", "'O''Brien'"),
        ("int", "-12", "-12"),
        ("integer", "7", "7"),
        ("bigint", "9223372036854775807", "9223372036854775807"),
        ("bit", "1", "1"),
        ("decimal", "-0.50", "-0.50"),
        ("money", "125.5000", "CONVERT(money, N'125.5000')"),
        ("float", "0.1", "CAST(3602879701896397 AS float) * POWER(CAST(2 AS float), -55)"),
        ("real", "3.4", "CAST(CAST(7130317 AS float) * POWER(CAST(2 AS float), -21) AS real)"),
        ("datetime2", "2024-01-02 03:04:05.1234567", "CONVERT(datetime2, N'2024-01-02 03:04:05.1234567', 121)"),
        (
            "datetimeoffset",
            "2024-01-02 03:04:05.1234567+02:00",
            "CONVERT(datetimeoffset, N'2024-01-02 03:04:05.1234567+02:00', 121)",
        ),
        ("time", "03:04:05.1234567", "CONVERT(time, N'03:04:05.1234567', 121)"),
        (
            "uniqueidentifier",
            "abcd1234-5678-90ab-cdef-1234567890ab",
            "CONVERT(uniqueidentifier, N'abcd1234-5678-90ab-cdef-1234567890ab')",
        ),
        ("varbinary", "0xDEAD", "CONVERT(varbinary(max), N'0xDEAD', 1)"),
    ];
    for (display, value, want) in cases {
        let out = drill(sql, &[(display, Some(value))]).unwrap();
        assert!(out.ends_with(&format!("WHERE (k) = {want}")), "{display}: {out}");
    }
    assert_eq!(drill(sql, &[("int", Some("1; DROP TABLE t"))]), Err(Refusal::KeyValue));
    assert_eq!(drill(sql, &[("varbinary", Some("DEAD"))]), Err(Refusal::KeyValue));
    for display in ["sql_variant", "clr", "xml", "null"] {
        assert_eq!(comparable(display), Err(Refusal::KeyType(display.into())));
        assert_eq!(drill(sql, &[(display, Some("x"))]), Err(Refusal::KeyType(display.into())));
    }
    assert_eq!(
        drill(sql, &[("sql_variant", None)]).unwrap().lines().last(),
        Some("WHERE (k) IS NULL"),
        "NULL needs no literal"
    );
}

#[test]
fn a_varchar_value_outside_ascii_is_refused() {
    let sql = "SELECT k, COUNT(*) FROM t GROUP BY k";
    for value in ["Ω", "Straße", "é", "旅", "a\u{a0}b"] {
        assert_eq!(drill(sql, &[("varchar", Some(value))]), Err(Refusal::NonAscii), "{value}");
        assert!(drill(sql, &[("nvarchar", Some(value))]).is_ok(), "{value}");
    }
    assert!(drill(sql, &[("varchar", Some("~ ?\t"))]).unwrap().ends_with("= '~ ?\t'"));
}

#[test]
fn a_float_is_written_as_its_exact_binary_value() {
    let sql = "SELECT k, COUNT(*) FROM t GROUP BY k";
    let last = |display: &str, value: &str| {
        drill(sql, &[(display, Some(value))]).map(|out| out.rsplit_once("= ").unwrap().1.to_owned())
    };
    // `CONVERT(float, N'31722300588172750')` gives 0x435C2CD0EA810973, not this double.
    assert_eq!(f64::from_bits(0x435C_2CD0_EA81_0974).to_string(), "31722300588172750");
    let cases: &[(&str, &str, &str)] = &[
        ("float", "31722300588172750", "CAST(1982643786760797 AS float) * POWER(CAST(2 AS float), 4)"),
        ("float", "1", "CAST(1 AS float)"),
        ("float", "-3", "CAST(-3 AS float)"),
        ("float", "1024", "CAST(1 AS float) * POWER(CAST(2 AS float), 10)"),
        ("float", "0", "CAST(0 AS float)"),
        ("float", "-0", "-CAST(0 AS float)"),
        ("float", &f64::from_bits(1).to_string(), "CAST(1 AS float) * POWER(CAST(2 AS float), -1074)"),
        ("float", &f64::MIN_POSITIVE.to_string(), "CAST(1 AS float) * POWER(CAST(2 AS float), -1022)"),
        ("float", &f64::MAX.to_string(), "CAST(9007199254740991 AS float) * POWER(CAST(2 AS float), 971)"),
        ("float", &f64::MIN.to_string(), "CAST(-9007199254740991 AS float) * POWER(CAST(2 AS float), 971)"),
        ("real", "-0", "CAST(-CAST(0 AS float) AS real)"),
        ("real", "0.1", "CAST(CAST(13421773 AS float) * POWER(CAST(2 AS float), -27) AS real)"),
        ("real", &f32::MAX.to_string(), "CAST(CAST(16777215 AS float) * POWER(CAST(2 AS float), 104) AS real)"),
    ];
    for (display, value, want) in cases {
        assert_eq!(last(display, value).as_deref(), Ok(*want), "{display} {value}");
    }
    for (display, value) in [
        ("float", "0.10000000000000001"),
        ("float", "1e5"),
        ("float", "inf"),
        ("float", "NaN"),
        ("float", "1; DROP TABLE t"),
        ("real", "0.1000000001"),
        ("real", "1e39"),
    ] {
        assert_eq!(last(display, value), Err(Refusal::KeyValue), "{display} {value}");
    }
}

#[test]
fn a_key_of_the_time_or_the_session_is_refused() {
    for key in [
        "GETDATE()",
        "getutcdate()",
        "SYSDATETIME()",
        "SYSUTCDATETIME()",
        "SYSDATETIMEOFFSET()",
        "CURRENT_TIMESTAMP",
        "CURRENT_DATE",
        "CURRENT_USER",
        "SESSION_USER",
        "SYSTEM_USER",
        "USER",
        "DATEDIFF(day, d, GETDATE())",
        "CASE WHEN d < SYSDATETIME() THEN 1 ELSE 0 END",
    ] {
        let sql = format!("SELECT {key}, COUNT(*) FROM t GROUP BY {key}");
        assert_eq!(plan(&sql).map(|_| ()), Err(Refusal::Unreproducible), "{sql}");
    }
    for (key, refusal) in [
        ("NEWID()", Refusal::Unvetted),
        ("NEWSEQUENTIALID()", Refusal::Unvetted),
        ("RAND()", Refusal::Unvetted),
        ("CRYPT_GEN_RANDOM(4)", Refusal::Unvetted),
        ("USER_NAME()", Refusal::Unvetted),
        ("SUSER_SNAME()", Refusal::Unvetted),
        ("HOST_NAME()", Refusal::Unvetted),
        ("APP_NAME()", Refusal::Unvetted),
        ("CONTEXT_INFO()", Refusal::Unvetted),
        ("SESSION_CONTEXT(N'k')", Refusal::Unvetted),
        ("DB_NAME()", Refusal::Unvetted),
        ("@@SPID", Refusal::Variable),
        ("@@LANGUAGE", Refusal::Variable),
    ] {
        let sql = format!("SELECT {key}, COUNT(*) FROM t GROUP BY {key}");
        assert_eq!(plan(&sql).map(|_| ()), Err(refusal), "{sql}");
    }
    for sql in [
        "WITH k AS (SELECT GETDATE() AS now, a FROM t) SELECT k.now, COUNT(*) FROM k GROUP BY k.now",
        "SELECT x.now, COUNT(*) FROM (SELECT SYSDATETIME() AS now FROM t) x GROUP BY x.now",
        "SELECT x.u, COUNT(*) FROM t CROSS APPLY (SELECT CURRENT_USER AS u) x GROUP BY x.u",
    ] {
        assert_eq!(plan(sql).map(|_| ()), Err(Refusal::Unreproducible), "{sql}");
    }
    // The WHERE runs again at the new cell's own time, as on PostgreSQL.
    let sql = "SELECT a, COUNT(*) FROM t WHERE d > DATEADD(day, -7, GETDATE()) AND u = CURRENT_USER GROUP BY a";
    assert_eq!(columns(sql), [0]);
    assert_eq!(columns("SELECT t.[user], t.getdate, COUNT(*) FROM t GROUP BY t.[user], t.getdate"), [0, 1]);
}

#[test]
fn select_into_never_reaches_the_plan() {
    let sql = "SELECT a, COUNT(*) AS n INTO dbo.x FROM t GROUP BY a";
    assert_eq!(super::super::rerun_refusal(sql), Some("The batch may write, so it does not run again."));
}

#[test]
fn the_comment_line_cannot_be_broken_out_of() {
    let sql = "SELECT name, COUNT(*) FROM t GROUP BY name";
    let out = drill(sql, &[text("a\nGO\r\nSELECT 1 --\u{2028}b")]).unwrap();
    assert_eq!(out.lines().next(), Some("-- Rows behind a GO SELECT 1 -- b in Untitled-1.sql"));
    assert_eq!(super::super::split_batches(&out).unwrap().len(), 1);
}

#[test]
fn the_drilled_sql_is_a_read_that_may_run_again() {
    let sql = "WITH x AS (SELECT * FROM dbo.orders) SELECT status, COUNT(*) FROM x WHERE total > 1 GROUP BY status";
    let out = drill(sql, &[text("it's INTO; DELETE")]).unwrap();
    assert_eq!(super::super::rerun_refusal(&out), None, "{out}");
}

#[test]
fn an_item_alias_is_read_only_where_it_is_certain() {
    let cases: &[(&str, &str)] = &[
        ("SELECT region r, COUNT(*) FROM t GROUP BY region", "(region)"),
        ("SELECT COUNT(*) n, c.region r FROM t c GROUP BY c.region", "(c.region)"),
        ("SELECT r = region, COUNT(*) FROM t GROUP BY region", "(region)"),
        ("SELECT 'r' = region, COUNT(*) FROM t GROUP BY region", "(region)"),
        ("SELECT CAST(x AS int) y, COUNT(*) FROM t GROUP BY CAST(x AS INT)", "(CAST(x AS int))"),
        (
            "SELECT CASE WHEN a > 1 THEN 'y' ELSE 'n' END, COUNT(*) FROM t GROUP BY CASE WHEN a > 1 THEN 'y' ELSE 'n' END",
            "(CASE WHEN a > 1 THEN 'y' ELSE 'n' END)",
        ),
        (
            "SELECT CASE WHEN a > 1 THEN 'y' END bucket, COUNT(*) FROM t GROUP BY CASE WHEN a > 1 THEN 'y' END",
            "(CASE WHEN a > 1 THEN 'y' END)",
        ),
        ("SELECT d AT TIME ZONE 'UTC', COUNT(*) FROM t GROUP BY d AT TIME ZONE 'UTC'", "(d AT TIME ZONE 'UTC')"),
        ("SELECT d AT TIME ZONE 'UTC' utc, COUNT(*) FROM t GROUP BY d AT TIME ZONE 'UTC'", "(d AT TIME ZONE 'UTC')"),
        ("SELECT 1 AS [from], a AS [group], COUNT(*) FROM t GROUP BY a", "(a)"),
    ];
    for (sql, want) in cases {
        let out = drill(sql, &[text("v")]).unwrap_or_else(|e| panic!("{sql}: {e}"));
        assert!(out.ends_with(&format!("{want} = N'v'")), "{sql}\n{out}");
    }
}

#[test]
fn a_query_that_cannot_be_rewritten_exactly_is_refused() {
    use Refusal::*;
    let cases: &[(&str, Refusal)] = &[
        ("SELECT a, COUNT(*) FROM t GROUP BY a UNION SELECT b, 1 FROM u GROUP BY b", SetOp),
        ("SELECT a, COUNT(*) FROM t GROUP BY a EXCEPT SELECT b, 1 FROM u", SetOp),
        ("SELECT a, COUNT(*) FROM t GROUP BY a INTERSECT SELECT b, 1 FROM u", SetOp),
        ("SELECT a, COUNT(*) FROM t GROUP BY ROLLUP (a)", GroupingSets),
        ("SELECT a, COUNT(*) FROM t GROUP BY CUBE (a)", GroupingSets),
        ("SELECT a, COUNT(*) FROM t GROUP BY GROUPING SETS ((a), ())", GroupingSets),
        ("SELECT a, COUNT(*) FROM t GROUP BY a WITH ROLLUP", GroupingSets),
        ("SELECT a, COUNT(*) FROM t GROUP BY a WITH CUBE", GroupingSets),
        ("SELECT a, COUNT(*) FROM t GROUP BY ()", GroupingSets),
        ("SELECT a, b, COUNT(*) FROM t GROUP BY (a, b)", GroupingSets),
        ("SELECT a, COUNT(*) FROM t GROUP BY ALL a", GroupByAll),
        ("SELECT a, COUNT(*) FROM t PIVOT (SUM(x) FOR m IN ([1], [2])) p GROUP BY a", Pivot),
        ("SELECT a, COUNT(*) FROM t UNPIVOT (v FOR m IN ([1], [2])) p GROUP BY a", Pivot),
        ("SELECT a, COUNT(*) FROM t GROUP BY a FOR XML PATH", For),
        ("SELECT a, COUNT(*) FROM t GROUP BY a FOR JSON AUTO", For),
        ("SELECT a, COUNT(*) FROM t GROUP BY a OPTION (MAXRECURSION 0)", Option),
        ("SELECT a, COUNT(*) FROM t GROUP BY a WINDOW w AS (ORDER BY a)", Window),
        ("SELECT a, COUNT(*) FROM t WHERE a = @a GROUP BY a", Variable),
        ("SELECT a, COUNT(*) FROM t WHERE b = @@SPID GROUP BY a", Variable),
        ("SELECT TOP (@n) a, COUNT(*) FROM t GROUP BY a", Variable),
        ("SELECT a, COUNT(*) FROM #t GROUP BY a", TempTable),
        ("SELECT a, COUNT(*) FROM [#t] GROUP BY a", TempTable),
        ("SELECT a, COUNT(*) FROM t WHERE dbo.f(a) = 1 GROUP BY a", Unvetted),
        ("SELECT dbo.f(a), COUNT(*) FROM t GROUP BY dbo.f(a)", Unvetted),
        ("SELECT a, COUNT(*) FROM tvf(1) GROUP BY a", Unvetted),
        ("SELECT a, COUNT(*) FROM t WHERE h.GetLevel() = 1 GROUP BY a", Unvetted),
        ("SELECT a, COUNT(*) FROM t WHERE geography::Point(1, 2, 4326) IS NOT NULL GROUP BY a", Unvetted),
        ("SELECT a, COUNT(*) FROM t WHERE [f](a) = 1 GROUP BY a", Unvetted),
        ("SELECT a, COUNT(*) FROM t CROSS APPLY dbo.f(t.x) GROUP BY a", Unvetted),
        ("SELECT a, COUNT(*) FROM t TABLESAMPLE (10 PERCENT) GROUP BY a", Sample),
        ("SELECT a, COUNT(*) FROM t TABLESAMPLE SYSTEM (100 ROWS) REPEATABLE (1) GROUP BY a", Sample),
        ("WITH s AS (SELECT * FROM t TABLESAMPLE (5 PERCENT)) SELECT a, COUNT(*) FROM s GROUP BY a", Sample),
        ("SELECT *, COUNT(*) FROM t GROUP BY a", Star),
        ("SELECT t.*, a, COUNT(*) FROM t GROUP BY a", Star),
        ("SELECT a, COUNT(*) FROM t GROUP BY a, b", NotSelected),
        ("SELECT COUNT(*) FROM t GROUP BY a", NotSelected),
        ("SELECT a AS b, COUNT(*) FROM t GROUP BY a, b", AliasKey),
        ("SELECT UPPER(region) AS region, COUNT(*) FROM t GROUP BY region", AliasKey),
        ("SELECT region = UPPER(region), COUNT(*) FROM t GROUP BY region", AliasKey),
        ("SELECT CAST(d AS date) [Day], COUNT(*) FROM t GROUP BY day", AliasKey),
        ("SELECT a, COUNT(*) FROM t GROUP BY a; SELECT 1", Statements),
        ("SELECT a, COUNT(*) FROM t GROUP BY a SELECT 1", Statements),
        ("SELECT a, COUNT(*) FROM t WHERE a = 1 DELETE FROM t", Statements),
        ("SELECT a, COUNT(*) FROM t GROUP BY a\nGO\nSELECT 1", Statements),
        ("SET NOCOUNT ON; SELECT a, COUNT(*) FROM t GROUP BY a", Statements),
        ("DECLARE @x int = 1 SELECT a, COUNT(*) FROM t GROUP BY a", Statements),
        ("IF 1 = 1 SELECT a, COUNT(*) FROM t GROUP BY a", Statements),
        ("SELECT a, COUNT(*) FROM t WHERE (a = 1 GROUP BY a", Unclosed),
        ("SELECT a, COUNT(*) FROM t WHERE a = 1) GROUP BY a", Unclosed),
        ("SELECT a, COUNT(*) FROM t WHERE a = N'open GROUP BY a", Unclosed),
        ("SELECT a, COUNT(*) FROM [t GROUP BY a", Unclosed),
        ("SELECT a, COUNT(*) FROM t GROUP BY a /* open", Unclosed),
        ("SELECT a, COUNT(*) GROUP BY a", NoFrom),
        ("SELECT 1", NoFrom),
        ("SELECT a, b FROM t", NoGroupBy),
        ("SELECT a, b FROM t WHERE a > 1 ORDER BY 1", NoGroupBy),
        ("EXEC dbo.p", NotSelect),
        ("INSERT INTO t SELECT 1", NotSelect),
        ("WITH XMLNAMESPACES ('urn:x' AS x) SELECT a, COUNT(*) FROM t GROUP BY a", NotSelect),
        ("(SELECT a, COUNT(*) FROM t GROUP BY a)", NotSelect),
        ("", NotSelect),
    ];
    for (sql, want) in cases {
        assert_eq!(plan(sql).map(|_| ()).as_ref(), Err(want), "{sql}");
    }
    assert!(plan("SELECT a, b FROM t").unwrap_err().ungrouped());
    assert!(!plan("SELECT a, COUNT(*) FROM t GROUP BY ROLLUP (a)").unwrap_err().ungrouped());
}

#[test]
fn words_that_only_look_like_clauses_or_calls_are_read_in_place() {
    for sql in [
        "SELECT a, COUNT(*) FROM t FOR SYSTEM_TIME AS OF '2024-01-01' GROUP BY a",
        "SELECT a, COUNT(*) FROM t WHERE a IS DISTINCT FROM b GROUP BY a",
        "SELECT a, COUNT(*) FROM (VALUES (1), (2)) AS v(a) GROUP BY a",
        "SELECT a, COUNT(*) FROM t WHERE CAST(b AS decimal(10, 2)) > 1 AND CONVERT(nvarchar(20), c) <> N'x' GROUP BY a",
        "SELECT a, COUNT(*) FROM t WHERE EXISTS (SELECT 1 FROM u WHERE u.id IN (1, 2)) GROUP BY a",
        "SELECT a, COUNT(*), ROW_NUMBER() OVER (ORDER BY a) FROM t GROUP BY a",
        "SELECT a, COUNT(*) FROM t CROSS APPLY OPENJSON(t.doc) j GROUP BY a",
        "SELECT x.v, COUNT(*) FROM t CROSS APPLY (SELECT t.a AS v) x GROUP BY x.v",
        "SELECT x.v, COUNT(*) FROM t OUTER APPLY (SELECT TOP (1) u.v FROM u WHERE u.id = t.id) x GROUP BY x.v",
        "SELECT a, COUNT(*) FROM t WHERE LEFT(b, 1) = N'x' AND COALESCE(c, 0) > 0 GROUP BY a",
        "SELECT a, COUNT(*) FROM ##global GROUP BY a",
        "SELECT a, CASE WHEN COUNT(*) > 1 THEN 1 ELSE 0 END FROM t GROUP BY a",
        "SELECT [select], COUNT(*) FROM t GROUP BY [select]",
    ] {
        assert!(plan(sql).is_ok(), "{sql}: {:?}", plan(sql).map(|_| ()));
    }
}
