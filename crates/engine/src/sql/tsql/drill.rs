//! Rewrites a grouped T-SQL `SELECT` into the `SELECT *` of the rows behind one of its result rows, as
//! `sql::drill` does for PostgreSQL. It keeps the `WITH`, `FROM`, and `WHERE` text as written and adds
//! one comparison per `GROUP BY` key, against a literal of the key column's own type. T-SQL's
//! `GROUP BY` cannot name an output alias or a position, so every key is an expression of the `FROM`.

use std::fmt;
use std::ops::Range;

use super::builtins::builtin;
use super::{Kind, RESERVED, STATEMENT_WORDS, Token, lex, quote_literal};
use crate::sql::drill::one_line;
use crate::sql::mssql_value::input_sql;

/// Why a T-SQL result cannot be drilled into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    Unclosed,
    Statements,
    NotSelect,
    SetOp,
    Variable,
    TempTable,
    Unvetted,
    Sample,
    Unreproducible,
    For,
    Option,
    Pivot,
    Window,
    NoFrom,
    NoGroupBy,
    GroupByAll,
    GroupingSets,
    Star,
    AliasKey,
    NotSelected,
    KeyType(String),
    KeyValue,
    NonAscii,
}

impl Refusal {
    /// The refusals of a result that has no groups at all, so it has no rows behind a point to read.
    pub(crate) fn ungrouped(&self) -> bool {
        matches!(self, Refusal::NotSelect | Refusal::NoFrom | Refusal::NoGroupBy)
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self {
            Refusal::Unclosed => "The chart's query has an unclosed quote, comment, or parenthesis.",
            Refusal::Statements => "The chart's batch is more than one statement.",
            Refusal::NotSelect => "The chart's query is not a SELECT.",
            Refusal::SetOp => "The chart's query uses UNION, INTERSECT, or EXCEPT.",
            Refusal::Variable => "The chart's query uses a variable.",
            Refusal::TempTable => {
                "The chart's query reads a #temporary table, which the new cell's session cannot see."
            }
            Refusal::Unvetted => "The chart's query calls functions that may not be safe to run again.",
            Refusal::Sample => "The chart's query uses TABLESAMPLE, so a new cell would read another sample.",
            Refusal::Unreproducible => {
                "The chart's query reads the time or the session in a GROUP BY key, its WITH, or its FROM, which a new cell would read again with other values."
            }
            Refusal::For => "The chart's query has a FOR XML, FOR JSON, or FOR BROWSE clause.",
            Refusal::Option => "The chart's query has an OPTION clause.",
            Refusal::Pivot => "The chart's query uses PIVOT or UNPIVOT.",
            Refusal::Window => "The chart's query has a WINDOW clause.",
            Refusal::NoFrom => "The chart's query has no FROM.",
            Refusal::NoGroupBy => "The chart's query has no GROUP BY.",
            Refusal::GroupByAll => "The chart's query uses GROUP BY ALL.",
            Refusal::GroupingSets => "The chart's query uses GROUPING SETS, ROLLUP, or CUBE.",
            Refusal::Star => "The chart's query selects * before a grouped column.",
            Refusal::AliasKey => "A GROUP BY column has the name of another column's alias. Rename the alias.",
            Refusal::NotSelected => "Each GROUP BY key must also be a column of the result.",
            Refusal::KeyType(t) => return write!(f, "A grouped {t} column cannot be compared to its text."),
            Refusal::KeyValue => "A grouped value cannot be read back as its type.",
            Refusal::NonAscii => {
                "A grouped varchar value is not plain ASCII, so its literal could spell another value in the column's code page."
            }
        };
        f.write_str(reason)
    }
}

/// Words before a trailing word that make it an operand rather than an alias.
const OPERAND_AFTER: &[&str] = &[
    "AND", "OR", "NOT", "IS", "IN", "LIKE", "BETWEEN", "ESCAPE", "AS", "CASE", "WHEN", "THEN", "ELSE", "COLLATE",
    "ZONE", "SOME", "ANY", "ALL", "EXISTS", "DISTINCT", "FROM",
];
/// Trailing words that end an expression instead of naming it.
const NEVER_ALIAS: &[&str] = &["END", "NULL"];

