use super::super::keywords::NEVER_A_FUNCTION;
use super::*;
use DatabaseKind::{Postgres, SqlServer};

fn at(kind: DatabaseKind, marked: &str) -> Option<Scope> {
    let cursor = marked.find('|').expect("a | marks the cursor");
    let text = marked.replacen('|', "", 1);
    scope_at(&text, cursor, kind)
}

fn pg(marked: &str) -> Scope {
    at(Postgres, marked).unwrap_or_else(|| panic!("{marked:?} offers nothing"))
}

fn ms(marked: &str) -> Scope {
    at(SqlServer, marked).unwrap_or_else(|| panic!("{marked:?} offers nothing"))
}

fn table(schema: Option<&str>, name: &str) -> RelationSource {
    RelationSource::Table { schema: schema.map(str::to_owned), name: name.to_owned() }
}

fn refs(scope: &Scope) -> Vec<(Option<&str>, &RelationSource)> {
    scope.relations.iter().map(|r| (r.reference.as_deref(), &r.source)).collect()
}

fn named_columns(scope: &Scope) -> Vec<(Option<&str>, Vec<String>)> {
    let names = |r: &ScopeRelation| match &r.source {
        RelationSource::Derived { columns, .. } => {
            r.column_aliases.iter().chain(columns.iter().skip(r.column_aliases.len())).cloned().collect()
        }
        RelationSource::Table { .. } => r.column_aliases.clone(),
    };
    scope.relations.iter().map(|r| (r.reference.as_deref(), names(r))).collect()
}

#[test]
fn each_clause_expects_what_can_stand_there() {
    let cases: &[(&str, Expect)] = &[
        ("|", Expect::Keyword),
        ("sel|", Expect::Keyword),
        ("select |", Expect::Expression),
        ("select a, |", Expect::Expression),
        ("select * from |", Expect::Relation),
        ("select * from orders, |", Expect::Relation),
        ("select * from orders o join |", Expect::Relation),
        ("select * from orders o |", Expect::Keyword),
        ("select * from orders o left |", Expect::Keyword),
        ("select * from orders o join customers c on |", Expect::JoinCondition { target: 1 }),
        ("select * from orders o join customers c on c.id = |", Expect::Expression),
        ("select * from orders where |", Expect::Expression),
        ("select * from orders where a = 1 and |", Expect::Expression),
        ("select * from orders group |", Expect::Keyword),
        ("select * from orders group by |", Expect::Expression),
        ("select status from orders group by status having |", Expect::Expression),
        ("select * from orders order by |", Expect::Expression),
        ("insert into |", Expect::Relation),
        ("insert |", Expect::Keyword),
        ("update |", Expect::Relation),
        ("update orders set |", Expect::Expression),
        ("delete from orders where |", Expect::Expression),
        ("select * from orders as |", Expect::Alias),
    ];
    for (marked, expect) in cases {
        assert_eq!(pg(marked).expect, *expect, "{marked:?}");
    }
}

#[test]
fn keywords_name_the_clauses_that_can_follow() {
    assert_eq!(pg("|").keywords[..3], ["SELECT", "WITH", "INSERT INTO"]);
    assert_eq!(pg("select * from orders group |").keywords, ["BY"]);
    assert_eq!(pg("insert |").keywords, ["INTO"]);
    assert_eq!(pg("select * from orders o left |").keywords, ["JOIN", "OUTER JOIN"]);
    assert!(pg("select * from |").keywords.is_empty());
    let after_join = pg("select * from orders o join customers c |").keywords;
    assert_eq!(after_join[..2], ["ON", "USING"]);
    assert!(after_join.contains(&"WHERE") && after_join.contains(&"LIMIT"));
    let after_from = pg("select * from orders o |").keywords;
    assert!(!after_from.contains(&"ON"));
    assert!(after_from.contains(&"LEFT JOIN") && after_from.contains(&"GROUP BY"));
    let after_where = pg("select * from orders where a = 1 |").keywords;
    assert!(after_where.contains(&"AND") && after_where.contains(&"ORDER BY") && !after_where.contains(&"WHERE"));
    let after_order = pg("select * from orders order by id |").keywords;
    assert!(
        after_order.contains(&"DESC")
            && after_order.contains(&"LIMIT")
            && !after_order.contains(&"GROUP BY")
            && !after_order.contains(&"UNION")
    );
    assert_eq!(pg("update orders |").keywords, ["SET"]);
}

#[test]
fn functions_come_only_where_an_expression_can_stand() {
    assert!(pg("select date_|").functions.contains(&"date_trunc"));
    assert!(pg("select * from orders where |").functions.contains(&"date_part"));
    assert!(pg("select * from |").functions.is_empty());
    assert!(pg("|").functions.is_empty());
    assert!(ms("SELECT DATE|").functions.contains(&"DATEADD"));
}

#[test]
fn every_offered_built_in_is_called_by_its_bare_name() {
    let offered = pg("select |").functions;
    assert!(!offered.iter().any(|f| PG_TYPE_CALLS.contains(f)));
    let keywords: Vec<_> = offered.iter().filter(|f| NEVER_A_FUNCTION.contains(f)).collect();
    assert_eq!(keywords, [&"json_object"], "a keyword-named built-in needs quoting unless it has its own call syntax");
}

#[test]
fn the_word_being_typed_starts_the_replaced_range() {
    assert_eq!(pg("select * from ord|").from_byte, 14);
    assert_eq!(pg("select * from |").from_byte, 14);
    assert_eq!(pg("select o.cu| from orders o").from_byte, 9);
    assert_eq!(pg("select * from ord|ers").from_byte, 14);
}

#[test]
fn relations_carry_their_alias_as_written_and_their_folded_name() {
    let s = pg("SELECT * FROM Orders O JOIN public.\"Line Items\" AS li ON |");
    assert_eq!(refs(&s), [(Some("O"), &table(None, "orders")), (Some("li"), &table(Some("public"), "Line Items"))]);
    assert_eq!(s.expect, Expect::JoinCondition { target: 1 });
    let s = pg("select * from orders, lab.type_zoo where |");
    assert_eq!(
        refs(&s),
        [(Some("orders"), &table(None, "orders")), (Some("type_zoo"), &table(Some("lab"), "type_zoo"))]
    );
}

