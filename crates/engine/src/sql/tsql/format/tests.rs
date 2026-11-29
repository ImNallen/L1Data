use super::*;
use crate::text::text_commands_never_panic::{env_or, random, texts};

fn format(text: &str) -> Result<String, Refusal> {
    super::format(text, LineEnding::of(text))
}

const CTES: &[(&str, &str)] = &[
    (
        "with c as (select id, n from t) select * from c",
        "WITH c AS (\n  SELECT id,\n    n\n  FROM t\n)\nSELECT *\nFROM c",
    ),
    (
        "with a (id) as (select 1), b as (select id from a) select b.id from b join a on a.id = b.id",
        "WITH a (id) AS (\n  SELECT 1\n),\nb AS (\n  SELECT id\n  FROM a\n)\nSELECT b.id\nFROM b\nJOIN a ON a.id = b.id",
    ),
    (
        "WITH c AS (SELECT id FROM t) UPDATE t SET n = 1 FROM t JOIN c ON c.id = t.id",
        "WITH c AS (\n  SELECT id\n  FROM t\n)\nUPDATE t\nSET n = 1\nFROM t\nJOIN c ON c.id = t.id",
    ),
    (
        "WITH c AS (SELECT id FROM t) DELETE FROM c WHERE id > 1",
        "WITH c AS (\n  SELECT id\n  FROM t\n)\nDELETE FROM c\nWHERE id > 1",
    ),
];

const JOINS: &[(&str, &str)] = &[
    (
        "select a.id from a inner join b on b.id = a.id left join c on c.id = a.id right outer join d on d.id = a.id full join e on e.id = a.id left outer join g on g.id = a.id and g.n = 1 cross join f",
        "SELECT a.id\nFROM a\nINNER JOIN b ON b.id = a.id\nLEFT JOIN c ON c.id = a.id\nRIGHT OUTER JOIN d ON d.id = a.id\nFULL JOIN e ON e.id = a.id\nLEFT OUTER JOIN g ON g.id = a.id\n  AND g.n = 1\nCROSS JOIN f",
    ),
    (
        "select o.id, l.n from dbo.orders o cross apply (select top (1) n from dbo.lines l where l.order_id = o.id order by n desc) l outer apply dbo.totals(o.id) t",
        "SELECT o.id,\n  l.n\nFROM dbo.orders o\nCROSS apply (\n  SELECT TOP (1) n\n  FROM dbo.lines l\n  WHERE l.order_id = o.id\n  ORDER BY n DESC\n) l\nOUTER apply dbo.totals(o.id) t",
    ),
];

const SUBQUERIES_IN: &[(&str, &str)] = &[
    (
        "select x.id from (select id from t where n > 1) as x where x.id in (select id from u) and exists (select 1 from v where v.id = x.id) and x.n = (select max(n) from w)",
        "SELECT x.id\nFROM (\n  SELECT id\n  FROM t\n  WHERE n > 1\n) AS x\nWHERE x.id IN (\n  SELECT id\n  FROM u\n)\n  AND EXISTS (\n    SELECT 1\n    FROM v\n    WHERE v.id = x.id\n  )\n  AND x.n = (\n    SELECT max(n)\n    FROM w\n  )",
    ),
    (
        "select v.a from (values (1), (2)) as v(a) where v.a not in (1, 2)",
        "SELECT v.a\nFROM (\n  VALUES (1),\n    (2)\n) AS v(a)\nWHERE v.a NOT IN (1, 2)",
    ),
];

const CASES: &[(&str, &str)] = &[(
    "select id, case status when 1 then N'open' when 2 then N'closed' end as label, case when total > 100 then case when vip = 1 then 'a' else 'b' end else 'c' end as tier from orders",
    "SELECT id,\n  CASE status\n    WHEN 1 THEN N'open'\n    WHEN 2 THEN N'closed'\n  END AS label,\n  CASE\n    WHEN total > 100 THEN CASE\n        WHEN vip = 1 THEN 'a'\n        ELSE 'b'\n      END\n    ELSE 'c'\n  END AS tier\nFROM orders",
)];