/// Words before `(` that are syntax, not calls. A bare name before `(` is a built-in or a table-valued
/// function of the default schema, so only `builtins::BUILTINS` run; a qualified name or a method call
/// is never vouched for.
const SYNTAX: &[&str] = &[
    // Grouping grammar, refused with its own reason.
    "CUBE",
    "ROLLUP",
    "SETS",
    // Type names that take a length, precision, or scale, as in `CONVERT(decimal(10, 2), x)`.
    "BINARY",
    "DATETIME2",
    "DATETIMEOFFSET",
    "DECIMAL",
    "FLOAT",
    "NUMERIC",
    "NVARCHAR",
    "TIME",
    "VARBINARY",
    "VARCHAR",
];

/// The functions whose first argument is a type or a date part, a keyword of any case.
const KEYWORD_FIRST: &[&str] = &[
    "CONVERT",
    "TRY_CONVERT",
    "DATEADD",
    "DATEDIFF",
    "DATEDIFF_BIG",
    "DATENAME",
    "DATEPART",
    "DATETRUNC",
    "DATE_BUCKET",
];

/// A grouped `SELECT`, cut into the text the rewrite keeps. Ranges are byte offsets into `sql`.
#[derive(Debug)]
pub(crate) struct Drill<'a> {
    sql: &'a str,
    with: Option<Range<usize>>,
    from: Range<usize>,
    filter: Option<Range<usize>>,
    keys: Vec<Key>,
}

/// One `GROUP BY` key: the result column that shows its value, and the expression that computes it.
#[derive(Debug)]
struct Key {
    column: u16,
    expr: Range<usize>,
}

/// A select item's expression, without its alias. `Unsure` holds both readings of a trailing word
/// that may be an alias or the end of the expression, as in `CURRENT_TIMESTAMP now`.
enum Item {
    Star,
    /// `alias` is the index of the alias token.
    Expr {
        expr: Range<usize>,
        alias: Option<usize>,
    },
    Unsure {
        with: Range<usize>,
        without: Range<usize>,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Clause {
    From,
    Where,
    GroupBy,
    Having,
    Window,
    OrderBy,
    For,
    Option,
    SetOp,
    Pivot,
}

/// How a key column's text becomes a literal of the column's own type.
enum Literal {
    /// The text is already a T-SQL number of the type: an integer, a decimal with its scale, or a bit.
    Number,
    /// A `varchar` literal, so a SQL collation compares it by its non-Unicode rules, as it grouped. The
    /// literal is read in the database's code page, so only ASCII spells the same in every column's.
    Varchar,
    Nvarchar,
    /// `CONVERT(float, N'…')` rounds some decimal texts to a neighbouring double, so both build the
    /// exact binary value instead.
    Float,
    Real,
    /// `mssql_value::input_sql`, which converts with an explicit style.
    Converted,
}

fn literal_kind(display: &str) -> Result<Literal, Refusal> {
    Ok(match display {
        "tinyint" | "smallint" | "int" | "bigint" | "integer" | "decimal" | "bit" => Literal::Number,
        "varchar" => Literal::Varchar,
        "nvarchar" => Literal::Nvarchar,
        "float" => Literal::Float,
        "real" => Literal::Real,
        "money" | "smallmoney" | "date" | "time" | "datetime" | "smalldatetime" | "datetime2" | "datetimeoffset"
        | "uniqueidentifier" | "varbinary" => Literal::Converted,
        _ => return Err(Refusal::KeyType(display.to_owned())),
    })
}

/// Whether a key column of this result type has a literal for each of its values.
pub(crate) fn comparable(display: &str) -> Result<(), Refusal> {
    literal_kind(display).map(|_| ())
}

fn number(text: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    match unsigned.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(unsigned),
    }
}

/// The finite value `text` shows, if `text` is exactly how the result shows that value, so no other
/// value shows the same text.
fn shown<F: std::str::FromStr + ToString>(text: &str, finite: impl Fn(&F) -> bool) -> Result<F, Refusal> {
    text.parse::<F>().ok().filter(|v| finite(v) && v.to_string() == text).ok_or(Refusal::KeyValue)
}

/// A T-SQL `float` expression of exactly `v`: an odd integer below 2^53, which converts exactly, times a
/// power of two, which `POWER` builds exactly down to the smallest subnormal.
fn exact_float(v: f64) -> String {
    let bits = v.to_bits();
    let sign = if v.is_sign_negative() { "-" } else { "" };
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1 << 52) - 1);
    let (mut mantissa, mut power) =
        if exponent == 0 { (fraction, -1074) } else { (fraction | 1 << 52, exponent - 1075) };
    if mantissa == 0 {
        return format!("{sign}CAST(0 AS float)");
    }
    let zeros = mantissa.trailing_zeros();
    mantissa >>= zeros;
    power += zeros as i32;
    match power {
        0 => format!("CAST({sign}{mantissa} AS float)"),
        _ => format!("CAST({sign}{mantissa} AS float) * POWER(CAST(2 AS float), {power})"),
    }
}

