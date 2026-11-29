use crate::model::{
    CellReference, CellWrite, ColumnFilter, CompletionContext, DocOffset, DocRange, FilterOp, FormatEdit, FormatError,
    RunTarget, ScriptOutline, TableQuery,
};
use crate::model::{
    DatabaseKind, ExecutionUnitKind, Relation, TableOrderEdit, TableOrderView, TableScript, TableSortKey,
};
use crate::sql::{self, ByteTarget, DmlVerb, StmtKind, StmtSpan};

/// Converts between byte offsets and UTF-16 code units. Callers convert a script's statements in order, so each
/// conversion resumes from the last one, which keeps converting a whole script linear.
pub struct OffsetMap<'a> {
    text: &'a str,
    one_unit_per_byte: bool,
    /// The byte offset and the UTF-16 offset of the last conversion, on a char boundary.
    last: std::cell::Cell<(usize, u32)>,
}

impl<'a> OffsetMap<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, one_unit_per_byte: text.is_ascii(), last: std::cell::Cell::new((0, 0)) }
    }

    pub fn to_utf16(&self, byte: usize) -> DocOffset {
        let byte = byte.min(self.text.len());
        if self.one_unit_per_byte {
            return DocOffset(byte as u32);
        }
        let (from_byte, from_units) = match self.last.get() {
            (b, u) if b <= byte => (b, u),
            _ => (0, 0),
        };
        let units = from_units + self.text[from_byte..byte].encode_utf16().count() as u32;
        self.last.set((byte, units));
        DocOffset(units)
    }

    pub fn to_byte(&self, off: DocOffset) -> usize {
        if self.one_unit_per_byte {
            return (off.0 as usize).min(self.text.len());
        }
        let (start, mut units) = match self.last.get() {
            (b, u) if u <= off.0 => (b, u),
            _ => (0, 0),
        };
        for (i, ch) in self.text[start..].char_indices() {
            if units + ch.len_utf16() as u32 > off.0 {
                self.last.set((start + i, units));
                return start + i;
            }
            units += ch.len_utf16() as u32;
        }
        self.last.set((self.text.len(), units));
        self.text.len()
    }

    pub fn target(&self, target: RunTarget) -> ByteTarget {
        match target {
            RunTarget::All => ByteTarget::All,
            RunTarget::Cursor { offset } => ByteTarget::Cursor(self.to_byte(offset)),
            RunTarget::Selection { from, to } => {
                ByteTarget::Selection { from: self.to_byte(from), to: self.to_byte(to) }
            }
        }
    }

    pub fn range(&self, span: &StmtSpan) -> DocRange {
        DocRange { from: self.to_utf16(span.start), to: self.to_utf16(span.end) }
    }

    /// PG `ErrorPosition::Original(n)` is a 1-based character index within the statement.
    pub fn pg_position(&self, stmt: &StmtSpan, n: u32) -> DocOffset {
        let byte =
            stmt.text(self.text).char_indices().nth((n.max(1) - 1) as usize).map_or(stmt.end, |(b, _)| stmt.start + b);
        self.to_utf16(byte)
    }
}

/// `at_cursor` comes from `sql::pick`, so it names the statement a `Cursor` run would execute.
pub fn script_outline(text: &str, cursor: DocOffset, database_kind: DatabaseKind) -> ScriptOutline {
    if database_kind == DatabaseKind::SqlServer {
        let map = OffsetMap::new(text);
        let spans = sql::tsql::split_batches(text).unwrap_or_default();
        let picked = sql::tsql::pick(text, ByteTarget::Cursor(map.to_byte(cursor))).unwrap_or_default();
        return ScriptOutline {
            unit_kind: ExecutionUnitKind::Batch,
            statements: spans.iter().map(|s| map.range(s)).collect(),
            at_cursor: picked
                .first()
                .and_then(|p| spans.iter().position(|s| s == p))
                .and_then(|i| u16::try_from(i).ok()),
        };
    }
    let map = OffsetMap::new(text);
    let spans = sql::split_statements(text);
    let picked = sql::pick(&spans, text, ByteTarget::Cursor(map.to_byte(cursor)));
    ScriptOutline {
        unit_kind: crate::model::ExecutionUnitKind::Statement,
        statements: spans.iter().map(|s| map.range(s)).collect(),
        at_cursor: picked.first().and_then(|p| spans.iter().position(|s| s == p)).and_then(|i| u16::try_from(i).ok()),
    }
}

