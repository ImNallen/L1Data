//! Notebook cell references. `{{title}}` in a cell's SQL stands for the result of the cell with that title in the
//! same notebook. Both dialect lexers read a reference as one lexeme wherever code can stand, so strings, comments,
//! quoted names, and dollar quotes hide one. Before a run, `expand` turns each reference into a CTE built from the
//! named cell's query, so the server runs one statement.
//!
//! The CTE is named `{{title}}`, quoted, so it cannot shadow a table that the statement or another cell reads under
//! the cell's title. A reference that starts a FROM item without an alias gets the title as its alias, so
//! `revenue.total` still reads.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use super::lex::{self, LexKind, Strings};
use super::scope::{Class, Lexeme, map_lexemes, reserved, unquote};
use super::{StmtSpan, split_statements, tsql};
use crate::model::{CellSource, DatabaseKind, RunError};
use crate::params::{self, ExecutableScript};
use crate::text::quote_ident_in;

/// The end of the reference at `i`, when one starts there: `{{`, a title of characters other than `}` and line
/// breaks, then `}}`.
pub(crate) fn end_at(text: &str, i: usize) -> Option<usize> {
    let rest = text.get(i..)?.strip_prefix("{{")?;
    let close = rest.find(['}', '\n', '\r'])?;
    (rest[close..].starts_with("}}") && !rest[..close].trim().is_empty()).then_some(i + close + 4)
}

/// The title a reference names, without the spaces inside its braces.
fn title(reference: &str) -> &str {
    reference[2..reference.len() - 2].trim()
}

/// Each reference in `text`, with the title it names.
pub(crate) fn find(text: &str, kind: DatabaseKind) -> Vec<(Range<usize>, &str)> {
    map_lexemes(text, kind)
        .into_iter()
        .filter(|l| l.class == Class::Reference)
        .map(|l| (l.span.clone(), title(&text[l.span])))
        .collect()
}

/// Where the title being typed starts, when `at` follows a `{{` on its line that no `}` closes before `at`.
pub(crate) fn typing_at(text: &str, at: usize, kind: DatabaseKind) -> Option<usize> {
    let line = text[..at].rfind(['\n', '\r']).map_or(0, |n| n + 1);
    if !text[line..at].contains("{{") {
        return None;
    }
    let lexemes = map_lexemes(text, kind);
    let brace = |l: &Lexeme| l.class == Class::Other && &text[l.span.clone()] == "{";
    let open = lexemes
        .iter()
        .enumerate()
        .rev()
        .find(|&(i, l)| {
            line <= l.span.start
                && l.span.start + 2 <= at
                && (l.class == Class::Reference
                    || brace(l) && lexemes.get(i + 1).is_some_and(|n| brace(n) && n.span.start == l.span.end))
        })
        .map(|(_, l)| l.span.start)?;
    let typed = &text[open + 2..at];
    if typed.contains('}') {
        return None;
    }
    Some(open + 2 + typed.len() - typed.trim_start_matches([' ', '\t']).len())
}

const PG_VERBS: &[&str] = &["SELECT", "WITH", "VALUES", "TABLE", "INSERT", "UPDATE", "DELETE", "MERGE"];
const TSQL_VERBS: &[&str] = &["SELECT", "WITH", "INSERT", "UPDATE", "DELETE", "MERGE"];
/// The words that start the statement after a WITH list.
const MAIN_VERBS: &[&str] = &["SELECT", "INSERT", "UPDATE", "DELETE", "MERGE", "VALUES", "TABLE"];
const MODULE: &str = "A reference cannot go inside a view, procedure, function, or trigger definition.";
const CONTROL: &str = "Put BEGIN and END around a statement after IF, ELSE, or WHILE to use a reference in it.";
const STRINGS: &str =
    "The references read differently with standard_conforming_strings off. Write backslashes in E'...' strings.";