#[test]
fn relations_after_the_cursor_are_in_scope() {
    let s = pg("select o.| from orders o join customers c on c.id = o.customer_id");
    assert_eq!(refs(&s), [(Some("o"), &table(None, "orders")), (Some("c"), &table(None, "customers"))]);
    assert_eq!(s.qualifier, Some(Qualifier::Relation { index: 0 }));
    assert_eq!(s.expect, Expect::Expression);
}

#[test]
fn a_qualifier_names_a_relation_in_scope_or_falls_back_to_its_names() {
    assert_eq!(pg("select * from orders o where o.|").qualifier, Some(Qualifier::Relation { index: 0 }));
    assert_eq!(pg("select * from orders o where O.st|").qualifier, Some(Qualifier::Relation { index: 0 }));
    assert_eq!(pg("select * from orders where orders.|").qualifier, Some(Qualifier::Relation { index: 0 }));
    assert_eq!(
        pg("select * from public.orders where public.orders.|").qualifier,
        Some(Qualifier::Relation { index: 0 })
    );
    assert_eq!(
        pg("select * from orders o where orders.|").qualifier,
        Some(Qualifier::Name { parts: vec!["orders".into()] })
    );
    let s = pg("select * from Lab.|");
    assert_eq!((s.expect, s.qualifier), (Expect::Relation, Some(Qualifier::Name { parts: vec!["lab".into()] })));
    assert_eq!(pg("select * from \"Lab\".|").qualifier, Some(Qualifier::Name { parts: vec!["Lab".into()] }));
    assert!(refs(&pg("select * from lab.|")).is_empty());
}

#[test]
fn a_cte_is_a_relation_with_the_columns_its_body_names() {
    let s = pg("with recent as (select * from orders) select * from rec|");
    assert_eq!((s.expect, s.ctes.clone()), (Expect::Relation, vec!["recent".to_owned()]));
    let s = pg(
        "with recent as (select * from orders), totals(cust, n) as (select customer_id, count(*) from orders group by 1) select r.| from recent r, totals t",
    );
    assert_eq!(
        refs(&s)[0],
        (
            Some("r"),
            &RelationSource::Derived { columns: vec![], star: vec![TableName { schema: None, name: "orders".into() }] }
        )
    );
    assert_eq!(named_columns(&s)[1], (Some("t"), vec!["cust".to_owned(), "n".to_owned()]));
    assert_eq!(s.ctes, ["recent", "totals"]);
    let s = pg("with x(a) as (select id, total from orders) select x.| from x");
    assert_eq!(named_columns(&s), [(Some("x"), vec!["a".to_owned(), "total".to_owned()])]);
    let s = pg("with x(a, b) as (select * from orders) select x.| from x");
    assert_eq!(
        (s.relations[0].column_aliases.clone(), &s.relations[0].source),
        (
            vec!["a".to_owned(), "b".to_owned()],
            &RelationSource::Derived { columns: vec![], star: vec![TableName { schema: None, name: "orders".into() }] }
        )
    );
    assert_eq!(
        named_columns(&pg("with x(a, b) as (select 1, 2) select * from x y(c) where |")),
        [(Some("y"), vec!["c".to_owned(), "b".to_owned()])]
    );
    let s = pg("with x as (select o.id, o.total as amount, count(*) n from orders o) select * from x where |");
    assert_eq!(
        refs(&s),
        [(
            Some("x"),
            &RelationSource::Derived { columns: vec!["id".into(), "amount".into(), "n".into()], star: vec![] }
        )]
    );
    assert_eq!(pg("with recent as (select 1) |").keywords, MAIN_VERBS);
}

#[test]
fn a_recursive_cte_refers_to_itself_inside_its_body() {
    for s in [
        pg("with recursive t as (select 1 as n union all select t.n + 1 from t where t.|) select * from t"),
        pg("with recursive t(n) as (select 1 union all select n + 1 from t where t.|) select * from t"),
        ms("WITH t(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM t WHERE t.|) SELECT * FROM t"),
    ] {
        assert_eq!(
            (named_columns(&s), s.qualifier.clone(), s.ctes.clone()),
            (vec![(Some("t"), vec!["n".to_owned()])], Some(Qualifier::Relation { index: 0 }), vec!["t".to_owned()])
        );
    }
    let s = pg("with recursive tree as (select 1 as n union all select n + 1 from tr|");
    assert_eq!((s.expect, s.ctes), (Expect::Relation, vec!["tree".to_owned()]));
    assert_eq!(pg("with a as (select 1), b as (select * from |), c as (select 1) select 1").ctes, ["a"]);
    assert_eq!(
        pg("with recursive a as (select 1), b as (select * from |), c as (select 1) select 1").ctes,
        ["a", "b", "c"]
    );
    let s = pg("with recursive a as (select * from b), b as (select id from orders) select a.| from a");
    assert_eq!(refs(&s), [(Some("a"), &RelationSource::Derived { columns: vec!["id".into()], star: vec![] })]);
    let s = pg("with recursive a as (select 1), b as (select id from orders) select x.| from b x");
    assert_eq!(refs(&s), [(Some("x"), &RelationSource::Derived { columns: vec!["id".into()], star: vec![] })]);
    let s = pg("with a as (select * from b), b as (select id from orders) select a.| from a");
    assert_eq!(
        refs(&s),
        [(
            Some("a"),
            &RelationSource::Derived { columns: vec![], star: vec![TableName { schema: None, name: "b".into() }] }
        )]
    );
    let s = pg("with t as (select 1 as n union all select n + 1 from t where t.|) select * from t");
    assert_eq!((refs(&s), s.ctes.is_empty()), (vec![(Some("t"), &table(None, "t"))], true));
}

#[test]
fn a_subquery_sees_its_own_relations_then_the_enclosing_ones() {
    let s = pg("select * from orders o where exists (select 1 from customers c where c.id = o.|)");
    assert_eq!(refs(&s), [(Some("c"), &table(None, "customers")), (Some("o"), &table(None, "orders"))]);
    assert_eq!(s.qualifier, Some(Qualifier::Relation { index: 1 }));
    let s = pg("select t.| from (select id, total from orders) t");
    assert_eq!(
        refs(&s),
        [(Some("t"), &RelationSource::Derived { columns: vec!["id".into(), "total".into()], star: vec![] })]
    );
    assert_eq!(s.qualifier, Some(Qualifier::Relation { index: 0 }));
    let s = pg("select * from orders o join (select * from customers c where c.|) x on true");
    assert_eq!(refs(&s)[0], (Some("c"), &table(None, "customers")));
    assert_eq!(pg("select * from (|").expect, Expect::Relation);
    assert_eq!(pg("select count(|) from orders").expect, Expect::Expression);
    assert_eq!(refs(&pg("insert into orders (|")), [(None, &table(None, "orders"))]);
}