const MERGES: &[(&str, &str)] = &[
    (
        "merge into dbo.target with (holdlock) as t using dbo.source as s on t.id = s.id when matched and t.n <> s.n then update set n = s.n, changed = 1 when not matched by target then insert (id, n) values (s.id, s.n) when not matched by source then delete output $action, inserted.id, deleted.id;",
        "MERGE INTO dbo.target WITH (HOLDLOCK) AS t\nusing dbo.source AS s\nON t.id = s.id\nWHEN matched AND t.n <> s.n THEN\n  UPDATE SET n = s.n,\n    changed = 1\nWHEN NOT matched BY target THEN\n  INSERT (id, n)\n  VALUES (s.id, s.n)\nWHEN NOT matched BY source THEN\n  DELETE\noutput $action,\n  inserted.id,\n  deleted.id;",
    ),
    (
        "MERGE t USING (SELECT id FROM s) AS s ON t.id = s.id WHEN NOT MATCHED THEN INSERT DEFAULT VALUES OUTPUT inserted.id INTO @ids (id) OPTION (RECOMPILE);",
        "MERGE t\nUSING (\n  SELECT id\n  FROM s\n) AS s\nON t.id = s.id\nWHEN NOT MATCHED THEN\n  INSERT\n  DEFAULT VALUES\nOUTPUT inserted.id INTO @ids (id)\nOPTION (RECOMPILE);",
    ),
];

const CONTROL_FLOW: &[(&str, &str)] = &[
    (
        "if @n > 10 select 'big' else if @n > 0 select 'small' else select 'none'",
        "IF @n > 10\n  SELECT 'big'\nELSE IF @n > 0\n  SELECT 'small'\nELSE\n  SELECT 'none'",
    ),
    (
        "if exists (select 1 from t where id = @id) begin update t set n = n + 1 where id = @id; end else begin insert t (id, n) values (@id, 1); end",
        "IF EXISTS (\n  SELECT 1\n  FROM t\n  WHERE id = @id\n)\nBEGIN\n  UPDATE t\n  SET n = n + 1\n  WHERE id = @id;\nEND\nELSE\nBEGIN\n  INSERT t (id, n)\n  VALUES (@id, 1);\nEND",
    ),
    (
        "IF @a = 1 IF @b = 1 SELECT 1; ELSE SELECT 2; SELECT 3",
        "IF @a = 1\n  IF @b = 1\n    SELECT 1;\n  ELSE\n    SELECT 2;\nSELECT 3",
    ),
    (
        "begin declare @n int; set @n = 1; begin select @n end end",
        "BEGIN\n  DECLARE @n int;\n  SET @n = 1;\n  BEGIN\n    SELECT @n\n  END\nEND",
    ),
];

const VARIABLES: &[(&str, &str)] = &[(
    "declare @id int = 1, @name nvarchar(50) = N'Ada'; declare @t table (id int primary key, name nvarchar(50)); set nocount on; set @id += 1; set @name = (select top (1) name from dbo.people where id = @id)",
    "DECLARE @id int = 1,\n  @name nvarchar(50) = N'Ada';\nDECLARE @t TABLE (id int PRIMARY KEY, name nvarchar(50));\nSET nocount ON;\nSET @id += 1;\nSET @name = (\n  SELECT TOP (1) name\n  FROM dbo.people\n  WHERE id = @id\n)",
)];