pub fn cell_references(text: &str, database_kind: DatabaseKind) -> Vec<CellReference> {
    let map = OffsetMap::new(text);
    sql::refs::find(text, database_kind)
        .into_iter()
        .map(|(span, name)| CellReference {
            range: DocRange { from: map.to_utf16(span.start), to: map.to_utf16(span.end) },
            name: name.to_owned(),
        })
        .collect()
}

pub fn completion_context(text: &str, cursor: DocOffset, database_kind: DatabaseKind) -> CompletionContext {
    let map = OffsetMap::new(text);
    let at = map.to_byte(cursor);
    if let Some(from) = sql::refs::typing_at(text, at, database_kind) {
        return CompletionContext::Reference { from: map.to_utf16(from) };
    }
    let Some(scope) = sql::scope_at(text, at, database_kind) else {
        return CompletionContext::None;
    };
    CompletionContext::Complete {
        from: map.to_utf16(scope.from_byte),
        expect: scope.expect,
        qualifier: scope.qualifier,
        relations: scope.relations,
        ctes: scope.ctes,
        keywords: scope.keywords.into_iter().map(str::to_owned).collect(),
        functions: scope.functions.into_iter().map(str::to_owned).collect(),
    }
}

/// A cursor formats the statement a `Cursor` run would execute, a selection every statement it
/// touches, and `All` the document. Each statement is formatted on its own; the text between them,
/// `;` included, is kept.
pub fn format_edit(text: &str, target: RunTarget, database_kind: DatabaseKind) -> Result<FormatEdit, FormatError> {
    if database_kind == DatabaseKind::SqlServer {
        let map = OffsetMap::new(text);
        let spans = match map.target(target) {
            ByteTarget::Selection { from, to } if from < to => sql::tsql::split_batches(text).and_then(|spans| {
                let touched: Vec<_> = spans.into_iter().filter(|s| s.start < to && from < s.end).collect();
                touched.iter().try_for_each(|s| sql::tsql::validate_batch(s.text(text)))?;
                Ok(touched)
            }),
            target => sql::tsql::pick(text, target),
        }
        .map_err(|_| FormatError::Unsupported)?;
        let (Some(first), Some(last)) = (spans.first(), spans.last()) else {
            return Err(FormatError::NothingToFormat);
        };
        let line_ending = sql::tsql::LineEnding::of(text);
        let insert = sql::tsql::format(&text[first.start..last.end], line_ending).map_err(|refusal| match refusal {
            sql::tsql::Refusal::ChangesTokens => FormatError::Unsafe,
            sql::tsql::Refusal::NoBatch => FormatError::NothingToFormat,
            _ => FormatError::Unsupported,
        })?;
        return Ok(FormatEdit { from: map.to_utf16(first.start), to: map.to_utf16(last.end), insert });
    }
    let map = OffsetMap::new(text);
    let spans = sql::split_statements(text);
    let picked = match map.target(target) {
        ByteTarget::Selection { from, to } if from < to => {
            spans.into_iter().filter(|s| s.start < to && from < s.end).collect()
        }
        target => sql::pick(&spans, text, target),
    };
    let (Some(first), Some(last)) = (picked.first(), picked.last()) else {
        return Err(FormatError::NothingToFormat);
    };
    let mut insert = String::new();
    let mut at = first.start;
    for span in &picked {
        insert.push_str(&text[at..span.start]);
        insert.push_str(&sql::format_statement(span.text(text))?);
        at = span.end;
    }
    Ok(FormatEdit { from: map.to_utf16(first.start), to: map.to_utf16(last.end), insert })
}