/// Rewrites every statement or batch of `script` that holds a reference, and returns the cells it inlined in the order
/// their CTEs first appear. `ranges` keep pointing at the user's document, and a rewritten unit counts as changed, so
/// the server's error positions, which point into the rewritten SQL, are dropped.
pub(crate) fn expand(
    script: ExecutableScript,
    cells: &[CellSource],
    binder: &mut params::Binder<'_>,
) -> Result<(ExecutableScript, Vec<CellSource>), RunError> {
    if !script.text.contains("{{") {
        return Ok((script, Vec::new()));
    }
    let mut resolver = Resolver { cells, kind: binder.kind(), binder, bodies: HashMap::new() };
    let mut used = Vec::new();
    let units = script
        .spans
        .iter()
        .map(|span| rewrite(span.text(&script.text), &mut resolver, &mut used))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|message| RunError::Reference { message })?;
    if used.is_empty() {
        return Ok((script, Vec::new()));
    }
    let mut text = String::new();
    let mut spans = Vec::with_capacity(units.len());
    for (span, unit) in script.spans.iter().zip(&units) {
        let start = text.len();
        text.push_str(unit.as_deref().unwrap_or_else(|| span.text(&script.text)));
        spans.push(StmtSpan { start, end: text.len() });
        text.push('\n');
    }
    let changed = script.changed.iter().zip(&units).map(|(changed, unit)| *changed || unit.is_some()).collect();
    let sources = used.iter().map(|t| cells[resolver.bodies[t].cell].clone()).collect();
    Ok((ExecutableScript { text, spans, ranges: script.ranges, changed }, sources))
}

/// A referenced cell's query, ready for a WITH list.
struct Body {
    cell: usize,
    /// The titles it references, in the order they first appear.
    deps: Vec<String>,
    /// Its WITH entries, `name AS (...)`. The last is the cell's own. SQL Server allows no WITH inside a CTE, so a body
    /// that starts with one moves those CTEs ahead of its own.
    entries: Vec<String>,
    /// The folded names of the CTEs a SQL Server body moved out of its own WITH.
    hoisted: Vec<String>,
    /// The unqualified tables and views the body reads, folded, which a CTE of the same name would shadow.
    relations: HashSet<String>,
}

struct Resolver<'a, 'v> {
    cells: &'a [CellSource],
    kind: DatabaseKind,
    binder: &'a mut params::Binder<'v>,
    bodies: HashMap<String, Body>,
}

impl Resolver<'_, '_> {
    /// The titles `roots` reach, each after the ones it references.
    fn closure(&mut self, roots: impl IntoIterator<Item = String>) -> Result<Vec<String>, String> {
        let mut order = Vec::new();
        for root in roots {
            self.visit(root, &mut Vec::new(), &mut order)?;
        }
        Ok(order)
    }

    fn visit(&mut self, title: String, path: &mut Vec<String>, order: &mut Vec<String>) -> Result<(), String> {
        if order.contains(&title) {
            return Ok(());
        }
        if let Some(at) = path.iter().position(|p| *p == title) {
            return Err(cycle(&path[at..]));
        }
        if !self.bodies.contains_key(&title) {
            let body = body(self.cells, &title, self.binder)?;
            self.bodies.insert(title.clone(), body);
        }
        let deps = self.bodies[&title].deps.clone();
        path.push(title.clone());
        for dep in deps {
            self.visit(dep, path, order)?;
        }
        path.pop();
        order.push(title);
        Ok(())
    }
}

fn cycle(path: &[String]) -> String {
    match path {
        [first, through @ ..] if !through.is_empty() => {
            format!("{first} refers back to itself through {}.", and_list(through))
        }
        _ => format!("{} refers back to itself.", path[0]),
    }
}

fn and_list(names: &[String]) -> String {
    match names {
        [init @ .., last] if !init.is_empty() => format!("{} and {last}", init.join(", ")),
        _ => names.join(""),
    }
}

/// The lexemes of `text` other than comments.
fn code(text: &str, kind: DatabaseKind) -> Vec<Lexeme> {
    map_lexemes(text, kind)
        .into_iter()
        .filter(|l| !matches!(l.class, Class::LineComment | Class::BlockComment))
        .collect()
}