const KEPT: &[(&str, &str)] = &[
    (
        "select top (10) percent with ties [order].[id], @x as v from dbo.[order] with (nolock, index(ix_order)) where name like N'%a%' order by id desc option (recompile, maxdop 1)",
        "SELECT TOP (10) PERCENT WITH ties [order].[id],\n  @x AS v\nFROM dbo.[order] WITH (nolock, INDEX(ix_order))\nWHERE name LIKE N'%a%'\nORDER BY id DESC\nOPTION (recompile, maxdop 1)",
    ),
    (
        "select id from t order by id desc offset @skip rows fetch next 10 rows only",
        "SELECT id\nFROM t\nORDER BY id DESC\noffset @skip rows\nFETCH next 10 rows only",
    ),
    (
        "select a from t union all select b from u except select c from v intersect select d from w",
        "SELECT a\nFROM t\nUNION ALL\nSELECT b\nFROM u\nEXCEPT\nSELECT c\nFROM v\nINTERSECT\nSELECT d\nFROM w",
    ),
    (
        "SELECT o.id, COUNT(*) AS n, ROW_NUMBER() OVER (PARTITION BY o.customer_id ORDER BY o.id) AS rn FROM dbo.orders AS o GROUP BY o.id, o.customer_id HAVING COUNT(*) > 1 AND SUM(o.qty) BETWEEN 1 AND 9",
        "SELECT o.id,\n  COUNT(*) AS n,\n  ROW_NUMBER() OVER (PARTITION BY o.customer_id ORDER BY o.id) AS rn\nFROM dbo.orders AS o\nGROUP BY o.id,\n  o.customer_id\nHAVING COUNT(*) > 1\n  AND SUM(o.qty) BETWEEN 1 AND 9",
    ),
    (
        "select geometry::Point(1, 2, 4326).STAsText(), $1.50, {{orders}}.id, 1a, 0x1G, a||b, -1, - -1, ~x, a - -b from {{orders}}",
        "SELECT geometry::Point(1, 2, 4326).STAsText(),\n  $1.50,\n  {{orders}}.id,\n  1a,\n  0x1G,\n  a || b,\n  -1,\n  - -1,\n  ~x,\n  a - -b\nFROM {{orders}}",
    ),
    (
        "select name, type, status, output, offset, matched from t order by offset",
        "SELECT name,\n  type,\n  status,\n  output,\n  offset,\n  matched\nFROM t\nORDER BY offset",
    ),
];

const DML: &[(&str, &str)] = &[
    (
        "insert into dbo.t (id,n) values (1,N'hello'),(2,@n);",
        "INSERT INTO dbo.t (id, n)\nVALUES (1, N'hello'),\n  (2, @n);",
    ),
    ("INSERT #t DEFAULT VALUES;", "INSERT #t\nDEFAULT VALUES;"),
    (
        "Insert dbo.t(id,n) Select id,n From dbo.s Where id>@id Order by id;",
        "INSERT dbo.t(id, n)\nSELECT id,\n  n\nFROM dbo.s\nWHERE id > @id\nORDER BY id;",
    ),
    (
        "update t set n=@n,id=id+1 output inserted.id from dbo.t t where id=2;",
        "UPDATE t\nSET n = @n,\n  id = id + 1\noutput inserted.id\nFROM dbo.t t\nWHERE id = 2;",
    ),
    (
        "DELETE TOP (5) FROM #t OUTPUT deleted.* WHERE id = @id;",
        "DELETE TOP (5) FROM #t\nOUTPUT deleted.*\nWHERE id = @id;",
    ),
    (
        "delete t from dbo.t t join dbo.s s on t.id=s.id where s.n=1;",
        "DELETE t\nFROM dbo.t t\nJOIN dbo.s s ON t.id = s.id\nWHERE s.n = 1;",
    ),
    (
        "update t set n=(select max(n) from s) delete from t insert t values (1) select * into #c from t",
        "UPDATE t\nSET n = (\n  SELECT max(n)\n  FROM s\n)\nDELETE FROM t\nINSERT t\nVALUES (1)\nSELECT *\nINTO #c\nFROM t",
    ),
];