/// tokio-postgres exposes only the row count of a command completion, so the tag is rebuilt
/// from the classified verb the way Postgres would print it.
pub fn synthesize_tag(kind: &StmtKind, rows: u64) -> String {
    match kind {
        StmtKind::Begin => "BEGIN".into(),
        StmtKind::Commit | StmtKind::CommitAndChain => "COMMIT".into(),
        StmtKind::Rollback | StmtKind::RollbackTo | StmtKind::RollbackAndChain => "ROLLBACK".into(),
        StmtKind::Savepoint => "SAVEPOINT".into(),
        StmtKind::Release => "RELEASE".into(),
        StmtKind::Ddl(tag) | StmtKind::NoTxnBlock(tag) | StmtKind::Other(tag) => tag.clone(),
        StmtKind::Dml(DmlVerb::Insert) => format!("INSERT 0 {rows}"),
        StmtKind::Dml(DmlVerb::Update) => format!("UPDATE {rows}"),
        StmtKind::Dml(DmlVerb::Delete) => format!("DELETE {rows}"),
        StmtKind::Dml(DmlVerb::Merge) => format!("MERGE {rows}"),
        StmtKind::Query => format!("SELECT {rows}"),
        StmtKind::CopyStdio => "COPY".into(),
    }
}

pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn quote_if_needed(kind: DatabaseKind, name: &str) -> String {
    name_in(kind, name, &[sql::RESERVED, sql::TYPE_OR_FUNCTION_NAME])
}

pub fn quote_function_if_needed(kind: DatabaseKind, name: &str) -> String {
    name_in(kind, name, &[sql::NEVER_A_FUNCTION])
}

fn name_in(kind: DatabaseKind, name: &str, postgres_keywords: &[&[&str]]) -> String {
    let mut chars = name.chars();
    match kind {
        DatabaseKind::Postgres => {
            let plain = chars.next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
                && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '$');
            if plain && !postgres_keywords.iter().any(|k| k.contains(&name)) {
                name.to_owned()
            } else {
                quote_ident(name)
            }
        }
        DatabaseKind::SqlServer => {
            let plain = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '@' | '$' | '#'));
            if plain && !sql::tsql::RESERVED.contains(&name.to_ascii_uppercase().as_str()) {
                name.to_owned()
            } else {
                sql::tsql::quote_ident(name)
            }
        }
    }
}