#[test]
fn a_lateral_subquery_sees_the_from_items_to_its_left() {
    let (customers, orders) = (table(None, "customers"), table(None, "orders"));
    let both = vec![(Some("c"), &customers), (Some("o"), &orders)];
    for s in [
        pg("select * from orders o, lateral (select * from customers c where c.id = o.|) x"),
        pg("select * from orders o join lateral (select * from customers c where c.id = o.|) x on true"),
        pg("select * from orders o, lateral (select * from customers c where c.id = o.|) x, products p"),
        ms("SELECT * FROM orders o CROSS APPLY (SELECT * FROM customers c WHERE c.id = o.|) x"),
        ms("SELECT * FROM orders o OUTER APPLY (SELECT * FROM customers c WHERE c.id = o.|) x"),
    ] {
        assert_eq!((refs(&s), s.qualifier.clone()), (both.clone(), Some(Qualifier::Relation { index: 1 })));
    }
    assert_eq!(
        refs(&pg("select * from a, orders o join lateral (select * from customers c where c.id = o.|) x on true"))
            .len(),
        3
    );
    assert_eq!(refs(&ms("SELECT * FROM a, orders o CROSS APPLY (SELECT * FROM customers c WHERE c.id = o.|) x")), both);
    let s = pg("select * from orders o, (select * from customers c where c.id = o.|) x");
    assert_eq!(
        (refs(&s), s.qualifier.clone()),
        (vec![(Some("c"), &table(None, "customers"))], Some(Qualifier::Name { parts: vec!["o".into()] }))
    );
}

#[test]
fn a_from_subquery_inside_a_correlated_subquery_sees_the_outer_query() {
    let s = pg("select * from orders o where exists (select * from (select * from customers c where c.id = o.|) d)");
    assert_eq!(
        (refs(&s), s.qualifier.clone()),
        (
            vec![(Some("c"), &table(None, "customers")), (Some("o"), &table(None, "orders"))],
            Some(Qualifier::Relation { index: 1 })
        )
    );
    let s =
        pg("select * from orders o where exists (select * from products p, (select * from customers c where c.|) d)");
    assert_eq!(refs(&s), [(Some("c"), &table(None, "customers")), (Some("o"), &table(None, "orders"))]);
}

#[test]
fn a_set_operation_scopes_each_part_to_its_own_relations() {
    assert_eq!(refs(&pg("select a from t1 union select b from t2 where t2.|")), [(Some("t2"), &table(None, "t2"))]);
    assert_eq!(refs(&pg("select t1.| from t1 union select b from t2")), [(Some("t1"), &table(None, "t1"))]);
}

#[test]
fn nothing_is_offered_inside_strings_comments_quoted_names_or_numbers() {
    for marked in [
        "select 'ab|c' from orders",
        "select 'abc|",
        "select 'it''s|",
        "select * from orders -- note|",
        "select * from orders /* note| */",
        "select * from orders /* open|",
        "select $$ body|",
        "select \"Col|",
        "select 12|",
        "select $1|",
        "-- just a comment|",
        "select 1; -- after|",
    ] {
        assert!(at(Postgres, marked).is_none(), "{marked:?}");
    }
    assert!(at(Postgres, "select 'abc'|").is_some());
    assert!(at(Postgres, "select * from orders /* x */ |").is_some());
}

#[test]
fn the_statement_under_the_cursor_is_the_one_read() {
    let s = pg("select * from customers;\nselect * from orders o where o.|");
    assert_eq!(refs(&s), [(Some("o"), &table(None, "orders"))]);
    let s = pg("select * from orders o where o.|;\nselect * from customers c");
    assert_eq!(refs(&s), [(Some("o"), &table(None, "orders"))]);
    let s = pg("select * from orders;\n|");
    assert_eq!((s.expect, s.relations.len()), (Expect::Keyword, 0));
    let s = pg("select * from orders o join customers c on\n  |");
    assert_eq!(s.expect, Expect::JoinCondition { target: 1 });
}

#[test]
fn tsql_reads_brackets_and_splits_statements_without_semicolons() {
    let s = ms("SELECT * FROM dbo.[Order Lines] AS ol JOIN Sales.Customers c ON |");
    assert_eq!(
        refs(&s),
        [(Some("ol"), &table(Some("dbo"), "Order Lines")), (Some("c"), &table(Some("Sales"), "Customers"))]
    );
    assert_eq!(s.expect, Expect::JoinCondition { target: 1 });
    let s = ms(
        "DECLARE @n int = 1\nSELECT * FROM customers c\nSELECT * FROM orders o WHERE o.|\nUPDATE orders SET total = 0",
    );
    assert_eq!(refs(&s), [(Some("o"), &table(None, "orders"))]);
    assert_eq!(s.qualifier, Some(Qualifier::Relation { index: 0 }));
    let s = ms("SELECT * FROM Orders O WHERE o.|");
    assert_eq!(s.qualifier, Some(Qualifier::Relation { index: 0 }));
    let s = ms("SELECT * FROM customers\nGO\nSELECT * FROM orders WHERE |");
    assert_eq!(refs(&s), [(Some("orders"), &table(None, "orders"))]);
    let s = ms("INSERT INTO archive SELECT * FROM orders o WHERE o.|");
    assert_eq!(refs(&s), [(Some("o"), &table(None, "orders"))]);
    let s = ms("WITH r AS (SELECT * FROM orders) SELECT * FROM r WHERE r.|");
    assert_eq!(s.qualifier, Some(Qualifier::Relation { index: 0 }));
    let s = ms("SELECT * FROM orders o WITH (NOLOCK) JOIN customers c ON |");
    assert_eq!(s.expect, Expect::JoinCondition { target: 1 });
    assert!(ms("SELECT * FROM orders o |").keywords.contains(&"CROSS APPLY"));
    assert!(!ms("SELECT * FROM orders o |").keywords.contains(&"LIMIT"));
    assert!(ms("SELECT |").keywords.contains(&"TOP"));
}

#[test]
fn an_alias_in_a_later_union_branch_leaves_the_cursors_branch_alone() {
    let s = pg("select o.| from orders o union all select 1 from customers c");
    assert_eq!(
        (refs(&s), s.qualifier.clone()),
        (vec![(Some("o"), &table(None, "orders"))], Some(Qualifier::Relation { index: 0 }))
    );
    let s = ms("SELECT c.| FROM orders c UNION ALL SELECT o.id FROM customers o");
    assert_eq!(refs(&s), [(Some("c"), &table(None, "orders"))]);
}