/// A PostgreSQL tab may turn `standard_conforming_strings` off, and then a backslash can end a string where the
/// standard reading does not, so a reference must sit in code under both readings.
fn same_under_both_string_modes(text: &str, kind: DatabaseKind) -> Result<(), String> {
    if kind == DatabaseKind::SqlServer || !text.contains('\\') {
        return Ok(());
    }
    let references = |strings| {
        lex::lex_strings(text, strings)
            .into_iter()
            .filter(|l| l.kind == LexKind::Reference)
            .map(|l| l.span)
            .collect::<Vec<_>>()
    };
    if references(Strings::Standard) == references(Strings::Escaped) { Ok(()) } else { Err(STRINGS.into()) }
}

fn is_word(text: &str, lexeme: Option<&Lexeme>, words: &[&str]) -> bool {
    lexeme.is_some_and(|l| l.class == Class::Word && words.iter().any(|w| text[l.span.clone()].eq_ignore_ascii_case(w)))
}

/// A name as the server compares it. PostgreSQL folds an unquoted word to lower case, and SQL Server's default
/// collations ignore case.
fn folded(text: &str, lexeme: &Lexeme, kind: DatabaseKind) -> Option<String> {
    let t = &text[lexeme.span.clone()];
    let name = match lexeme.class {
        Class::Word if kind == DatabaseKind::Postgres => return Some(t.to_ascii_lowercase()),
        Class::Word => t.to_owned(),
        Class::Name => unquote(t)?,
        _ => return None,
    };
    Some(fold(kind, name))
}

fn fold(kind: DatabaseKind, name: String) -> String {
    match kind {
        DatabaseKind::Postgres => name,
        DatabaseKind::SqlServer => name.to_lowercase(),
    }
}

/// The unqualified relations `text` reads, folded. Names its own CTEs define are not among them.
fn relations(kind: DatabaseKind, text: &str) -> HashSet<String> {
    match kind {
        DatabaseKind::Postgres => {
            super::relation_names(text).into_iter().filter(|r| r.schema.is_none()).map(|r| r.name).collect()
        }
        DatabaseKind::SqlServer => tsql::relation_names(text)
            .into_iter()
            .filter(|r| r.schema.is_none())
            .map(|r| r.name.to_lowercase())
            .collect(),
    }
}

fn cte_name(title: &str) -> String {
    format!("{{{{{title}}}}}")
}

/// A text change: `with` replaces `range`, and an empty range inserts.
struct Edit {
    range: Range<usize>,
    with: String,
}

/// `text[range]` with the edits inside it applied. `edits` are sorted and do not overlap.
fn render(text: &str, range: Range<usize>, edits: &[Edit]) -> String {
    let mut out = String::new();
    let mut at = range.start;
    for edit in edits.iter().filter(|e| range.start <= e.range.start && e.range.end <= range.end) {
        out.push_str(&text[at..edit.range.start]);
        out.push_str(&edit.with);
        at = edit.range.end;
    }
    out.push_str(&text[at..range.end]);
    out
}

/// The reference `code[k]` as the CTE's quoted name, aliased to its title when it starts a FROM item that has no alias.
fn reference_edit(text: &str, code: &[Lexeme], k: usize, kind: DatabaseKind) -> Edit {
    let title = title(&text[code[k].span.clone()]);
    let cte = quote_ident_in(kind, &cte_name(title));
    let from_item = k.checked_sub(1).is_some_and(|p| {
        code[p].class == Class::Comma || is_word(text, Some(&code[p]), &["FROM", "JOIN", "USING", "APPLY"])
    });
    let aliased = code.get(k + 1).is_some_and(|next| match next.class {
        Class::Name => true,
        Class::Word => {
            let word = &text[next.span.clone()];
            word.eq_ignore_ascii_case("AS") || !reserved(kind, word)
        }
        _ => false,
    });
    let with = if from_item && !aliased { format!("{cte} AS {}", quote_ident_in(kind, title)) } else { cte };
    Edit { range: code[k].span.clone(), with }
}