const COMMENTED: &[(&str, &str)] = &[
    (
        "-- header\nselect  [旅]]人] ,N'go\nGO\nit''s', @value from [Sales].[T] /* keep\n GO */ where id=1 order by [旅]]人] desc; -- end\nGO -- separator\nselect  \"MixedCase\", lower(N'A') from #Temp;\n",
        "-- header\nSELECT [旅]]人],\n  N'go\nGO\nit''s',\n  @value\nFROM [Sales].[T] /* keep\n GO */\nWHERE id = 1\nORDER BY [旅]]人] DESC; -- end\nGO -- separator\nSELECT \"MixedCase\",\n  lower(N'A')\nFROM #Temp;\n",
    ),
    (
        "insert /* target */ into [旅]]人] values (N'😀',-1,1e-3,@旅); -- keep\nGO -- batch\nDELETE /* keep */ FROM #t WHERE n=-@n;",
        "INSERT /* target */ INTO [旅]]人]\nVALUES (N'😀', -1, 1e-3, @旅); -- keep\nGO -- batch\nDELETE /* keep */ FROM #t\nWHERE n = -@n;",
    ),
    (
        "-- load\ndeclare @n int = 1; -- counter\n\n/* main */\nselect a, -- first\n  b from t\nwhere a = 1\n  -- trailing\n\n\nupdate t set n = 2",
        "-- load\nDECLARE @n int = 1; -- counter\n\n/* main */\nSELECT a, -- first\n  b\nFROM t\nWHERE a = 1\n-- trailing\n\nUPDATE t\nSET n = 2",
    ),
];

const MODULE_SCRIPT: (&str, &str) = (
    "select  1\nGO\ncreate or alter procedure dbo.p as\nbegin\n  select   1 -- as written\nend\nGO\nselect  a,b from t",
    "SELECT 1\nGO\ncreate or alter procedure dbo.p as\nbegin\n  select   1 -- as written\nend\nGO\nSELECT a,\n  b\nFROM t",
);

fn groups() -> [&'static [(&'static str, &'static str)]; 10] {
    [CTES, JOINS, SUBQUERIES_IN, CASES, MERGES, CONTROL_FLOW, VARIABLES, KEPT, DML, COMMENTED]
}

/// Each batch's tokens, comments included, where only a reserved word away from a `.` may change case. It is
/// written apart from `signature`, so a change there cannot loosen what these tests hold the formatter to.
fn tokens_of(text: &str) -> Vec<Vec<(Kind, String)>> {
    split_batches(text)
        .unwrap()
        .iter()
        .map(|span| {
            let tokens = lex(span.text(text)).unwrap();
            let code: Vec<&Token<'_>> = tokens.iter().filter(|t| !t.comment()).collect();
            tokens
                .iter()
                .map(|t| {
                    let at = code.iter().position(|c| c.start == t.start);
                    let dotted = at.is_some_and(|k| {
                        k.checked_sub(1).is_some_and(|p| code[p].text == ".")
                            || code.get(k + 1).is_some_and(|n| n.text == ".")
                    });
                    let upper = t.text.to_ascii_uppercase();
                    let keyword = t.kind == Kind::Word && RESERVED.contains(&upper.as_str()) && !dotted;
                    (t.kind, if keyword { upper } else { t.text.to_owned() })
                })
                .collect()
        })
        .collect()
}

fn check(input: &str, expected: &str) {
    let formatted = format(input).unwrap_or_else(|e| panic!("{e:?} for {input:?}"));
    assert_eq!(formatted, expected, "{input:?}");
    assert_eq!(tokens_of(&formatted), tokens_of(input), "{input:?}");
    assert_eq!(format(&formatted).as_deref(), Ok(expected), "formatting twice: {input:?}");
}

#[test]
fn ctes_indent_each_body_and_start_the_statement_they_feed_on_its_own_line() {
    CTES.iter().for_each(|(i, e)| check(i, e));
}

#[test]
fn each_join_and_apply_starts_a_line_and_its_on_conditions_break_at_and() {
    JOINS.iter().for_each(|(i, e)| check(i, e));
}