#[test]
fn only_the_relations_the_server_lets_the_cursor_see_are_in_scope() {
    assert_eq!(
        refs(&pg("with x as (select | from orders) select * from customers c")),
        [(Some("orders"), &table(None, "orders"))]
    );
    assert_eq!(
        refs(&pg("select * from orders o join (select * from customers c where c.|) x on true")),
        [(Some("c"), &table(None, "customers"))]
    );
    let s = pg("select * from orders o join customers c on | join addresses a on a.customer_id = c.id");
    assert_eq!(refs(&s), [(Some("o"), &table(None, "orders")), (Some("c"), &table(None, "customers"))]);
    let s = pg("insert into archive select * from orders o join customers c on |");
    assert_eq!((refs(&s).len(), s.expect), (2, Expect::JoinCondition { target: 1 }));
    assert_eq!(refs(&pg("insert into orders (id, |) select 1 from customers")), [(None, &table(None, "orders"))]);
    let s = ms("INSERT INTO archive SELECT * FROM orders o\nSELECT * FROM customers c WHERE c.|");
    assert_eq!(refs(&s), [(Some("c"), &table(None, "customers"))]);
}

#[test]
fn a_join_condition_sees_only_its_own_join_tree() {
    let (o, c) = (table(None, "orders"), table(None, "customers"));
    for s in
        [pg("select * from a, orders o join customers c on |"), ms("SELECT * FROM a, orders o JOIN customers c ON |")]
    {
        assert_eq!((refs(&s), s.expect), (vec![(Some("o"), &o), (Some("c"), &c)], Expect::JoinCondition { target: 1 }));
    }
    let s = pg("select * from orders o join customers c on c.id = o.customer_id, products p join reviews r on |");
    assert_eq!(
        (refs(&s), s.expect),
        (
            vec![(Some("p"), &table(None, "products")), (Some("r"), &table(None, "reviews"))],
            Expect::JoinCondition { target: 1 }
        )
    );
    let s = pg("select * from orders o join customers c on true, products p where |");
    assert_eq!(refs(&s).len(), 3);
    for s in [
        pg("select * from a, orders o join customers c on (|) join addresses d on true"),
        pg("select * from a, orders o join customers c on c.id in (select 1 where |) join addresses d on true"),
    ] {
        let names: Vec<_> = refs(&s).iter().map(|r| r.0).collect();
        assert!(
            names.ends_with(&[Some("o"), Some("c")]) && !names.contains(&Some("a")) && !names.contains(&Some("d")),
            "{names:?}"
        );
    }
    let s = ms("UPDATE o SET o.x = 1 FROM orders o JOIN customers c ON |");
    assert_eq!((refs(&s), s.expect), (vec![(Some("o"), &o), (Some("c"), &c)], Expect::JoinCondition { target: 1 }));
    for s in [
        pg("update orders t set status = 'x' from customers a join products p on |"),
        pg("delete from orders t using customers a join products p on |"),
    ] {
        assert_eq!(
            (refs(&s).iter().map(|r| r.0).collect::<Vec<_>>(), s.expect),
            (vec![Some("a"), Some("p")], Expect::JoinCondition { target: 1 })
        );
    }
    let s = ms("MERGE INTO orders t USING customers s ON |");
    assert_eq!((refs(&s), s.expect), (vec![(Some("t"), &o), (Some("s"), &c)], Expect::JoinCondition { target: 1 }));
}

#[test]
fn a_parenthesized_join_adds_its_relations_to_the_query() {
    let (o, c, a) = (table(None, "orders"), table(None, "customers"), table(None, "addresses"));
    for s in [
        pg("select * from (orders o join customers c on |)"),
        ms("SELECT * FROM (orders o JOIN customers c ON |)"),
        pg("select * from products p, (orders o join customers c on |)"),
    ] {
        assert_eq!((refs(&s), s.expect), (vec![(Some("o"), &o), (Some("c"), &c)], Expect::JoinCondition { target: 1 }));
    }
    let s = pg("select c.| from (orders o join customers c on c.id = o.customer_id)");
    assert_eq!(
        (refs(&s), s.qualifier.clone()),
        (vec![(Some("o"), &o), (Some("c"), &c)], Some(Qualifier::Relation { index: 1 }))
    );
    for s in [
        pg("select * from ((orders o join customers c on c.id = o.customer_id) join addresses a on |)"),
        pg("select * from (orders o join customers c on true) join addresses a on |"),
    ] {
        assert_eq!(
            (refs(&s), s.expect),
            (vec![(Some("o"), &o), (Some("c"), &c), (Some("a"), &a)], Expect::JoinCondition { target: 2 })
        );
    }
    assert_eq!(pg("select * from (orders o join |").expect, Expect::Relation);
    let s = pg("select j.| from (orders o join customers c on o.customer_id = c.id) as j");
    let joined = RelationSource::Derived {
        columns: vec![],
        star: vec![
            TableName { schema: None, name: "orders".into() },
            TableName { schema: None, name: "customers".into() },
        ],
    };
    assert_eq!((refs(&s), s.qualifier.clone()), (vec![(Some("j"), &joined)], Some(Qualifier::Relation { index: 0 })));
    let s = pg("select * from (orders o join customers c on true) j join addresses a on |");
    assert_eq!(
        (refs(&s), s.expect),
        (vec![(Some("j"), &joined), (Some("a"), &a)], Expect::JoinCondition { target: 1 })
    );
}

#[test]
fn a_column_alias_list_renames_the_first_columns() {
    let aliases = |s: &Scope| s.relations.iter().map(|r| r.column_aliases.clone()).collect::<Vec<_>>();
    let s = pg("select * from orders o(a, \"B\") where o.|");
    assert_eq!(
        (refs(&s), aliases(&s)),
        (vec![(Some("o"), &table(None, "orders"))], vec![vec!["a".to_owned(), "\"B\"".to_owned()]])
    );
    let s = pg("select * from unnest(array[1]) as u(x) where u.|");
    assert_eq!(named_columns(&s), [(Some("u"), vec!["x".to_owned()])]);
    let s = ms("SELECT * FROM (VALUES (1, 2)) AS v(a, b) WHERE v.|");
    assert_eq!(named_columns(&s), [(Some("v"), vec!["a".to_owned(), "b".to_owned()])]);
    assert_eq!(aliases(&ms("SELECT * FROM orders o (NOLOCK) WHERE o.|")), [Vec::<String>::new()]);
    let s = pg("with x as (select * from generate_series(1, 3) g(n)) select * from x where |");
    assert_eq!(refs(&s), [(Some("x"), &RelationSource::Derived { columns: vec!["n".into()], star: vec![] })]);
}