fn literal(display: &str, value: &str) -> Result<String, Refusal> {
    match literal_kind(display)? {
        Literal::Number if number(value) => Ok(value.to_owned()),
        Literal::Number => Err(Refusal::KeyValue),
        Literal::Varchar if value.is_ascii() => Ok(format!("'{}'", value.replace('\'', "''"))),
        Literal::Varchar => Err(Refusal::NonAscii),
        Literal::Nvarchar => Ok(quote_literal(value)),
        Literal::Float => Ok(exact_float(shown::<f64>(value, |v| v.is_finite())?)),
        Literal::Real => {
            Ok(format!("CAST({} AS real)", exact_float(f64::from(shown::<f32>(value, |v| v.is_finite())?))))
        }
        Literal::Converted => input_sql(display, value).map_err(|_| Refusal::KeyValue),
    }
}

struct Tokens<'a> {
    sql: &'a str,
    t: Vec<Token<'a>>,
    depth: Vec<u32>,
}

impl Tokens<'_> {
    fn word(&self, i: usize, word: &str) -> bool {
        self.t.get(i).is_some_and(|t| t.word(word))
    }
    fn word_in(&self, i: usize, words: &[&str]) -> bool {
        words.iter().any(|w| self.word(i, w))
    }
    fn sym(&self, i: usize, text: &str) -> bool {
        self.t.get(i).is_some_and(|t| t.kind == Kind::Symbol && t.text == text)
    }
    fn reserved(&self, i: usize) -> bool {
        self.word_in(i, RESERVED)
    }
    fn name(&self, i: usize) -> bool {
        self.t.get(i).is_some_and(|t| t.kind == Kind::Ident || (t.kind == Kind::Word && !self.reserved(i)))
    }
    fn alias(&self, i: usize) -> bool {
        self.name(i) || self.t.get(i).is_some_and(|t| t.kind == Kind::String)
    }
    /// The index of the `)` that closes the `(` at `open`.
    fn close(&self, open: usize) -> Option<usize> {
        (open + 1..self.t.len()).find(|&j| self.depth[j] == self.depth[open] && self.sym(j, ")"))
    }
    /// The source text from the first token to the last, comments between them included.
    fn span(&self, r: &Range<usize>) -> Range<usize> {
        self.t[r.start].start..self.t[r.end - 1].end
    }
    /// The source text between two tokens, trimmed of whitespace, comments kept.
    fn between(&self, after: usize, before: usize) -> Option<Range<usize>> {
        let start = self.t[after].end;
        let end = self.t.get(before).map_or(self.sql.len(), |t| t.start);
        let text = &self.sql[start..end];
        let lead = text.len() - text.trim_start().len();
        let inner = text.trim();
        (!inner.is_empty()).then(|| start + lead..start + lead + inner.len())
    }
    /// `a`, `t.a`, up to `server.db.s.t.a`, with no reserved word among them.
    fn column_ref(&self, r: &Range<usize>) -> bool {
        r.len() % 2 == 1 && r.clone().all(|i| if (i - r.start) % 2 == 1 { self.sym(i, ".") } else { self.name(i) })
    }
    /// A name's text, brackets and quotes removed, in lower case for a comparison that never misses.
    fn folded(&self, i: usize) -> String {
        let t = &self.t[i];
        let quoted = t.text.trim_start_matches(['N', 'n']);
        t.name().unwrap_or_else(|| quoted[1..quoted.len() - 1].replace("''", "'")).to_lowercase()
    }
    /// A word whose case never matters: a reserved word, a built-in function's name, or the type or date
    /// part that starts a `CAST` type or a `CONVERT` or `DATEADD`.
    fn keyword(&self, i: usize) -> bool {
        self.reserved(i)
            || (self.sym(i + 1, "(") && !(i > 0 && matches!(self.t[i - 1].text, "." | "::")))
            || (i > 0 && self.depth[i] > 0 && self.word(i - 1, "AS"))
            || (i > 1 && self.sym(i - 1, "(") && self.word_in(i - 2, KEYWORD_FIRST))
    }
    /// Whether two tokens read the same in any database: names alike in every byte, or keywords alike
    /// in any case. A database with a case-sensitive collation keeps `Region` and `region` apart.
    fn same_token(&self, i: usize, j: usize) -> bool {
        let (a, b) = (&self.t[i], &self.t[j]);
        match (a.kind, b.kind) {
            (Kind::Word, Kind::Word) if a.text.eq_ignore_ascii_case(b.text) => {
                a.text == b.text || (self.keyword(i) && self.keyword(j))
            }
            (Kind::Word | Kind::Ident, Kind::Word | Kind::Ident) => a.name() == b.name(),
            _ => a.kind == b.kind && a.text == b.text,
        }
    }
    fn same(&self, a: &Range<usize>, b: &Range<usize>) -> bool {
        a.len() == b.len() && a.clone().zip(b.clone()).all(|(i, j)| self.same_token(i, j))
    }
    /// Splits `r` at the commas outside parentheses.
    fn list(&self, r: Range<usize>) -> Vec<Range<usize>> {
        let base = self.depth.get(r.start).copied().unwrap_or(0);
        let mut out = Vec::new();
        let mut start = r.start;
        for i in r.clone() {
            if self.sym(i, ",") && self.depth[i] == base {
                out.push(start..i);
                start = i + 1;
            }
        }
        out.push(start..r.end);
        out
    }

    fn item(&self, r: Range<usize>) -> Item {
        let (a, b) = (r.start, r.end);
        if self.sym(b - 1, "*") && (b - a == 1 || self.sym(b - 2, ".")) {
            return Item::Star;
        }
        if b - a >= 3 && self.alias(a) && self.sym(a + 1, "=") {
            return Item::Expr { expr: a + 2..b, alias: Some(a) };
        }
        if b - a >= 3 && self.word(b - 2, "AS") && self.alias(b - 1) {
            return Item::Expr { expr: a..b - 2, alias: Some(b - 1) };
        }
        let plain = Item::Expr { expr: r.clone(), alias: None };
        if b - a < 2 || !self.alias(b - 1) || self.word_in(b - 1, NEVER_ALIAS) {
            return plain;
        }
        let prev = b - 2;
        let aliased = Item::Expr { expr: a..b - 1, alias: Some(b - 1) };
        match self.t[prev].kind {
            Kind::Word if self.word_in(prev, OPERAND_AFTER) => plain,
            Kind::Word if self.word_in(prev, NEVER_ALIAS) || self.column_ref(&(a..b - 1)) => aliased,
            Kind::Word => Item::Unsure { with: r.clone(), without: a..b - 1 },
            Kind::Ident | Kind::Number | Kind::String => aliased,
            Kind::Symbol if self.t[prev].text == ")" => aliased,
            _ => plain,
        }
    }

    fn clause(&self, i: usize) -> Option<Clause> {
        if self.t[i].kind != Kind::Word {
            return None;
        }
        let w = self.t[i].text.to_ascii_lowercase();
        Some(match w.as_str() {
            // `a IS DISTINCT FROM b`
            "from" if i > 0 && self.word(i - 1, "DISTINCT") => return None,
            "from" => Clause::From,
            "where" => Clause::Where,
            "group" if self.word(i + 1, "BY") => Clause::GroupBy,
            "having" => Clause::Having,
            "window" if self.name(i + 1) && self.word(i + 2, "AS") => Clause::Window,
            "order" if self.word(i + 1, "BY") => Clause::OrderBy,
            // `FROM t FOR SYSTEM_TIME AS OF …` is part of the FROM.
            "for" if self.word_in(i + 1, &["XML", "JSON", "BROWSE"]) => Clause::For,
            "option" if self.sym(i + 1, "(") => Clause::Option,
            "union" | "intersect" | "except" => Clause::SetOp,
            "pivot" | "unpivot" if self.sym(i + 1, "(") => Clause::Pivot,
            _ => return None,
        })
    }

    /// The index of the main `SELECT` after `WITH name [(cols)] AS (…), …`, noting each CTE's name.
    fn after_ctes(&self, mut i: usize, names: &mut Vec<usize>) -> Result<usize, Refusal> {
        loop {
            if !self.name(i) {
                return Err(Refusal::NotSelect);
            }
            names.push(i);
            i += 1;
            if self.sym(i, "(") {
                i = self.close(i).ok_or(Refusal::NotSelect)? + 1;
            }
            if !self.word(i, "AS") || !self.sym(i + 1, "(") {
                return Err(Refusal::NotSelect);
            }
            i = self.close(i + 1).ok_or(Refusal::NotSelect)? + 1;
            if !self.sym(i, ",") {
                break;
            }
            i += 1;
        }
        if self.word(i, "SELECT") { Ok(i) } else { Err(Refusal::NotSelect) }
    }

    fn qualified(&self, i: usize) -> bool {
        i > 0 && matches!(self.t[i - 1].text, "." | "::")
    }

    /// Refuses what the new cell cannot read the same way: a variable, a session's temporary table, a
    /// sample, and a call to anything but a built-in.
    fn vet(&self, ctes: &[usize]) -> Result<(), Refusal> {
        for (i, t) in self.t.iter().enumerate() {
            if matches!(t.kind, Kind::Variable | Kind::Reference) {
                return Err(Refusal::Variable);
            }
            if t.name().is_some_and(|n| n.starts_with('#') && !n.starts_with("##")) {
                return Err(Refusal::TempTable);
            }
            if t.word("TABLESAMPLE") {
                return Err(Refusal::Sample);
            }
            if self.sym(i + 1, "(") && matches!(t.kind, Kind::Word | Kind::Ident) && !ctes.contains(&i) {
                let vetted = !self.qualified(i)
                    && ((i > 0 && self.word(i - 1, "AS"))
                        || self.reserved(i)
                        || builtin(t).is_some()
                        || self.word_in(i, SYNTAX)
                        || (t.word("APPLY") && i > 0 && self.word_in(i - 1, &["CROSS", "OUTER"])));
                if !vetted {
                    return Err(Refusal::Unvetted);
                }
            }
        }
        Ok(())
    }

    /// Whether a token in `r` calls a built-in whose value another session at a later time may not
    /// see, as `GETDATE()` does, or names one without parentheses, as `CURRENT_TIMESTAMP` does.
    fn varies(&self, r: Range<usize>) -> bool {
        r.into_iter().any(|i| {
            !self.qualified(i)
                && (self.sym(i + 1, "(") || self.reserved(i))
                && builtin(&self.t[i]).is_some_and(|b| !b.reproducible)
        })
    }

    /// Refuses a statement word at the top level after the main `SELECT`, where a batch without
    /// semicolons starts its next statement.
    fn one_statement(&self, main: usize) -> Result<(), Refusal> {
        let mut cases = 0u32;
        for i in (main + 1..self.t.len()).filter(|&i| self.depth[i] == 0 && !self.sym(i - 1, ".")) {
            if self.word(i, "CASE") {
                cases += 1;
            } else if self.word(i, "END") && cases > 0 {
                cases -= 1;
            } else if (self.word(i, "ELSE") && cases > 0)
                || self.word(i, "WITH")
                || (self.word(i, "FETCH") && self.word_in(i - 1, &["ROW", "ROWS"]))
            {
            } else if self.word_in(i, STATEMENT_WORDS) {
                return Err(Refusal::Statements);
            }
        }
        Ok(())
    }
}