#[test]
fn subqueries_in_from_where_in_and_exists_indent_inside_their_parentheses() {
    SUBQUERIES_IN.iter().for_each(|(i, e)| check(i, e));
}

#[test]
fn case_puts_each_branch_on_its_own_line() {
    CASES.iter().for_each(|(i, e)| check(i, e));
}

#[test]
fn merge_puts_each_when_on_a_line_and_indents_its_action() {
    MERGES.iter().for_each(|(i, e)| check(i, e));
}

#[test]
fn if_else_and_begin_end_indent_their_statements() {
    CONTROL_FLOW.iter().for_each(|(i, e)| check(i, e));
}

#[test]
fn declare_and_set_are_statements_of_their_own() {
    VARIABLES.iter().for_each(|(i, e)| check(i, e));
}

#[test]
fn top_offset_fetch_hints_options_and_glued_tokens_stay_intact() {
    KEPT.iter().for_each(|(i, e)| check(i, e));
}

#[test]
fn dml_lays_out_with_or_without_semicolons() {
    DML.iter().for_each(|(i, e)| check(i, e));
}

#[test]
fn comments_strings_go_lines_and_blank_lines_between_statements_stay() {
    COMMENTED.iter().for_each(|(i, e)| check(i, e));
}

#[test]
fn line_breaks_follow_each_batch_and_strings_keep_theirs() {
    let text = "select  a, 'x\ny' as b\r\nfrom t where a = 1\r\n\r\nupdate t set a = 1\r\nGO\r\nselect  1 from t";
    assert_eq!(
        format(text).as_deref(),
        Ok(
            "SELECT a,\r\n  'x\ny' AS b\r\nFROM t\r\nWHERE a = 1\r\n\r\nUPDATE t\r\nSET a = 1\r\nGO\r\nSELECT 1\r\nFROM t"
        )
    );
    assert_eq!(
        format("select  1\nfrom t\r\nGO\r\nselect  2\r\nfrom t").as_deref(),
        Ok("SELECT 1\nFROM t\r\nGO\r\nSELECT 2\r\nFROM t")
    );
}

#[test]
fn a_module_batch_keeps_its_text_and_the_batches_around_it_format() {
    check(MODULE_SCRIPT.0, MODULE_SCRIPT.1);
    assert_eq!(format("ALTER VIEW v AS select  1"), Err(Refusal::OnlyModules));
    let shared = "select  1\nGO\nselect 1\nCREATE TRIGGER t ON x AFTER INSERT AS select  1";
    assert_eq!(
        format(shared).as_deref(),
        Ok("SELECT 1\nGO\nselect 1\nCREATE TRIGGER t ON x AFTER INSERT AS select  1")
    );
}