#[test]
fn tsql_update_through_an_alias_resolves_to_its_from_item() {
    let s = ms("UPDATE o SET o.| FROM orders o");
    assert_eq!(
        (refs(&s), s.qualifier.clone()),
        (vec![(Some("o"), &table(None, "orders"))], Some(Qualifier::Relation { index: 0 }))
    );
    let s = ms("DECLARE @t TABLE (id int)\nSELECT * FROM @t t WHERE t.|");
    assert_eq!(refs(&s), [(Some("t"), &RelationSource::Derived { columns: vec![], star: vec![] })]);
}

#[test]
fn a_word_that_starts_a_line_may_start_the_next_statement() {
    assert!(pg("select * from orders o\n\nsel|").keywords.contains(&"SELECT"));
    assert!(ms("SELECT * FROM orders o WHERE o.id = 1\nUPD|").keywords.contains(&"UPDATE"));
    assert!(!pg("select a,\n  b|").keywords.contains(&"SELECT"));
    assert!(!pg("select a from orders where\n  |").keywords.contains(&"INSERT INTO"));
}

#[test]
fn an_alias_typed_right_after_a_relation_is_not_completed_unasked() {
    assert_eq!(pg("select * from orders o|").expect, Expect::Alias);
    assert_eq!(pg("select * from orders |").expect, Expect::Alias);
    assert_eq!(pg("select * from orders as |").expect, Expect::Alias);
    assert_eq!(pg("select * from orders as wh|").expect, Expect::Alias);
    assert_eq!(pg("select * from orders o |").expect, Expect::Keyword);
}

#[test]
fn a_word_after_a_relation_may_be_its_alias_and_the_keywords_that_follow_are_listed() {
    for (s, keyword) in [
        (pg("select * from orders wh|"), "WHERE"),
        (pg("select * from order_items li|"), "LIMIT"),
        (pg("select * from orders ord|"), "ORDER BY"),
        (pg("select * from orders where|"), "WHERE"),
        (ms("SELECT * FROM orders WH|"), "WHERE"),
        (ms("SELECT * FROM orders ORD|"), "ORDER BY"),
    ] {
        assert_eq!((s.expect, s.keywords.contains(&keyword)), (Expect::Alias, true), "{keyword}");
    }
    assert_eq!(pg("select * from orders o join customers c whe|").expect, Expect::Keyword);
}

#[test]
fn derived_columns_follow_the_names_the_server_gives() {
    let derived = |marked: &str, kind| match at(kind, marked).map(|s| s.relations.into_iter().next().map(|r| r.source))
    {
        Some(Some(RelationSource::Derived { columns, star })) => {
            (columns, star.into_iter().map(|t| t.name).collect::<Vec<_>>())
        }
        other => panic!("{marked:?} gave {other:?}"),
    };
    assert_eq!(
        derived("with x as (select distinct * from orders) select * from x where |", Postgres),
        (vec![], vec!["orders".into()])
    );
    assert_eq!(
        derived("with x as (select distinct on (id) * from orders) select * from x where |", Postgres),
        (vec![], vec!["orders".into()])
    );
    assert_eq!(
        derived("with x as (select id::text, count(*), a + b, total n from orders) select * from x where |", Postgres)
            .0,
        ["id", "n"]
    );
    let calls = "with x as (select count(*), sum(total) over (), pg_catalog.abs(total), cast(id as text), trim(both from status), status collate \"C\", total::numeric n from orders) select * from x where |";
    assert_eq!(derived(calls, Postgres).0, ["n"]);
    let operators = "with x as (select rank() over w, sum(total) over w, id isnull, created_at at time zone tz, interval '1' day, count(*) c, (total + 1) t, o.id oid from orders o window w as (order by id)) select * from x where |";
    assert_eq!(derived(operators, Postgres).0, ["c", "t", "oid"]);
    let casts = "with x as (select total::double precision, id::numeric(10,2), t::timestamp(3) with time zone, a::int[], b::pg_catalog.int4, c::text d, e::numeric as f from orders) select * from x where |";
    assert_eq!(derived(casts, Postgres).0, ["total", "id", "t", "a", "b", "d", "f"]);
    assert_eq!(
        derived("WITH x AS (SELECT TOP 5 amount = o.total, o.id FROM orders o) SELECT * FROM x WHERE |", SqlServer).0,
        ["amount", "id"]
    );
    assert_eq!(
        derived("with x as (select id, name from a union select id, title from b) select * from x where |", Postgres).0,
        ["id", "name"]
    );
    assert_eq!(
        derived("with x as (update orders set total = 0 returning id) select * from x where |", Postgres),
        (vec![], vec![])
    );
    assert_eq!(pg("with x as (update orders set total = 0 returning id) select * from x where |").ctes, ["x"]);
}

#[test]
fn derived_columns_come_as_sql_writes_them() {
    let s = pg("with x as (select 1 as \"Total\", 2 as \"order\", 3 n) select * from x where |");
    assert_eq!(
        refs(&s),
        [(
            Some("x"),
            &RelationSource::Derived {
                columns: vec!["\"Total\"".into(), "\"order\"".into(), "n".into()],
                star: vec![]
            }
        )]
    );
    let s = ms("WITH x AS (SELECT 1 AS [Total], 2 AS [order]) SELECT * FROM x WHERE |");
    assert_eq!(
        refs(&s),
        [(Some("x"), &RelationSource::Derived { columns: vec!["Total".into(), "[order]".into()], star: vec![] })]
    );
}

#[test]
fn a_group_reads_the_clause_it_opened_in_not_the_text_after_the_cursor() {
    let s = pg("select coalesce(|) from ");
    assert_eq!((s.expect, s.functions.contains(&"abs")), (Expect::Expression, true));
    assert_eq!(pg("select * from (|) x where a = 1").expect, Expect::Relation);
    let s = pg("select t1.| from t1 union select b from t2 as x");
    assert_eq!(
        (refs(&s), s.qualifier.clone()),
        (vec![(Some("t1"), &table(None, "t1"))], Some(Qualifier::Relation { index: 0 }))
    );
}