fn tokens(sql: &str) -> Result<Tokens<'_>, Refusal> {
    let mut t: Vec<Token<'_>> = lex(sql).map_err(|_| Refusal::Unclosed)?.into_iter().filter(|t| !t.comment()).collect();
    let semicolon = |t: &Token<'_>| t.kind == Kind::Symbol && t.text == ";";
    let lead = t.iter().take_while(|t| semicolon(t)).count();
    t.drain(..lead);
    while t.last().is_some_and(semicolon) {
        t.pop();
    }
    let mut depth = Vec::with_capacity(t.len());
    let mut d = 0u32;
    for token in &t {
        if token.kind == Kind::Symbol {
            match token.text {
                ")" => d = d.checked_sub(1).ok_or(Refusal::Unclosed)?,
                ";" => return Err(Refusal::Statements),
                _ => {}
            }
        }
        depth.push(d);
        if token.kind == Kind::Symbol && token.text == "(" {
            d += 1;
        }
    }
    if d != 0 {
        return Err(Refusal::Unclosed);
    }
    Ok(Tokens { sql, t, depth })
}

/// Plans the drill-down of one T-SQL batch, the SQL a result's `Origin` holds.
pub(crate) fn plan(sql: &str) -> Result<Drill<'_>, Refusal> {
    let tk = tokens(sql)?;
    let len = tk.t.len();
    let top: Vec<usize> = (0..len).filter(|&i| tk.depth[i] == 0).collect();
    let mut ctes = Vec::new();
    let main = match () {
        _ if tk.word(0, "SELECT") => 0,
        _ if tk.word(0, "WITH") => tk.after_ctes(1, &mut ctes)?,
        // A grouped statement after another, as in `DECLARE @x int = 1 SELECT … GROUP BY …`.
        _ if top.iter().any(|&i| tk.clause(i) == Some(Clause::GroupBy)) => return Err(Refusal::Statements),
        _ => return Err(Refusal::NotSelect),
    };
    if top.iter().any(|&i| tk.clause(i) == Some(Clause::SetOp)) {
        return Err(Refusal::SetOp);
    }
    tk.one_statement(main)?;
    let clauses: Vec<(Clause, usize)> =
        top.iter().filter(|&&i| i > main).filter_map(|&i| tk.clause(i).map(|c| (c, i))).collect();
    for (clause, refusal) in [
        (Clause::For, Refusal::For),
        (Clause::Option, Refusal::Option),
        (Clause::Pivot, Refusal::Pivot),
        (Clause::Window, Refusal::Window),
    ] {
        if clauses.iter().any(|(c, _)| *c == clause) {
            return Err(refusal);
        }
    }
    if top.iter().any(|&i| tk.word(i, "WITH") && tk.word_in(i + 1, &["ROLLUP", "CUBE"])) {
        return Err(Refusal::GroupingSets);
    }
    tk.vet(&ctes)?;
    let mut items_start = main + 1;
    if tk.word_in(items_start, &["ALL", "DISTINCT"]) {
        items_start += 1;
    }
    if tk.word(items_start, "TOP") {
        items_start += 1;
        if tk.sym(items_start, "(") {
            items_start = tk.close(items_start).ok_or(Refusal::NotSelect)? + 1;
        } else if tk.t.get(items_start).is_some_and(|t| t.kind == Kind::Number) {
            items_start += 1;
        } else {
            return Err(Refusal::NotSelect);
        }
        if tk.word(items_start, "PERCENT") {
            items_start += 1;
        }
        if tk.word(items_start, "WITH") && tk.word(items_start + 1, "TIES") {
            items_start += 2;
        }
    }
    let mut next = clauses.iter().copied().peekable();
    let Some((Clause::From, from_at)) = next.next() else { return Err(Refusal::NoFrom) };
    if from_at <= items_start {
        return Err(Refusal::NotSelect);
    }
    let end = |n: Option<&(Clause, usize)>| n.map_or(len, |(_, i)| *i);
    let from_end = end(next.peek());
    let from = tk.between(from_at, from_end).ok_or(Refusal::NoFrom)?;
    let filter = match next.next_if(|(c, _)| *c == Clause::Where) {
        Some((_, at)) => Some(tk.between(at, end(next.peek())).ok_or(Refusal::NotSelect)?),
        None => None,
    };
    let Some((Clause::GroupBy, group_at)) = next.next() else { return Err(Refusal::NoGroupBy) };
    let keys_start = group_at + 2;
    let keys_end = end(next.peek());
    if tk.word(keys_start, "ALL") {
        return Err(Refusal::GroupByAll);
    }
    if keys_start >= keys_end {
        return Err(Refusal::NoGroupBy);
    }
    // A key, or a column of the WITH or the FROM that a key reads, would take other values in the new
    // cell. The WHERE is kept as written and runs again at its own time, as on PostgreSQL.
    if tk.varies(0..main) || tk.varies(from_at..from_end) || tk.varies(keys_start..keys_end) {
        return Err(Refusal::Unreproducible);
    }

    let items: Vec<Item> = tk
        .list(items_start..from_at)
        .into_iter()
        .map(|r| if r.is_empty() { Item::Expr { expr: r, alias: None } } else { tk.item(r) })
        .collect();
    let mut keys: Vec<Key> = Vec::new();
    for key in tk.list(keys_start..keys_end) {
        let (column, expr) = match_key(&tk, &items, key)?;
        if items[..=column].iter().any(|i| matches!(i, Item::Star)) {
            return Err(Refusal::Star);
        }
        let column = u16::try_from(column).map_err(|_| Refusal::NotSelected)?;
        if !keys.iter().any(|k| k.column == column) {
            keys.push(Key { column, expr: tk.span(&expr) });
        }
    }
    Ok(Drill { sql, with: (main > 0).then(|| tk.t[0].start..tk.t[main - 1].end), from, filter, keys })
}