#[test]
fn unsupported_text_is_refused_with_its_reason() {
    let refusals: &[(&str, Refusal)] = &[
        ("BEGIN TRAN; UPDATE t SET a = 1; COMMIT", Refusal::Statement("BEGIN TRAN".into())),
        ("BEGIN TRY SELECT 1 END TRY BEGIN CATCH THROW; END CATCH", Refusal::Statement("BEGIN TRY".into())),
        ("EXEC dbo.p", Refusal::Statement("EXEC".into())),
        ("SELECT 1; THROW 50000, 'x', 1", Refusal::Statement("THROW".into())),
        ("WHILE @n > 0 SET @n -= 1", Refusal::Statement("WHILE".into())),
        ("CREATE TABLE t (id int)", Refusal::Statement("CREATE".into())),
        ("(SELECT 1) UNION (SELECT 2)", Refusal::Statement("(".into())),
        ("INSERT t EXEC dbo.p", Refusal::Incomplete),
        ("SELECT name FROM t FOR XML PATH('')", Refusal::Syntax("FOR".into())),
        ("DECLARE c CURSOR FOR SELECT 1", Refusal::Syntax("FOR".into())),
        ("SELECT * FROM t PIVOT (MAX(v) FOR k IN ([a])) p", Refusal::Syntax("PIVOT".into())),
        ("WITH XMLNAMESPACES ('urn:x' AS x) SELECT 1", Refusal::Syntax("WITH".into())),
        ("SELECT (1; UPDATE t SET x = 1)", Refusal::Syntax(";".into())),
        ("SELECT (SELECT 1 UPDATE t SET x = 1)", Refusal::Syntax("UPDATE".into())),
        ("ELSE SELECT 1", Refusal::Unmatched("ELSE")),
        ("BEGIN SELECT 1 ELSE SELECT 2 END", Refusal::Unmatched("ELSE")),
        ("SELECT 1 END", Refusal::Unmatched("END")),
        ("BEGIN SELECT 1", Refusal::Unbalanced),
        ("SELECT CASE WHEN a = 1 THEN 2", Refusal::Unbalanced),
        ("SELECT (CASE WHEN a = 1 THEN 2)", Refusal::Unbalanced),
        ("SELECT (1", Refusal::Unbalanced),
        ("SELECT 1)", Refusal::Unbalanced),
        ("IF @n = 1", Refusal::Incomplete),
        ("IF @n = 1 SELECT 1 ELSE", Refusal::Incomplete),
        ("IF SELECT 1", Refusal::Incomplete),
        ("UPDATE t", Refusal::Incomplete),
        ("INSERT INTO t; SELECT 1", Refusal::Incomplete),
        ("WITH c AS (SELECT 1)", Refusal::Incomplete),
        ("MERGE t USING s ON t.id = s.id WHEN MATCHED THEN", Refusal::Incomplete),
        ("SELECT $$pg$$", Refusal::Symbol("$".into())),
        ("SELECT a ? b", Refusal::Symbol("?".into())),
        ("SELECT\u{a0}1", Refusal::Whitespace),
        ("SELECT\u{2028}1", Refusal::Whitespace),
        ("SELECT a, go FROM t", Refusal::ChangesTokens),
        ("-- comments only", Refusal::NoBatch),
    ];
    for (text, refusal) in refusals {
        assert_eq!(format(text).as_ref(), Err(refusal), "{text:?}");
    }
    for text in ["SELECT 'open", "SELECT 1\nGO 2", "SELECT 1 /* open", ":setvar x 1\nSELECT 1"] {
        assert!(matches!(format(text), Err(Refusal::Lex(_))), "{text:?}");
    }
    assert_eq!(format(&format!("SELECT '{}'", "x".repeat(65_536))), Err(Refusal::TooLarge));
}