#[test]
fn an_inner_alias_hides_the_outer_relation_of_that_name() {
    let s = pg("select * from orders o where exists (select * from customers o join addresses a on |)");
    assert_eq!(
        (refs(&s), s.expect),
        (
            vec![(Some("o"), &table(None, "customers")), (Some("a"), &table(None, "addresses"))],
            Expect::JoinCondition { target: 1 }
        )
    );
    assert_eq!(refs(&pg("select * from orders o where exists (select 1 from customers c where c.id = o.|)")).len(), 2);
}

#[test]
fn a_label_after_as_is_a_name_even_when_it_is_a_keyword() {
    assert_eq!(pg("select 1 as order, | from orders").expect, Expect::Expression);
    let s = pg("with x as (select 1 as order) select * from x where |");
    assert_eq!(refs(&s), [(Some("x"), &RelationSource::Derived { columns: vec!["\"order\"".into()], star: vec![] })]);
}

#[test]
fn a_tsql_name_in_another_database_offers_no_catalog_columns() {
    let s = ms("SELECT o.| FROM reporting.dbo.orders o");
    assert_eq!(refs(&s), [(Some("o"), &RelationSource::Derived { columns: vec![], star: vec![] })]);
}

#[test]
fn a_reserved_word_after_a_table_is_not_its_alias() {
    let orders = table(None, "orders");
    for s in [
        pg("select orders.| from orders for update"),
        pg("select orders.| from orders tablesample system (10)"),
        ms("SELECT orders.| FROM orders FOR JSON AUTO"),
        ms("SELECT orders.| FROM orders OPTION (RECOMPILE)"),
    ] {
        assert_eq!(
            (refs(&s), s.qualifier.clone()),
            (vec![(Some("orders"), &orders)], Some(Qualifier::Relation { index: 0 }))
        );
    }
    assert_eq!(refs(&pg("select f| from orders for update")), [(Some("orders"), &orders)]);
    assert!(
        !refs(&ms("SELECT * FROM orders PIVOT (SUM(total) FOR status IN ([a])) p WHERE |"))
            .iter()
            .any(|r| r.0 == Some("PIVOT"))
    );
    let s = pg("select s.| from unnest(array[1]) with ordinality s(v, i)");
    assert_eq!(
        (s.qualifier.clone(), named_columns(&s)),
        (Some(Qualifier::Relation { index: 0 }), vec![(Some("s"), vec!["v".to_owned(), "i".to_owned()])])
    );
    assert_eq!(refs(&ms("SELECT t.| FROM shop..orders t"))[0].0, Some("t"));
    assert_eq!(refs(&ms("SELECT orders.| FROM shop..orders"))[0].0, Some("orders"));
}

#[test]
fn a_target_is_offered_only_where_the_server_lets_it_be_named() {
    assert!(refs(&pg("insert into orders values (|)")).is_empty());
    assert_eq!(refs(&pg("insert into orders (|")), [(None, &table(None, "orders"))]);
    assert_eq!(refs(&ms("SELECT o.id INTO #t FROM orders o WHERE |")), [(Some("o"), &table(None, "orders"))]);
    assert_eq!(refs(&pg("create table t as select * from orders o where |")), [(Some("o"), &table(None, "orders"))]);
    assert_eq!(
        refs(&ms("UPDATE orders SET status = 'x' FROM orders o WHERE |")),
        [(Some("o"), &table(None, "orders"))]
    );
    assert_eq!(refs(&pg("update orders set status = 'x' from orders o where |")).len(), 2);
    assert_eq!(refs(&ms("MERGE INTO orders t USING customers s ON |")).len(), 2);
    assert!(!ms("SELECT |").functions.contains(&"STRING_SPLIT"));
}

#[test]
fn an_unnamed_output_column_keeps_its_place_for_a_rename() {
    assert_eq!(
        named_columns(&pg("select r.| from (select 1, id from orders) r(a)")),
        [(Some("r"), vec!["a".to_owned(), "id".to_owned()])]
    );
    assert_eq!(
        named_columns(&pg("select r.| from (select 1, id from orders) r")),
        [(Some("r"), vec!["id".to_owned()])]
    );
    assert_eq!(
        named_columns(&pg("with x(a, b) as (select 1, 2) select x.| from x")),
        [(Some("x"), vec!["a".to_owned(), "b".to_owned()])]
    );
    let s = pg("select r.| from (select 1, * from orders) r(a)");
    assert_eq!(
        (&s.relations[0].source, s.relations[0].column_aliases.len()),
        (&RelationSource::Derived { columns: vec![], star: vec![] }, 0)
    );
}

#[test]
fn a_rename_over_columns_of_unknown_order_offers_no_columns() {
    let nothing = RelationSource::Derived { columns: vec![], star: vec![] };
    for marked in [
        "select r.| from (select * from orders o(oid)) r",
        "select r.| from (select *, 1 as x from orders) r(a)",
        "with x(a) as (select *, 1 as extra from orders) select x.| from x",
        "with x as (select * from orders o(oid)) select x.| from x",
    ] {
        let s = pg(marked);
        assert_eq!((&s.relations[0].source, s.relations[0].column_aliases.len()), (&nothing, 0), "{marked:?}");
    }
    let s = pg("select r.| from (select * from orders) r(a)");
    assert_eq!(named_columns(&s), [(Some("r"), vec!["a".to_owned()])]);
    assert_eq!(
        s.relations[0].source,
        RelationSource::Derived { columns: vec![], star: vec![TableName { schema: None, name: "orders".into() }] }
    );
}

#[test]
fn a_word_after_a_table_is_an_alias_only_where_the_grammar_allows_one() {
    for s in [
        ms("UPDATE orders se|"),
        ms("DELETE FROM orders wh|"),
        ms("INSERT INTO orders va|"),
        pg("insert into orders va|"),
        ms("SELECT * INTO newt |"),
    ] {
        assert_eq!(s.expect, Expect::Keyword);
    }
    assert_eq!(ms("UPDATE orders se|").keywords, ["SET"]);
    assert_eq!(ms("SELECT * INTO newt |").keywords[0], "FROM");
    assert!(!ms("SELECT * INTO newt |").keywords.contains(&"VALUES"));
    for s in [
        pg("select * from orders wh|"),
        ms("SELECT * FROM orders o JOIN customers c|"),
        pg("update orders o|"),
        pg("delete from orders o|"),
        pg("insert into orders as o|"),
        ms("UPDATE o SET total = 0 FROM orders o|"),
        ms("MERGE INTO orders t|"),
        ms("MERGE INTO orders t USING customers s|"),
    ] {
        assert_eq!(s.expect, Expect::Alias);
    }
}