/// The select item a `GROUP BY` key names, and the expression to compare: the same expression, or the
/// same column where one of the two names it bare.
fn match_key(tk: &Tokens<'_>, items: &[Item], key: Range<usize>) -> Result<(usize, Range<usize>), Refusal> {
    let first = key.start;
    if key.is_empty()
        || (tk.word_in(first, &["ROLLUP", "CUBE"]) && tk.sym(first + 1, "("))
        || (tk.word(first, "GROUPING") && tk.word(first + 1, "SETS"))
    {
        return Err(Refusal::GroupingSets);
    }
    if tk.sym(first, "(")
        && tk.close(first) == Some(key.end - 1)
        && (key.len() == 2 || tk.list(first + 1..key.end - 1).len() > 1)
    {
        return Err(Refusal::GroupingSets);
    }
    for (i, item) in items.iter().enumerate() {
        let readings: &[&Range<usize>] = match item {
            Item::Star => &[],
            Item::Expr { expr, .. } => &[expr],
            Item::Unsure { with, without } => &[with, without],
        };
        if let Some(expr) = readings.iter().find(|r| !r.is_empty() && tk.same(r, &key)) {
            return Ok((i, (*expr).clone()));
        }
    }
    // The query ran, so a bare name resolved to one column of the FROM: the one a qualified name of the
    // same column name reads.
    if tk.column_ref(&key) {
        let name = tk.t[key.end - 1].name();
        for (i, item) in items.iter().enumerate() {
            if let Item::Expr { expr, .. } = item
                && tk.column_ref(expr)
                && (key.len() == 1 || expr.len() == 1)
                && tk.t[expr.end - 1].name() == name
            {
                return Ok((i, expr.clone()));
            }
        }
    }
    if key.len() == 1 && tk.name(first) {
        let name = tk.folded(first);
        let alias = |item: &Item| match item {
            Item::Expr { alias: Some(a), .. } => tk.folded(*a) == name,
            Item::Unsure { with, .. } => tk.folded(with.end - 1) == name,
            _ => false,
        };
        if items.iter().any(alias) {
            return Err(Refusal::AliasKey);
        }
    }
    if items.iter().any(|i| matches!(i, Item::Star)) { Err(Refusal::Star) } else { Err(Refusal::NotSelected) }
}