fn respaced(text: &str, next: &mut impl FnMut() -> u64) -> String {
    const SPACES: &[&str] = &[" ", "  ", "\t", "\n", "\r\n", " \n  "];
    const NEWLINES: &[&str] = &["\n", "\r\n", " \n\t"];
    let pick = |options: &[&'static str], n: u64| options[(n % options.len() as u64) as usize];
    let mut out = String::new();
    let mut at = 0;
    for span in split_batches(text).unwrap() {
        out.push_str(&text[at..span.start]);
        let batch = span.text(text);
        let mut end = 0;
        let mut after_line_comment = false;
        for t in lex(batch).unwrap() {
            let gap = &batch[end..t.start];
            out.push_str(if gap.is_empty() || breaks(gap) >= 2 {
                gap
            } else if after_line_comment {
                pick(NEWLINES, next())
            } else {
                pick(SPACES, next())
            });
            if t.kind == Kind::Word && reserved(t.text) {
                out.extend(
                    t.text.chars().map(|c| {
                        if next().is_multiple_of(2) { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() }
                    }),
                );
            } else {
                out.push_str(t.text);
            }
            after_line_comment = t.kind == Kind::LineComment;
            end = t.end;
        }
        at = span.end;
    }
    out.push_str(&text[at..]);
    out
}

/// `text` with each line break between its tokens written as `ending`.
fn with_line_ending(text: &str, ending: LineEnding) -> String {
    let mut out = String::new();
    let mut end = 0;
    for t in lex(text).unwrap() {
        out.push_str(&text[end..t.start].replace('\n', ending.text()));
        out.push_str(t.text);
        end = t.end;
    }
    out + &text[end..].replace('\n', ending.text())
}

/// Respaces every corpus text and changes the case of its reserved words. Each version must format to the
/// same tokens, and a text without comments to the same layout, since comments keep their own lines.
#[test]
fn any_spacing_or_keyword_case_formats_to_the_same_tokens_and_layout() {
    let mut next = random();
    let rounds = env_or("L1_DATA_FUZZ_ITERATIONS", 40usize);
    for &(text, expected) in groups().into_iter().flatten().chain([&MODULE_SCRIPT]) {
        let comments = lex(text).unwrap().iter().any(Token::comment);
        for _ in 0..rounds {
            let variant = respaced(text, &mut next);
            let formatted = format(&variant).unwrap_or_else(|e| panic!("{e:?} for {variant:?}"));
            assert_eq!(tokens_of(&formatted), tokens_of(&variant), "{variant:?}");
            if !comments {
                assert_eq!(formatted, with_line_ending(expected, LineEnding::of(&variant)), "{variant:?}");
            }
        }
    }
}

/// Replaces, inserts, and deletes random tokens in the corpus, so the formatter sees near-valid batches it has
/// no golden for. Whatever it accepts must keep every token and come back unchanged when formatted again.
#[test]
fn whatever_formats_keeps_every_token_and_formats_to_itself() {
    const EXTRA: &[&str] = &[
        "go", "\nGO\n", "--c\n", "/*c*/", "$", ";", "(", ")", ",", ".", "begin", "end", "else", "if", "case", "when",
        "then", "with", "as", "on", "select", "set", "matched", "output", "apply", "-", "'s'", "N'x'", "[a]]b]", "@v",
        "#t", "0x1", "1e3", "{{t}}", "::", "=", "||",
    ];
    let corpus: Vec<&str> = groups().into_iter().flatten().map(|(text, _)| *text).collect();
    let mut palette: Vec<String> = EXTRA.iter().map(|s| (*s).to_owned()).collect();
    for text in &corpus {
        palette.extend(lex(text).unwrap().iter().map(|t| t.text.to_owned()));
    }
    let mut next = random();
    let (mut accepted, mut tried) = (0, 0);
    let mutated = (0..env_or("L1_DATA_FUZZ_ITERATIONS", 4_000usize)).map(|_| {
        let tokens = lex(corpus[(next() % corpus.len() as u64) as usize]).unwrap();
        let mut parts: Vec<String> = tokens.iter().map(|t| t.text.to_owned()).collect();
        for _ in 0..=next() % 3 {
            let at = (next() % (parts.len() as u64 + 1)) as usize;
            let token = palette[(next() % palette.len() as u64) as usize].clone();
            match next() % 3 {
                0 if at < parts.len() => parts[at] = token,
                1 if at < parts.len() => drop(parts.remove(at)),
                _ => parts.insert(at, token),
            }
        }
        parts.join(if next().is_multiple_of(2) { " " } else { "\n" })
    });
    for text in mutated.chain(texts(2_000)) {
        tried += 1;
        let Ok(formatted) = format(&text) else {
            continue;
        };
        accepted += 1;
        assert_eq!(tokens_of(&formatted), tokens_of(&text), "{text:?}");
        assert_eq!(format(&formatted).as_ref(), Ok(&formatted), "formatting twice: {text:?}");
    }
    assert!(accepted * 10 > tried, "only {accepted} of {tried} texts formatted");
}

#[test]
fn reserved_words_are_sorted_for_binary_search() {
    assert!(RESERVED.is_sorted());
    assert!(reserved("select") && reserved("Try_Convert") && !reserved("matched") && !reserved("selec"));
}