#[test]
fn a_pivot_is_one_relation_with_no_known_columns() {
    let nothing = RelationSource::Derived { columns: vec![], star: vec![] };
    let s = ms("SELECT p.| FROM (SELECT status, total FROM orders) s PIVOT (MAX(total) FOR status IN ([a])) p");
    assert_eq!((refs(&s), s.qualifier.clone()), (vec![(Some("p"), &nothing)], Some(Qualifier::Relation { index: 0 })));
    let s = ms("SELECT | FROM orders PIVOT (MAX(total) FOR status IN ([a])) p");
    assert_eq!(refs(&s), [(Some("p"), &nothing)]);
    let s = ms("SELECT | FROM orders o UNPIVOT (v FOR k IN (a, b)) u");
    assert_eq!(refs(&s), [(Some("u"), &nothing)]);
}

#[test]
fn a_locking_clause_names_no_relation() {
    for marked in [
        "select f| from orders for no key update nowait",
        "select f| from orders for update skip locked",
        "select f| from orders for key share of orders nowait",
    ] {
        assert_eq!(refs(&pg(marked)), [(Some("orders"), &table(None, "orders"))], "{marked:?}");
    }
}

#[test]
fn an_insert_column_list_offers_columns_but_no_reference() {
    let s = pg("insert into orders (|");
    assert_eq!(s.relations.iter().map(|r| r.reference.clone()).collect::<Vec<_>>(), [None]);
    assert_eq!(s.relations[0].source, table(None, "orders"));
}

#[test]
fn a_tsql_delete_or_update_takes_aliases_in_its_from_but_not_on_its_bare_target() {
    for s in [ms("DELETE FROM orders wh|"), ms("DELETE orders wh|"), ms("UPDATE orders se|")] {
        assert_eq!(s.expect, Expect::Keyword);
    }
    for s in [
        ms("DELETE wh FROM warehouses wh|"),
        ms("DELETE o FROM orders o|"),
        ms("DELETE orders FROM orders o|"),
        ms("DELETE FROM orders FROM orders o|"),
        ms("UPDATE x SET total = 0 FROM orders x|"),
        ms("MERGE orders t|"),
        ms("MERGE INTO orders t|"),
    ] {
        assert_eq!(s.expect, Expect::Alias);
    }
    let s = ms("MERGE orders t USING customers s ON |");
    assert_eq!(
        (refs(&s).iter().map(|r| r.0).collect::<Vec<_>>(), s.expect),
        (vec![Some("t"), Some("s")], Expect::JoinCondition { target: 1 })
    );
}

#[test]
fn a_rename_over_a_using_or_natural_join_offers_no_columns() {
    let nothing = RelationSource::Derived { columns: vec![], star: vec![] };
    for marked in [
        "select r.| from (select * from orders join customers using (id)) r(oid)",
        "select r.| from (select * from orders natural join customers) r(oid)",
    ] {
        let s = pg(marked);
        assert_eq!((&s.relations[0].source, s.relations[0].column_aliases.len()), (&nothing, 0), "{marked:?}");
    }
    let s = pg("select r.| from (select * from orders join customers using (id)) r");
    assert_eq!(named_columns(&s)[0].0, Some("r"));
    assert!(matches!(&s.relations[0].source, RelationSource::Derived { star, .. } if star.len() == 2));
}

#[test]
fn a_pivot_hides_its_whole_table_source() {
    let nothing = RelationSource::Derived { columns: vec![], star: vec![] };
    for marked in [
        "SELECT | FROM orders o JOIN customers n ON n.id = o.customer_id PIVOT (MAX(total) FOR status IN ([a])) p",
        "SELECT | FROM orders o CROSS JOIN customers n PIVOT (MAX(total) FOR status IN ([a])) p",
    ] {
        assert_eq!(refs(&ms(marked)), [(Some("p"), &nothing)], "{marked:?}");
    }
    let s = ms(
        "SELECT | FROM regions g, orders o JOIN customers n ON n.id = o.customer_id PIVOT (MAX(total) FOR status IN ([a])) p",
    );
    assert_eq!(refs(&s).iter().map(|r| r.0).collect::<Vec<_>>(), [Some("g"), Some("p")]);
}

#[test]
fn a_returning_clause_sees_only_the_insert_target() {
    let s = pg("insert into orders (id) select id from customers returning |");
    assert_eq!(refs(&s), [(Some("orders"), &table(None, "orders"))]);
    assert_eq!(
        refs(&pg("insert into orders (id) select c.| from customers c")),
        [(Some("c"), &table(None, "customers"))]
    );
    assert_eq!(refs(&pg("insert into orders (id, |) select 1 from customers")).len(), 1);
}

#[test]
fn a_cast_with_no_operand_names_nothing_and_does_not_panic() {
    let s = pg("with x as (select ::int y from orders) select * from x where |");
    assert_eq!(refs(&s), [(Some("x"), &RelationSource::Derived { columns: vec![], star: vec![] })]);
    assert!(at(Postgres, "select ::int x from orders where |").is_some());
}

#[test]
fn a_tsql_top_before_the_bare_target_keeps_it_unaliased() {
    for s in [
        ms("DELETE TOP (1) FROM orders wh|"),
        ms("DELETE TOP (1) PERCENT FROM orders wh|"),
        ms("UPDATE TOP (1) orders se|"),
        ms("UPDATE TOP (10) PERCENT orders se|"),
    ] {
        assert_eq!(s.expect, Expect::Keyword);
    }
    assert_eq!(ms("UPDATE TOP (1) orders se|").keywords, ["SET"]);
    assert_eq!(refs(&ms("UPDATE TOP (1) orders SET total = 0 WHERE |")), [(Some("orders"), &table(None, "orders"))]);
    assert_eq!(ms("DELETE TOP (1) o FROM orders o|").expect, Expect::Alias);
}