pub fn quote_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// An `E'…'` literal, which reads a backslash the same whatever `standard_conforming_strings` is.
pub fn quote_escaped_literal(value: &str) -> String {
    format!("E'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

pub fn quote_ident_in(kind: DatabaseKind, name: &str) -> String {
    match kind {
        DatabaseKind::Postgres => quote_ident(name),
        DatabaseKind::SqlServer => sql::tsql::quote_ident(name),
    }
}

pub fn quote_literal_in(kind: DatabaseKind, value: &str) -> String {
    match kind {
        DatabaseKind::Postgres => quote_literal(value),
        DatabaseKind::SqlServer => sql::tsql::quote_literal(value),
    }
}

fn like_pattern(value: &str, prefix_only: bool) -> String {
    let escaped = value.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    quote_literal(&if prefix_only { format!("{escaped}%") } else { format!("%{escaped}%") })
}

fn filter_sql(f: &ColumnFilter) -> String {
    let col = quote_ident(&f.column);
    let lit = || quote_literal(&f.value);
    match f.op {
        FilterOp::Eq => format!("{col} = {}", lit()),
        FilterOp::Ne => format!("{col} <> {}", lit()),
        FilterOp::Lt => format!("{col} < {}", lit()),
        FilterOp::Le => format!("{col} <= {}", lit()),
        FilterOp::Gt => format!("{col} > {}", lit()),
        FilterOp::Ge => format!("{col} >= {}", lit()),
        FilterOp::Contains => format!("{col}::text ILIKE {}", like_pattern(&f.value, false)),
        FilterOp::StartsWith => format!("{col}::text ILIKE {}", like_pattern(&f.value, true)),
        FilterOp::IsNull => format!("{col} IS NULL"),
        FilterOp::NotNull => format!("{col} IS NOT NULL"),
    }
}

fn where_sql(q: &TableQuery) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !q.r#where.trim().is_empty() {
        parts.push(format!("({}\n)", q.r#where.trim()));
    }
    parts.extend(q.filters.iter().map(filter_sql));
    if parts.is_empty() { String::new() } else { format!(" WHERE {}", parts.join(" AND ")) }
}

fn from_sql(schema: &str, table: &str, q: &TableQuery) -> String {
    format!("FROM {}.{}{}", quote_ident(schema), quote_ident(table), where_sql(q))
}

pub fn browse_sql(schema: &str, table: &str, pk: &[String], q: &TableQuery, window: Option<(u32, u64)>) -> String {
    let mut sql = format!("SELECT * {}", from_sql(schema, table, q));
    let mut order: Vec<String> = Vec::new();
    if !q.order_by.trim().is_empty() {
        order.push(format!("{}\n", q.order_by.trim()));
    }
    let tiebreak_so_pages_never_overlap = pk.iter().map(|c| quote_ident(c));
    order.extend(tiebreak_so_pages_never_overlap);
    if !order.is_empty() {
        sql.push_str(&format!(" ORDER BY {}", order.join(", ")));
    }
    if let Some((limit, offset)) = window {
        sql.push_str(&format!(" LIMIT {limit} OFFSET {offset}"));
    }
    sql
}

pub fn count_sql(schema: &str, table: &str, q: &TableQuery) -> String {
    format!("SELECT count(*) {}", from_sql(schema, table, q))
}

fn value_sql(value: &Option<String>) -> String {
    value.as_deref().map_or_else(|| "NULL".into(), quote_literal)
}

fn key_sql(key: &[CellWrite]) -> String {
    key.iter()
        .map(|k| match &k.value {
            Some(v) => format!("{} = {}", quote_ident(&k.column), quote_literal(v)),
            None => format!("{} IS NULL", quote_ident(&k.column)),
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn target(schema: &str, table: &str) -> String {
    format!("{}.{}", quote_ident(schema), quote_ident(table))
}

pub fn insert_sql(schema: &str, table: &str, cells: &[CellWrite]) -> String {
    if cells.is_empty() {
        return format!("INSERT INTO {} DEFAULT VALUES", target(schema, table));
    }
    let cols: Vec<String> = cells.iter().map(|c| quote_ident(&c.column)).collect();
    let vals: Vec<String> = cells.iter().map(|c| value_sql(&c.value)).collect();
    format!("INSERT INTO {} ({}) VALUES ({})", target(schema, table), cols.join(", "), vals.join(", "))
}

pub fn update_sql(schema: &str, table: &str, key: &[CellWrite], set: &[CellWrite]) -> String {
    let assigns: Vec<String> =
        set.iter().map(|c| format!("{} = {}", quote_ident(&c.column), value_sql(&c.value))).collect();
    format!("UPDATE {} SET {} WHERE {}", target(schema, table), assigns.join(", "), key_sql(key))
}

pub fn delete_sql(schema: &str, table: &str, key: &[CellWrite]) -> String {
    format!("DELETE FROM {} WHERE {}", target(schema, table), key_sql(key))
}

#[cfg(test)]
mod tests;

pub fn pick(text: &str, target: ByteTarget, kind: DatabaseKind) -> Result<Vec<StmtSpan>, String> {
    match kind {
        DatabaseKind::Postgres => Ok(sql::pick(&sql::split_statements(text), text, target)),
        DatabaseKind::SqlServer => sql::tsql::pick(text, target),
    }
}
pub fn classify(text: &str, kind: DatabaseKind) -> StmtKind {
    match kind {
        DatabaseKind::Postgres => sql::classify(text),
        DatabaseKind::SqlServer => sql::tsql::classify(text),
    }
}
pub fn is_write(text: &str, kind: DatabaseKind) -> bool {
    match kind {
        DatabaseKind::Postgres => sql::history_is_write(text),
        DatabaseKind::SqlServer => sql::tsql::is_write(text),
    }
}

pub fn quote_ident_if_needed(name: &str) -> String {
    quote_if_needed(DatabaseKind::Postgres, name)
}

pub fn table_script(kind: DatabaseKind, schema: &str, table: &str) -> TableScript {
    let quote = match kind {
        DatabaseKind::Postgres => quote_ident_if_needed,
        DatabaseKind::SqlServer => sql::tsql::quote_ident,
    };
    let text = format!("SELECT * FROM {}.{}", quote(schema), quote(table));
    let mut accepted_texts = vec![text.clone()];
    if kind == DatabaseKind::Postgres {
        accepted_texts.push(format!("{text};"));
    }
    TableScript { text, accepted_texts }
}

pub fn table_order(
    kind: DatabaseKind,
    relation: Option<&Relation>,
    order_by: &str,
    edit: TableOrderEdit,
) -> Result<TableOrderView, String> {
    let parsed = match kind {
        DatabaseKind::Postgres => sql::order::parse(order_by),
        DatabaseKind::SqlServer => sql::tsql::parse_order_by(order_by),
    };
    if kind == DatabaseKind::SqlServer {
        let known = |name: &str| relation.is_some_and(|r| r.columns.iter().any(|c| c.name == name));
        let resolved =
            parsed.as_ref().is_some_and(|keys| keys.iter().all(|(name, _)| known(name))) && relation.is_some();
        match &edit {
            TableOrderEdit::Inspect if !resolved => return Ok(TableOrderView { sql: order_by.to_owned(), keys: None }),
            TableOrderEdit::Cycle { column, additive } => {
                if relation.is_none() {
                    return Err(
                        "Table columns are unavailable. Connect and refresh the table catalog before sorting.".into()
                    );
                }
                if !known(column) {
                    return Err(format!(
                        "Column {column:?} is not in this table's catalog. Refresh the catalog before sorting."
                    ));
                }
                if *additive && !resolved {
                    return Err("To add a header sort, ORDER BY must use exact table column names. Edit ORDER BY, or click without Shift to replace a simple column order.".into());
                }
            }
            TableOrderEdit::Inspect => {}
        }
    }
    let Some(mut keys) = parsed else {
        return Ok(TableOrderView { sql: order_by.to_owned(), keys: None });
    };
    if let TableOrderEdit::Cycle { column, additive } = edit {
        let previous = keys.iter().find(|(name, _)| *name == column).map(|(_, desc)| *desc);
        if !additive {
            keys.retain(|(name, _)| *name == column);
        }
        match previous {
            None => keys.push((column, false)),
            Some(false) => {
                if let Some((_, desc)) = keys.iter_mut().find(|(name, _)| *name == column) {
                    *desc = true;
                }
            }
            Some(true) => keys.retain(|(name, _)| *name != column),
        }
    } else {
        return Ok(TableOrderView {
            sql: order_by.to_owned(),
            keys: Some(keys.into_iter().map(|(column, desc)| TableSortKey { column, desc }).collect()),
        });
    }
    let sql = match kind {
        DatabaseKind::Postgres => keys
            .iter()
            .map(|(column, desc)| format!("{}{}", quote_ident(column), if *desc { " DESC" } else { "" }))
            .collect::<Vec<_>>()
            .join(", "),
        DatabaseKind::SqlServer => sql::tsql::format_order_by(&keys),
    };
    Ok(TableOrderView {
        sql,
        keys: Some(keys.into_iter().map(|(column, desc)| TableSortKey { column, desc }).collect()),
    })
}

pub fn table_browse(
    kind: DatabaseKind,
    schema: &str,
    table: &str,
    relation: Option<&Relation>,
    query: &TableQuery,
    window: Option<(u32, u64)>,
) -> Result<String, String> {
    let pk = relation.map(Relation::pk_columns).unwrap_or_default();
    match kind {
        DatabaseKind::Postgres => {
            let text = browse_sql(schema, table, &pk, query, window);
            if sql::split_statements(&text).len() != 1 {
                return Err("The filter must be a single expression.".into());
            }
            Ok(text)
        }
        DatabaseKind::SqlServer => {
            sql::tsql::validate_expression(&query.r#where, false)?;
            sql::tsql::validate_expression(&query.order_by, true)?;
            let projection = relation
                .map(|r| r.columns.iter().map(|c| sql::tsql::quote_ident(&c.name)).collect::<Vec<_>>().join(", "))
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "*".into());
            sql::tsql::browse_sql(
                schema,
                table,
                &projection,
                relation.map(|r| r.columns.as_slice()).unwrap_or_default(),
                &pk,
                query,
                window,
            )
        }
    }
}

pub fn table_count(
    kind: DatabaseKind,
    schema: &str,
    table: &str,
    relation: Option<&Relation>,
    query: &TableQuery,
) -> Result<String, String> {
    match kind {
        DatabaseKind::Postgres => {
            let text = count_sql(schema, table, query);
            if sql::split_statements(&text).len() != 1 {
                Err("The filter must be a single expression.".into())
            } else {
                Ok(text)
            }
        }
        DatabaseKind::SqlServer => {
            sql::tsql::validate_expression(&query.r#where, false)?;
            sql::tsql::count_sql(schema, table, relation.map(|r| r.columns.as_slice()).unwrap_or_default(), query)
        }
    }
}

#[cfg(test)]
pub(crate) mod text_commands_never_panic;