fn close_of(code: &[Lexeme], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, l) in code.iter().enumerate().skip(open) {
        match l.class {
            Class::Open => depth += 1,
            Class::Close => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// The CTE list of a statement whose first lexeme, `code[0]`, is WITH.
struct WithList {
    recursive: bool,
    /// Where entries put first in the list go: just after `WITH`, or after `WITH RECURSIVE`.
    head: usize,
    /// Each entry's folded name and its text, `name AS (...)`.
    entries: Vec<(String, Range<usize>)>,
    /// The index in `code` of the statement after the list, when the list reads cleanly.
    main: Option<usize>,
}

fn with_list(text: &str, code: &[Lexeme], kind: DatabaseKind) -> WithList {
    let starts_entry = |j: usize| {
        code.get(j).is_some_and(|l| matches!(l.class, Class::Word | Class::Name))
            && (is_word(text, code.get(j + 1), &["AS"]) || code.get(j + 1).is_some_and(|l| l.class == Class::Open))
    };
    let recursive = kind == DatabaseKind::Postgres && is_word(text, code.get(1), &["RECURSIVE"]);
    let mut i = 1 + usize::from(recursive);
    let head = code[i - 1].span.end;
    let mut entries = Vec::new();
    let main = loop {
        let Some(name) = code.get(i).filter(|_| starts_entry(i)) else { break None };
        let mut j = i + 1;
        if code[j].class == Class::Open {
            let Some(close) = close_of(code, j) else { break None };
            j = close + 1;
        }
        if !is_word(text, code.get(j), &["AS"]) {
            break None;
        }
        j += 1;
        while is_word(text, code.get(j), &["NOT", "MATERIALIZED"]) {
            j += 1;
        }
        let Some(close) = code.get(j).filter(|l| l.class == Class::Open).and_then(|_| close_of(code, j)) else {
            break None;
        };
        let Some(folded) = folded(text, name, kind) else { break None };
        entries.push((folded, name.span.start..code[close].span.end));
        j = close + 1;
        // PostgreSQL's SEARCH and CYCLE clauses follow an entry and hold commas of their own.
        if is_word(text, code.get(j), &["SEARCH", "CYCLE"]) {
            while j < code.len()
                && !(code[j].class == Class::Comma && starts_entry(j + 1))
                && !is_word(text, code.get(j), MAIN_VERBS)
            {
                j += 1;
            }
        }
        match code.get(j) {
            Some(l) if l.class == Class::Comma => i = j + 1,
            Some(_) => break Some(j),
            None => break None,
        }
    };
    WithList { recursive, head, entries, main }
}

/// Whether one of `words` appears outside every parenthesis.
fn top_level_word(text: &str, code: &[Lexeme], words: &[&str]) -> bool {
    let mut depth = 0usize;
    code.iter().any(|l| {
        match l.class {
            Class::Open => depth += 1,
            Class::Close => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && l.class == Class::Word && is_word(text, Some(l), words)
    })
}

/// SQL Server refuses ORDER BY in a CTE unless TOP, OFFSET, or FOR XML gives it a meaning, and a CTE's rows have no
/// order anyway, so the final ORDER BY of a body without those goes. A body never reaches here with an OPTION clause.
fn order_by_cut(text: &str, code: &[Lexeme]) -> Option<Range<usize>> {
    let mut depth = 0usize;
    let mut order = None;
    for (i, l) in code.iter().enumerate() {
        match l.class {
            Class::Open => depth += 1,
            Class::Close => depth = depth.saturating_sub(1),
            Class::Word if depth == 0 => {
                if is_word(text, Some(l), &["TOP", "OFFSET", "FOR"]) {
                    return None;
                }
                if is_word(text, Some(l), &["ORDER"]) && is_word(text, code.get(i + 1), &["BY"]) {
                    order = Some(l.span.start);
                }
            }
            _ => {}
        }
    }
    Some(order?..text.len())
}

/// The byte range of the one query in a cell's text, without a trailing `;`.
fn query_range(text: &str, title: &str, kind: DatabaseKind) -> Result<Range<usize>, String> {
    let empty = || format!("{title} is empty.");
    if kind == DatabaseKind::Postgres {
        return match split_statements(text).as_slice() {
            [] => Err(empty()),
            [one] => Ok(one.start..one.end),
            many => Err(format!("{title} holds {} statements. A reference needs one query.", many.len())),
        };
    }
    let batch = match tsql::split_batches(text).map_err(|e| format!("{title} cannot be read: {e}."))?.as_slice() {
        [] => return Err(empty()),
        [one] => *one,
        many => return Err(format!("{title} holds {} batches. A reference needs one query.", many.len())),
    };
    let sql = batch.text(text);
    let code = code(sql, kind);
    let mut statement = code.iter().filter(|l| l.class != Class::Semi);
    let (Some(first), last) = (statement.next(), statement.next_back()) else { return Err(empty()) };
    let end = tsql::statement_around(sql, first.span.start).end;
    if code.iter().any(|l| l.span.start >= end && l.class != Class::Semi) {
        return Err(format!("{title} holds more than one statement. A reference needs one query."));
    }
    Ok(batch.start + first.span.start..batch.start + last.unwrap_or(first).span.end)
}

/// Binds a body in its own text, before it is inlined, so a SQL Server batch that declares `@x` cannot shadow the
/// notebook's `@x` in it. A parameter at or after `until` is neither bound nor noted.
fn bound(
    found: &[(Range<usize>, &str)],
    until: usize,
    binder: &mut params::Binder<'_>,
    title: &str,
) -> Result<Vec<Edit>, String> {
    found
        .iter()
        .filter(|(range, _)| range.start < until)
        .map(|(range, name)| {
            Ok(Edit { range: range.clone(), with: binder.literal(name).map_err(|e| unreadable(title, e))? })
        })
        .collect()
}

fn unreadable(title: &str, e: RunError) -> String {
    match e {
        RunError::Unsupported { what } => format!("{title}: {what}"),
        _ => format!("{title} cannot be read."),
    }
}

fn body(cells: &[CellSource], title: &str, binder: &mut params::Binder<'_>) -> Result<Body, String> {
    let kind = binder.kind();
    let mut named = cells.iter().enumerate().filter(|(_, c)| c.name == title);
    let Some((cell, source)) = named.next() else { return Err(format!("No cell is named {title}.")) };
    let others = named.count();
    if others > 0 {
        return Err(format!("{} cells are named {title}. Rename one so the reference is clear.", others + 1));
    }
    match kind {
        DatabaseKind::Postgres if title.len() + 4 > 63 => {
            return Err(format!("The title {title} is too long to reference. Keep it to 59 bytes."));
        }
        DatabaseKind::SqlServer if title.encode_utf16().count() + 4 > 128 => {
            return Err(format!("The title {title} is too long to reference. Keep it to 124 characters."));
        }
        _ => {}
    }
    let range = query_range(&source.text, title, kind)?;
    let sql = &source.text[range];
    same_under_both_string_modes(sql, kind)?;
    let code = code(sql, kind);
    let read = match kind {
        DatabaseKind::Postgres => {
            let into =
                matches!(super::vet(sql), super::Vet::Unvetted(found) if found.iter().any(|f| f == "SELECT INTO"));
            (code.first().is_some_and(|l| l.class == Class::Open)
                || is_word(sql, code.first(), &["SELECT", "WITH", "VALUES", "TABLE"]))
                && super::is_read_statement(sql)
                && !into
        }
        DatabaseKind::SqlServer => is_word(sql, code.first(), &["SELECT", "WITH"]) && !tsql::is_write(sql),
    };
    if !read {
        let queries = if kind == DatabaseKind::Postgres { "SELECT, WITH, VALUES, or TABLE" } else { "SELECT or WITH" };
        return Err(format!("{title} is not a query. A reference needs one {queries} query."));
    }
    let found = binder.find(sql).map_err(|e| unreadable(title, e))?;
    let mut deps: Vec<String> = Vec::new();
    let mut edits = Vec::new();
    for (k, l) in code.iter().enumerate().filter(|(_, l)| l.class == Class::Reference) {
        let dep = self::title(&sql[l.span.clone()]);
        if !deps.iter().any(|d| d == dep) {
            deps.push(dep.to_owned());
        }
        edits.push(reference_edit(sql, &code, k, kind));
    }
    let own = |body: String| format!("{} AS (\n{body}\n)", quote_ident_in(kind, &cte_name(title)));
    let relations = relations(kind, sql);
    if kind == DatabaseKind::Postgres {
        edits.extend(bound(&found, sql.len(), binder, title)?);
        edits.sort_by_key(|e| (e.range.start, e.range.end));
        return Ok(Body {
            cell,
            deps,
            entries: vec![own(render(sql, 0..sql.len(), &edits))],
            hoisted: Vec::new(),
            relations,
        });
    }
    let (moved, main) = if is_word(sql, code.first(), &["WITH"]) {
        let list = with_list(sql, &code, kind);
        let Some(main) = list.main.filter(|_| !list.entries.is_empty()) else {
            return Err(format!("{title} starts with a WITH list this app cannot read."));
        };
        (list.entries, main)
    } else {
        (Vec::new(), 0)
    };
    // An OPTION hint applies to a whole statement, so moving it out would change how the referencing statement runs.
    if top_level_word(sql, &code[main..], &["OPTION"]) {
        return Err(format!(
            "{title} ends with an OPTION hint, which SQL Server does not allow inside a CTE. Move the hint to the statement that references {title}."
        ));
    }
    let cut = order_by_cut(sql, &code[main..]);
    edits.extend(bound(&found, cut.as_ref().map_or(sql.len(), |cut| cut.start), binder, title)?);
    if let Some(cut) = cut {
        edits.retain(|e| e.range.end <= cut.start || cut.end <= e.range.start);
        edits.push(Edit { range: cut, with: String::new() });
    }
    edits.sort_by_key(|e| (e.range.start, e.range.end));
    let mut entries: Vec<String> = moved.iter().map(|(_, range)| render(sql, range.clone(), &edits)).collect();
    entries.push(own(render(sql, code[main].span.start..sql.len(), &edits).trim_end().to_owned()));
    Ok(Body { cell, deps, entries, hoisted: moved.into_iter().map(|(name, _)| name).collect(), relations })
}

/// Rewrites one statement, or one SQL Server batch, when it holds a reference.
fn rewrite(unit: &str, resolver: &mut Resolver<'_, '_>, used: &mut Vec<String>) -> Result<Option<String>, String> {
    let kind = resolver.kind;
    let code = code(unit, kind);
    let refs: Vec<usize> =
        code.iter().enumerate().filter(|(_, l)| l.class == Class::Reference).map(|(k, _)| k).collect();
    if refs.is_empty() {
        return Ok(None);
    }
    same_under_both_string_modes(unit, kind)?;
    let statements: BTreeMap<usize, Vec<usize>> = match kind {
        DatabaseKind::Postgres => BTreeMap::from([(0, refs)]),
        DatabaseKind::SqlServer => {
            if defines_module(unit, &code) {
                return Err(MODULE.into());
            }
            let mut statements = BTreeMap::<usize, Vec<usize>>::new();
            for k in refs {
                let start = tsql::statement_around(unit, code[k].span.start).start;
                statements.entry(code.partition_point(|l| l.span.start < start)).or_default().push(k);
            }
            statements
        }
    };
    let mut edits = Vec::new();
    for (first, refs) in statements {
        edits.extend(statement_edits(unit, &code, first, &refs, resolver, used)?);
    }
    edits.sort_by_key(|e| (e.range.start, e.range.end));
    Ok(Some(render(unit, 0..unit.len(), &edits)))
}

/// The edits that give the statement starting at `code[first]` a WITH entry for each cell it reaches through `refs`.
fn statement_edits(
    unit: &str,
    code: &[Lexeme],
    first: usize,
    refs: &[usize],
    resolver: &mut Resolver<'_, '_>,
    used: &mut Vec<String>,
) -> Result<Vec<Edit>, String> {
    let kind = resolver.kind;
    let lead = &code[first];
    let (allowed, verbs) = match kind {
        DatabaseKind::Postgres => (
            lead.class == Class::Open || is_word(unit, Some(lead), PG_VERBS),
            "SELECT, WITH, VALUES, TABLE, INSERT, UPDATE, DELETE, and MERGE",
        ),
        DatabaseKind::SqlServer => {
            (is_word(unit, Some(lead), TSQL_VERBS), "SELECT, WITH, INSERT, UPDATE, DELETE, and MERGE")
        }
    };
    if !allowed {
        return Err(format!("A reference works only in {verbs} statements."));
    }
    let order = resolver.closure(refs.iter().map(|&k| title(&unit[code[k].span.clone()]).to_owned()))?;
    // Titles match exactly, but a case-insensitive SQL Server reads CTE names that differ only in case as one name.
    for (i, a) in order.iter().enumerate() {
        if let Some(b) = order[..i].iter().find(|b| fold(kind, cte_name(b)) == fold(kind, cte_name(a))) {
            return Err(format!("{b} and {a} differ only in case, which SQL Server can read as one name. Rename one."));
        }
    }
    let bodies: Vec<(&str, &Body)> = order.iter().map(|t| (t.as_str(), &resolver.bodies[t])).collect();
    let with = is_word(unit, Some(lead), &["WITH"]).then(|| with_list(unit, &code[first..], kind));
    let own_ctes: Vec<&str> = with.iter().flat_map(|w| w.entries.iter().map(|(name, _)| name.as_str())).collect();
    let statement = match kind {
        DatabaseKind::Postgres => unit,
        DatabaseKind::SqlServer => &unit[tsql::statement_around(unit, lead.span.start)],
    };
    let reads = relations(kind, statement);
    for (i, (title, body)) in bodies.iter().enumerate() {
        for hoisted in &body.hoisted {
            let elsewhere = bodies.iter().enumerate().any(|(j, (_, other))| {
                j != i && (other.relations.contains(hoisted) || other.hoisted.contains(hoisted))
            });
            if elsewhere || reads.contains(hoisted) || own_ctes.contains(&hoisted.as_str()) {
                return Err(format!(
                    "{title} defines the CTE {hoisted}, and this statement also reads or defines {hoisted}. Rename the CTE in {title}."
                ));
            }
        }
    }
    let list =
        bodies.iter().flat_map(|(_, body)| body.entries.iter().map(String::as_str)).collect::<Vec<_>>().join(",\n");
    let mut edits: Vec<Edit> = refs.iter().map(|&k| reference_edit(unit, code, k, kind)).collect();
    if let Some(with) = &with {
        for name in &own_ctes {
            if let Some(title) = order.iter().find(|t| fold(kind, cte_name(t)) == *name) {
                return Err(format!("This statement already has a CTE named {}.", cte_name(title)));
            }
            if with.recursive
                && let Some((title, _)) = bodies.iter().find(|(_, body)| body.relations.contains(*name))
            {
                return Err(format!("{title} reads {name}, which this WITH RECURSIVE also defines. Rename that CTE."));
            }
        }
        edits.push(Edit { range: with.head..with.head, with: format!(" {list},") });
    } else {
        let prefix = if kind == DatabaseKind::SqlServer { tsql_prefix(unit, code, first)? } else { "" };
        edits.push(Edit { range: lead.span.start..lead.span.start, with: format!("{prefix}WITH {list}\n") });
    }
    for title in order {
        if !used.contains(&title) {
            used.push(title);
        }
    }
    Ok(edits)
}

/// A view, procedure, function, or trigger owns its whole batch.
fn defines_module(unit: &str, code: &[Lexeme]) -> bool {
    let at = if is_word(unit, code.get(1), &["OR"]) && is_word(unit, code.get(2), &["ALTER"]) { 3 } else { 1 };
    is_word(unit, code.first(), &["CREATE", "ALTER"])
        && is_word(unit, code.get(at), &["PROC", "PROCEDURE", "FUNCTION", "VIEW", "TRIGGER"])
}

/// What a new WITH needs before it. T-SQL needs the statement before a CTE ended with `;`, and the one statement that
/// IF, ELSE, or WHILE governs cannot take a `;` before it.
fn tsql_prefix(unit: &str, code: &[Lexeme], first: usize) -> Result<&'static str, String> {
    let Some(prev) = first.checked_sub(1).map(|p| &code[p]) else { return Ok("") };
    if prev.class == Class::Semi {
        return Ok("");
    }
    let start = tsql::statement_around(unit, prev.span.start).start;
    let governing = code.get(code.partition_point(|l| l.span.start < start));
    if is_word(unit, Some(prev), &["ELSE"]) || is_word(unit, governing, &["IF", "WHILE"]) {
        return Err(CONTROL.into());
    }
    Ok(";")
}

#[cfg(test)]
mod tests;