#[test]
fn a_tsql_delete_output_offers_deleted_with_the_named_target() {
    let orders = table(None, "orders");
    for marked in [
        "DELETE o OUTPUT deleted.| FROM orders o",
        "DELETE FROM orders OUTPUT deleted.| WHERE id = 1",
        "DELETE TOP (1) o OUTPUT deleted.| FROM orders o",
        "DELETE orders OUTPUT deleted.| FROM orders",
    ] {
        let s = ms(marked);
        assert_eq!(
            (refs(&s), s.qualifier.clone()),
            (vec![(Some("deleted"), &orders)], Some(Qualifier::Relation { index: 0 })),
            "{marked:?}"
        );
    }
    let names = ms("DELETE o OUTPUT | FROM orders o").relations.into_iter().map(|r| r.reference).collect::<Vec<_>>();
    assert_eq!(names, [Some("deleted".to_owned())]);
    assert!(ms("DELETE o OUTPUT inserted.| FROM orders o").relations.is_empty());
}

#[test]
fn a_tsql_output_offers_only_inserted_and_deleted() {
    let names = |s: &Scope| s.relations.iter().map(|r| r.reference.clone().unwrap_or_default()).collect::<Vec<_>>();
    let s = ms("INSERT INTO tickets (code) OUTPUT | VALUES ('x')");
    assert_eq!(
        (names(&s), &s.relations[0].source),
        (vec!["inserted".to_owned()], &RelationSource::Derived { columns: vec![], star: vec![] })
    );
    let s = ms("INSERT INTO tickets (code) OUTPUT inserted.| VALUES ('x')");
    assert_eq!(
        (refs(&s), s.qualifier.clone()),
        (vec![(Some("inserted"), &table(None, "tickets"))], Some(Qualifier::Relation { index: 0 }))
    );
    assert_eq!(names(&ms("DELETE FROM tickets OUTPUT | WHERE id = 1")), ["deleted"]);
    assert_eq!(names(&ms("UPDATE tickets SET code = 'y' OUTPUT |")), ["inserted", "deleted"]);
    let s = ms("UPDATE t SET code = 'y' OUTPUT deleted.| FROM tickets t");
    assert_eq!(refs(&s), [(Some("deleted"), &table(None, "tickets"))]);
    assert!(ms("INSERT INTO tickets (code) OUTPUT tickets.| VALUES ('x')").relations.is_empty());
    assert_eq!(refs(&pg("insert into orders (id) values (1) returning |")), [(Some("orders"), &table(None, "orders"))]);
}

#[test]
fn a_keyword_named_column_after_a_dot_is_not_a_clause() {
    for marked in [
        "select * from orders o where o.order = |",
        "select * from orders o where o.offset > |",
        "select o.from, | from orders o",
    ] {
        assert_eq!(pg(marked).expect, Expect::Expression, "{marked:?}");
    }
}

#[test]
fn within_group_keeps_the_select_list() {
    assert_eq!(
        pg("select percentile_cont(0.5) within group (order by total), | from orders o").expect,
        Expect::Expression
    );
}

#[test]
fn postgres_folds_only_ascii_letters_of_an_unquoted_name() {
    assert_eq!(refs(&pg("select * from CAFÉ c where c.|")), [(Some("c"), &table(None, "cafÉ"))]);
    assert_eq!(pg("select * from ÄBC where äbc.|").qualifier, Some(Qualifier::Name { parts: vec!["äbc".into()] }));
    assert_eq!(refs(&ms("SELECT * FROM CAFÉ c WHERE c.|")), [(Some("c"), &table(None, "CAFÉ"))]);
}

#[test]
fn a_tsql_set_option_ends_its_statement() {
    let s = ms("UPDATE customers SET name = 'x'\nSET XACT_ABORT ON\nSELECT * FROM orders o WHERE o.|");
    assert_eq!(
        (refs(&s), s.qualifier.clone()),
        (vec![(Some("o"), &table(None, "orders"))], Some(Qualifier::Relation { index: 0 }))
    );
    let s = ms(
        "SELECT * FROM customers c\nUPDATE orders SET status = 1\nSET NOCOUNT ON\nSELECT * FROM orders o JOIN products p ON |",
    );
    assert_eq!(
        (refs(&s), s.expect),
        (
            vec![(Some("o"), &table(None, "orders")), (Some("p"), &table(None, "products"))],
            Expect::JoinCondition { target: 1 }
        )
    );
    let s = ms("SET NOCOUNT ON\nSELECT * FROM orders o WHERE o.|");
    assert_eq!(refs(&s), [(Some("o"), &table(None, "orders"))]);
    let s = ms("UPDATE o SET status = 1, total = o.| FROM orders o");
    assert_eq!((refs(&s).len(), s.expect), (1, Expect::Expression));
}

#[test]
fn a_cte_that_opens_a_block_or_a_body_is_in_scope() {
    for marked in [
        "CREATE PROCEDURE p AS\nBEGIN\n  WITH recent AS (SELECT * FROM orders) SELECT * FROM rec|",
        "CREATE VIEW v AS WITH recent AS (SELECT * FROM orders) SELECT * FROM rec|",
        "IF 1 = 1 BEGIN WITH recent AS (SELECT * FROM orders) SELECT * FROM rec|",
        "BEGIN TRY WITH recent AS (SELECT * FROM orders) SELECT * FROM rec|",
        "SELECT 1;\nWITH recent AS (SELECT * FROM orders) SELECT * FROM rec|",
    ] {
        assert_eq!(ms(marked).ctes, ["recent"], "{marked:?}");
    }
    let s = ms("WITH x AS (SELECT id FROM orders) INSERT INTO t (id) SELECT x.| FROM x");
    assert_eq!((s.ctes.clone(), s.qualifier), (vec!["x".to_owned()], Some(Qualifier::Relation { index: 0 })));
    let s = pg("insert into orders (status) with recent as (select * from orders) select * from rec|");
    assert_eq!((s.expect, s.ctes), (Expect::Relation, vec!["recent".to_owned()]));
    let s = ms("BEGIN TRAN t WITH MARK 'm'\nSELECT * FROM orders o WHERE o.|");
    assert_eq!(refs(&s), [(Some("o"), &table(None, "orders"))]);
    let s = ms("SELECT * FROM orders o WITH (NOLOCK) WHERE o.|");
    assert_eq!(refs(&s), [(Some("o"), &table(None, "orders"))]);
}

#[test]
fn tsql_offers_nothing_inside_its_own_quotes_and_comments() {
    for marked in
        ["SELECT N'ab|", "SELECT 'a''|", "SELECT [Col|", "SELECT 1 -- x|", "SELECT 1 /* a /* b */ c| */", "SELECT @na|"]
    {
        assert!(at(SqlServer, marked).is_none(), "{marked:?}");
    }
    assert!(at(SqlServer, "SELECT [Col]|").is_some());
}