impl Drill<'_> {
    /// The result columns whose values pick the rows, one per distinct `GROUP BY` key.
    pub(crate) fn columns(&self) -> impl Iterator<Item = u16> + '_ {
        self.keys.iter().map(|k| k.column)
    }

    /// The rows behind the result row whose key columns, of result types `types`, hold `values`, both
    /// in the order of `columns`.
    pub(crate) fn sql(&self, types: &[&str], values: &[Option<String>], title: &str) -> Result<String, Refusal> {
        let label = values.iter().map(|v| v.as_deref().unwrap_or("NULL")).collect::<Vec<_>>().join(", ");
        let mut out = format!("-- Rows behind {} in {}\n", one_line(&label), one_line(title));
        if let Some(with) = &self.with {
            out.push_str(&self.sql[with.clone()]);
            out.push('\n');
        }
        out.push_str("SELECT *\nFROM ");
        out.push_str(&self.sql[self.from.clone()]);
        let mut joiner = "\nWHERE ";
        if let Some(filter) = &self.filter {
            let text = &self.sql[filter.clone()];
            let comment = lex(text).ok().and_then(|t| t.last().map(|t| t.kind == Kind::LineComment));
            let newline = if comment == Some(true) { "\n" } else { "" };
            out.push_str(&format!("\nWHERE ({text}{newline})"));
            joiner = "\n  AND ";
        }
        for ((key, display), value) in self.keys.iter().zip(types).zip(values) {
            let expr = &self.sql[key.expr.clone()];
            let test = match value {
                None => "IS NULL".to_owned(),
                Some(v) => format!("= {}", literal(display, v)?),
            };
            out.push_str(&format!("{joiner}({expr}) {test}"));
            joiner = "\n  AND ";
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
