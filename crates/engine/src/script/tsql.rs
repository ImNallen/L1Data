use super::{Ddl, Privilege, privileges};
use crate::sql::tsql::{module_name, quote_ident as ident, quote_literal};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    pub schema: String,
    pub name: String,
    pub ansi_nulls: bool,
    pub columns: Vec<Column>,
    pub keys: Vec<Key>,
    pub foreign_keys: Vec<ForeignKey>,
    pub checks: Vec<Check>,
    pub indexes: Vec<Index>,
    pub statistics: Vec<Statistics>,
    pub triggers: Vec<Trigger>,
    pub heap: Option<Storage>,
    pub large_values: Option<Place>,
    pub lock_escalation: String,
    /// The `sp_tableoption` in-row limit for text, ntext, and image values.
    pub text_in_row: Option<i32>,
    pub large_values_out_of_row: bool,
    /// Change tracking, and whether it tracks which columns changed.
    pub change_tracking: Option<bool>,
    pub period: Option<(String, String)>,
    pub versioning: Option<Versioning>,
    pub history_of: Option<(String, String)>,
    pub properties: Vec<Property>,
    pub classifications: Vec<Classification>,
    pub privileges: Vec<Privilege>,
    pub omitted: Vec<Omitted>,
}

/// A property the script cannot recreate, which it names in a warning instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Omitted {
    /// SQL Server hides grants to principals a login without VIEW DEFINITION on the database cannot see.
    UnseenPrivileges,
    UnseenClassifications,
    /// An owner set by `ALTER AUTHORIZATION`. The replayed object belongs to its schema's owner.
    Owner(String),
    /// The owner an `EXECUTE AS OWNER` module runs as, which the replayed module may not share.
    RunsAsOwner(String),
    ChangeDataCapture,
    FullTextIndex,
    HypotheticalIndex(String),
    /// A numbered procedure after the first, such as `;2`, which `OBJECT_DEFINITION` leaves out.
    NumberedProcedure(String),
    /// A signature or counter signature, such as `signature by certificate`, by the named key.
    Signature {
        kind: String,
        by: String,
    },
}

impl Omitted {
    fn warning(&self, object: &str) -> String {
        match self {
            Omitted::UnseenPrivileges => format!(
                "a complete privilege list for {object}, because this login lacks VIEW DEFINITION on the database"
            ),
            Omitted::UnseenClassifications => format!(
                "every sensitivity classification on {object}, because this login lacks VIEW ANY SENSITIVITY CLASSIFICATION"
            ),
            Omitted::Owner(owner) => format!("owner {} of {object}, set by ALTER AUTHORIZATION", ident(owner)),
            Omitted::RunsAsOwner(owner) => {
                format!("the owner {} that EXECUTE AS OWNER on {object} runs as", ident(owner))
            }
            Omitted::ChangeDataCapture => format!("change data capture on {object}"),
            Omitted::FullTextIndex => format!("full-text index on {object}"),
            Omitted::HypotheticalIndex(index) => format!("hypothetical index {} on {object}", ident(index)),
            Omitted::NumberedProcedure(number) => format!("numbered procedure {object};{number}"),
            Omitted::Signature { kind, by } => format!("{kind} {} on {object}", ident(by)),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Classification {
    pub column: String,
    pub label: Option<String>,
    pub label_id: Option<String>,
    pub information_type: Option<String>,
    pub information_type_id: Option<String>,
    pub rank: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub type_name: String,
    pub collation: Option<String>,
    pub nullable: bool,
    pub identity: Option<(String, String)>,
    pub not_for_replication: bool,
    pub computed: Option<Computed>,
    pub default: Option<(String, String)>,
    pub sparse: bool,
    pub column_set: bool,
    pub rowguidcol: bool,
    pub masked: Option<String>,
    pub generated: u8,
    pub hidden: bool,
    pub ansi_padding_off: bool,
    pub filestream: bool,
    pub encrypted: bool,
    /// SQL Server hides a computed column's expression and a default's definition from a login
    /// without VIEW DEFINITION, while it still shows the column.
    pub unreadable_computed: bool,
    /// The name of a default constraint whose definition this login cannot read.
    pub hidden_default: Option<String>,
    /// A default or rule object bound with `sp_bindefault` or `sp_bindrule`.
    pub bound_default: Option<Bound>,
    pub bound_rule: Option<Bound>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bound {
    Object {
        schema: String,
        name: String,
    },
    /// SQL Server shows that a column has a bound object, but not which, to a login that cannot see it.
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Computed {
    pub definition: String,
    pub persisted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub name: String,
    pub primary: bool,
    pub clustered: bool,
    pub columns: Vec<(String, bool)>,
    pub storage: Storage,
    pub computed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    pub disabled: bool,
    pub untrusted: bool,
    pub not_for_replication: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKey {
    pub name: String,
    pub columns: Vec<String>,
    pub ref_schema: String,
    pub ref_table: String,
    pub ref_columns: Vec<String>,
    pub on_delete: String,
    pub on_update: String,
    pub state: State,
    pub after_indexes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    /// `sys.check_constraints.definition` carries its own parentheses. SQL Server hides it from a
    /// login without VIEW DEFINITION.
    pub definition: Option<String>,
    pub state: State,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    pub name: String,
    pub kind: u8,
    pub unique: bool,
    pub keys: Vec<(String, bool)>,
    /// SQL Server marks a nonclustered columnstore index's columns as included.
    pub include: Vec<String>,
    pub order: Vec<String>,
    pub filter: Option<String>,
    pub on_view: bool,
    pub storage: Storage,
    pub computed: bool,
    /// The index has a filter whose text SQL Server hides from this login.
    pub unreadable_filter: bool,
}

/// Statistics created by `CREATE STATISTICS`, which an index or the optimizer did not make.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Statistics {
    pub name: String,
    pub columns: Vec<String>,
    pub filter: Option<String>,
    pub unreadable_filter: bool,
    pub no_recompute: bool,
    pub auto_drop: bool,
    /// Fails on the unpartitioned table the script creates.
    pub incremental: bool,
    /// Replays as no persisted sample, because the table the script creates is empty.
    pub persisted_sample: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Storage {
    pub fill_factor: u8,
    pub pad_index: bool,
    pub ignore_dup_key: bool,
    pub no_recompute: bool,
    pub deny_row_locks: bool,
    pub deny_page_locks: bool,
    pub sequential_key: bool,
    pub compression: Option<String>,
    pub xml_compression: bool,
    pub compression_delay: Option<i32>,
    pub disabled: bool,
    pub place: Option<Place>,
    pub unscripted: Unscripted,
}

/// Index options the script warns about and never writes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unscripted {
    pub incremental: bool,
    pub suppress_dup_key_messages: bool,
    /// The script writes the first partition's compression for the whole index or heap.
    pub mixed_compression: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Filegroup(String),
    PartitionScheme(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versioning {
    pub schema: String,
    pub name: String,
    pub retention: Option<(i32, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Module {
    pub schema: String,
    pub name: String,
    pub definition: String,
    pub ansi_nulls: bool,
    pub quoted_identifier: bool,
    pub disabled_on: Option<String>,
    /// The events this trigger fires `First` or `Last` for, as `sp_settriggerorder` set them.
    pub order: Vec<(String, String)>,
    /// A DML trigger's table, by schema and name.
    pub parent: Option<(String, String)>,
    pub properties: Vec<Property>,
    pub privileges: Vec<Privilege>,
    pub omitted: Vec<Omitted>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trigger {
    Text(Module),
    Clr { schema: String, name: String },
    Encrypted { schema: String, name: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub module: Module,
    pub indexes: Vec<Index>,
    pub statistics: Vec<Statistics>,
    pub triggers: Vec<Trigger>,
    pub properties: Vec<Property>,
    pub privileges: Vec<Privilege>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub name: String,
    pub value: Option<String>,
    pub base_type: Option<String>,
    pub levels: Vec<(String, String)>,
}

/// Indexed views and filtered indexes can be created only under these options.
const INDEX_OPTIONS: &str = "SET ANSI_NULLS, ANSI_PADDING, ANSI_WARNINGS, ARITHABORT, CONCAT_NULL_YIELDS_NULL, QUOTED_IDENTIFIER ON;\nSET NUMERIC_ROUNDABORT OFF;\nGO\n";

pub fn qualified(schema: &str, name: &str) -> String {
    format!("{}.{}", ident(schema), ident(name))
}

pub fn table(t: &Table) -> Ddl {
    let mut warnings = vec![];
    let name = qualified(&t.schema, &t.name);
    if let Some((schema, history_of)) = &t.history_of {
        warnings.push(format!("history table role for {} on {name}", qualified(schema, history_of)));
    }
    if let Some(place) = &t.large_values {
        warnings.push(format!("{} for large values on {name}", place.describe()));
    }
    let mut body: Vec<String> = t.columns.iter().map(|c| column(c, &name, &mut warnings)).collect();
    body.extend(t.keys.iter().map(|k| key(k, &name, &mut warnings)));
    let (late, early): (Vec<&ForeignKey>, Vec<&ForeignKey>) = t.foreign_keys.iter().partition(|f| f.after_indexes);
    body.extend(early.iter().map(|f| foreign_key(f)));
    for c in &t.checks {
        match &c.definition {
            Some(definition) => {
                body.push(format!("CONSTRAINT {} CHECK {}{definition}", ident(&c.name), replication(&c.state)))
            }
            None => warnings.push(format!(
                "check constraint {} on {name}, whose definition this login cannot read",
                ident(&c.name)
            )),
        }
    }
    if let Some((start, end)) = &t.period {
        body.push(format!("PERIOD FOR SYSTEM_TIME ({}, {})", ident(start), ident(end)));
    }
    let mut with = vec![];
    if let Some(heap) = &t.heap {
        storage_warnings(heap, "", &name, &mut warnings);
        with.extend(options(heap));
    }
    if let Some(v) = &t.versioning {
        let retention =
            v.retention.as_ref().map_or(String::new(), |(n, unit)| format!(", HISTORY_RETENTION_PERIOD = {n} {unit}S"));
        with.push(format!("SYSTEM_VERSIONING = ON (HISTORY_TABLE = {}{retention})", qualified(&v.schema, &v.name)));
    }
    let with = if with.is_empty() { String::new() } else { format!(" WITH ({})", with.join(", ")) };
    let set = if t.keys.iter().any(|k| k.computed) { INDEX_OPTIONS } else { "" };
    let mut parts = vec![format!(
        "{}{set}CREATE TABLE {name} (\n    {}\n){with};\nGO\n",
        set_options(t.ansi_nulls, true),
        body.join(",\n    ")
    )];
    let states: Vec<String> = early
        .iter()
        .map(|f| (&f.name, &f.state))
        .chain(t.checks.iter().filter(|c| c.definition.is_some()).map(|c| (&c.name, &c.state)))
        .filter_map(|(constraint, state)| constraint_state(&name, constraint, state))
        .collect();
    if !states.is_empty() {
        parts.push(format!("{}\nGO\n", states.join("\n")));
    }
    let binds: Vec<String> = t.columns.iter().flat_map(|c| bindings(c, &name, &mut warnings)).collect();
    if !binds.is_empty() {
        parts.push(format!("{}\nGO\n", binds.join("\n")));
    }
    let mut settings = vec![];
    if let Some(limit) = t.text_in_row {
        settings.push(format!(
            "EXEC sys.sp_tableoption @TableNamePattern = {}, @OptionName = N'text in row', @OptionValue = N'{limit}';",
            quote_literal(&name)
        ));
    }
    if t.large_values_out_of_row {
        settings.push(format!("EXEC sys.sp_tableoption @TableNamePattern = {}, @OptionName = N'large value types out of row', @OptionValue = N'1';", quote_literal(&name)));
    }
    if let Some(columns) = t.change_tracking {
        let columns = if columns { " WITH (TRACK_COLUMNS_UPDATED = ON)" } else { "" };
        settings.push(format!(
            "IF EXISTS (SELECT 1 FROM sys.change_tracking_databases WHERE database_id = DB_ID())\n    ALTER TABLE {name} ENABLE CHANGE_TRACKING{columns};\nELSE\n    PRINT {};",
            quote_literal(&format!("Change tracking on {name} was not enabled, because the database has change tracking off."))
        ));
    }
    if t.lock_escalation != "TABLE" {
        settings.push(format!("ALTER TABLE {name} SET (LOCK_ESCALATION = {});", t.lock_escalation));
    }
    if !settings.is_empty() {
        parts.push(format!("{}\nGO\n", settings.join("\n")));
    }
    if !t.classifications.is_empty() {
        parts.push(format!("{}GO\n", t.classifications.iter().map(|c| classification(&name, c)).collect::<String>()));
    }
    let disabled_keys = t.keys.iter().filter(|k| k.storage.disabled).map(|k| k.name.as_str());
    let late: Vec<String> = late
        .iter()
        .map(|f| {
            let state = constraint_state(&name, &f.name, &f.state).map_or(String::new(), |s| format!("{s}\n"));
            format!("ALTER TABLE {name} ADD {};\n{state}GO\n", foreign_key(f))
        })
        .collect();
    let hidden: Vec<&str> = t
        .checks
        .iter()
        .filter(|c| c.definition.is_none())
        .map(|c| c.name.as_str())
        .chain(t.columns.iter().filter_map(|c| c.hidden_default.as_deref()))
        .collect();
    let props: Vec<Property> = t
        .properties
        .iter()
        .filter(|p| !p.part().is_some_and(|(kind, constraint)| kind == "CONSTRAINT" && hidden.contains(&constraint)))
        .cloned()
        .collect();
    parts.extend(dependents(
        &name,
        disabled_keys,
        &t.indexes,
        &t.statistics,
        &late,
        &t.triggers,
        &props,
        &mut warnings,
    ));
    warnings.extend(privileges(&name, &t.privileges));
    warnings.extend(t.omitted.iter().map(|o| o.warning(&name)));
    Ddl { text: parts.join("\n"), warnings }
}

pub fn view(v: &View) -> Ddl {
    let mut warnings = vec![];
    let name = qualified(&v.module.schema, &v.module.name);
    let mut parts = vec![module_text(&v.module, &mut warnings)];
    parts.extend(dependents(
        &name,
        std::iter::empty(),
        &v.indexes,
        &v.statistics,
        &[],
        &v.triggers,
        &v.properties,
        &mut warnings,
    ));
    warnings.extend(privileges(&name, &v.privileges));
    Ddl { text: parts.join("\n"), warnings }
}

pub fn index(i: &Index, table: &str, props: &[Property]) -> Option<Ddl> {
    let mut warnings = vec![];
    let text = index_text(i, table, &mut warnings)?;
    Some(standalone(text, &i.name, i.storage.disabled, table, props, warnings))
}

pub fn key_script(k: &Key, table: &str, props: &[Property]) -> Ddl {
    let mut warnings = vec![];
    let set = if k.computed { INDEX_OPTIONS } else { "" };
    let text = format!("{set}ALTER TABLE {table} ADD {};\nGO\n", key(k, table, &mut warnings));
    standalone(text, &k.name, k.storage.disabled, table, props, warnings)
}

fn standalone(
    mut text: String,
    name: &str,
    disabled: bool,
    table: &str,
    props: &[Property],
    mut warnings: Vec<String>,
) -> Ddl {
    if let Some(properties) = properties(props, &mut warnings) {
        text.push('\n');
        text.push_str(&properties);
    }
    if disabled {
        text.push_str(&disable(table, &[name]));
    }
    Ddl { text, warnings }
}

pub fn module(m: &Module) -> Ddl {
    let mut warnings = vec![];
    let mut text = module_text(m, &mut warnings);
    if let Some(properties) = properties(&m.properties, &mut warnings) {
        text.push('\n');
        text.push_str(&properties);
    }
    warnings.extend(privileges(&qualified(&m.schema, &m.name), &m.privileges));
    Ddl { text, warnings }
}

/// Indexes disable last, because a disabled clustered index makes its table unreadable to every
/// later step.
#[expect(clippy::too_many_arguments, reason = "predates the clippy gate; group these arguments into a struct")]
fn dependents<'a>(
    name: &str,
    disabled_keys: impl Iterator<Item = &'a str>,
    indexes: &'a [Index],
    statistics: &[Statistics],
    after_indexes: &[String],
    triggers: &[Trigger],
    props: &[Property],
    warnings: &mut Vec<String>,
) -> Vec<String> {
    let mut parts = vec![];
    let mut left_out = vec![];
    for i in indexes {
        match index_text(i, name, warnings) {
            Some(text) => parts.push(text),
            None => left_out.push(("INDEX", i.name.as_str())),
        }
    }
    parts.extend(after_indexes.iter().cloned());
    let statistics: String = statistics.iter().filter_map(|s| statistics_text(s, name, warnings)).collect();
    if !statistics.is_empty() {
        parts.push(format!("{statistics}GO\n"));
    }
    for t in triggers {
        match t {
            Trigger::Text(m) => parts.push(module_text(m, warnings)),
            Trigger::Clr { schema, name: trigger } => {
                warnings.push(format!("CLR trigger {} on {name}", qualified(schema, trigger)));
                left_out.push(("TRIGGER", trigger));
            }
            Trigger::Encrypted { schema, name: trigger } => {
                warnings.push(format!(
                    "trigger {} on {name}, whose text is encrypted or hidden from this login",
                    qualified(schema, trigger)
                ));
                left_out.push(("TRIGGER", trigger));
            }
        }
    }
    let props: Vec<Property> =
        props.iter().filter(|p| !p.part().is_some_and(|part| left_out.contains(&part))).cloned().collect();
    parts.extend(properties(&props, warnings));
    let disabled: Vec<&str> = disabled_keys
        .chain(
            indexes.iter().filter(|i| i.storage.disabled && matches!(i.kind, 1 | 2 | 5 | 6)).map(|i| i.name.as_str()),
        )
        .collect();
    if !disabled.is_empty() {
        parts.push(disable(name, &disabled));
    }
    parts
}

fn disable(table: &str, names: &[&str]) -> String {
    names
        .iter()
        .map(|n| format!("ALTER INDEX {} ON {table} DISABLE;\n", ident(n)))
        .chain(std::iter::once("GO\n".to_owned()))
        .collect()
}

fn column(c: &Column, table: &str, warnings: &mut Vec<String>) -> String {
    let name = ident(&c.name);
    let path = format!("{table}.{name}");
    for (on, property) in
        [(c.ansi_padding_off, "ANSI_PADDING OFF"), (c.filestream, "FILESTREAM"), (c.encrypted, "Always Encrypted")]
    {
        if on {
            warnings.push(format!("{property} on {path}"));
        }
    }
    for (on, what) in [(c.unreadable_computed, "the computed expression"), (c.hidden_default.is_some(), "the default")]
    {
        if on {
            warnings.push(format!("{what} of {path}, which this login cannot read"));
        }
    }
    if let Some(computed) = &c.computed {
        let persisted =
            if computed.persisted { if c.nullable { " PERSISTED" } else { " PERSISTED NOT NULL" } } else { "" };
        return format!("{name} AS {}{persisted}", computed.definition);
    }
    let mut out = format!("{name} {}", c.type_name);
    if let Some(collation) = &c.collation {
        out.push_str(&format!(" COLLATE {collation}"));
    }
    if c.sparse {
        out.push_str(" SPARSE");
    }
    if c.column_set {
        out.push_str(" COLUMN_SET FOR ALL_SPARSE_COLUMNS");
    }
    if let Some(function) = &c.masked {
        out.push_str(&format!(" MASKED WITH (FUNCTION = '{}')", function.replace('\'', "''")));
    }
    if let Some((seed, increment)) = &c.identity {
        out.push_str(&format!(" IDENTITY({seed},{increment})"));
        if c.not_for_replication {
            out.push_str(" NOT FOR REPLICATION");
        }
    }
    let generated = match c.generated {
        0 => None,
        1 => Some("ROW START"),
        2 => Some("ROW END"),
        7 => Some("TRANSACTION_ID START"),
        8 => Some("TRANSACTION_ID END"),
        9 => Some("SEQUENCE_NUMBER START"),
        10 => Some("SEQUENCE_NUMBER END"),
        kind => {
            warnings.push(format!("GENERATED ALWAYS type {kind} on {path}"));
            None
        }
    };
    if let Some(generated) = generated {
        out.push_str(&format!(" GENERATED ALWAYS AS {generated}"));
        if c.hidden {
            out.push_str(" HIDDEN");
        }
    }
    if c.rowguidcol {
        out.push_str(" ROWGUIDCOL");
    }
    out.push_str(if c.nullable { " NULL" } else { " NOT NULL" });
    if let Some((constraint, definition)) = &c.default {
        out.push_str(&format!(" CONSTRAINT {} DEFAULT {definition}", ident(constraint)));
    }
    out
}

fn bindings(c: &Column, table: &str, warnings: &mut Vec<String>) -> Vec<String> {
    let path = format!("{table}.{}", ident(&c.name));
    [(&c.bound_default, "default", "sp_bindefault @defname"), (&c.bound_rule, "rule", "sp_bindrule @rulename")]
        .into_iter()
        .filter_map(|(bound, what, procedure)| match bound.as_ref()? {
            Bound::Object { schema, name } => Some(format!(
                "EXEC sys.{procedure} = {}, @objname = {};",
                quote_literal(&qualified(schema, name)),
                quote_literal(&path)
            )),
            Bound::Hidden => {
                warnings.push(format!("the {what} bound to {path}, which this login cannot see"));
                None
            }
        })
        .collect()
}

fn classification(table: &str, c: &Classification) -> String {
    let mut options: Vec<String> = [
        ("LABEL", &c.label),
        ("LABEL_ID", &c.label_id),
        ("INFORMATION_TYPE", &c.information_type),
        ("INFORMATION_TYPE_ID", &c.information_type_id),
    ]
    .into_iter()
    .filter_map(|(option, value)| value.as_ref().map(|v| format!("{option} = {}", quote_literal(v))))
    .collect();
    options.extend(c.rank.as_ref().map(|rank| format!("RANK = {rank}")));
    format!("ADD SENSITIVITY CLASSIFICATION TO {table}.{} WITH ({});\n", ident(&c.column), options.join(", "))
}

fn sorted(columns: &[(String, bool)]) -> String {
    columns
        .iter()
        .map(|(c, desc)| format!("{} {}", ident(c), if *desc { "DESC" } else { "ASC" }))
        .collect::<Vec<_>>()
        .join(", ")
}

fn names(columns: &[String]) -> String {
    columns.iter().map(|c| ident(c)).collect::<Vec<_>>().join(", ")
}

fn clustering(clustered: bool) -> &'static str {
    if clustered { "CLUSTERED" } else { "NONCLUSTERED" }
}

fn with_options(storage: &Storage) -> String {
    let options = options(storage);
    if options.is_empty() { String::new() } else { format!(" WITH ({})", options.join(", ")) }
}

fn options(s: &Storage) -> Vec<String> {
    let mut out = vec![];
    for (on, option) in [
        (s.pad_index, "PAD_INDEX = ON"),
        (s.ignore_dup_key, "IGNORE_DUP_KEY = ON"),
        (s.no_recompute, "STATISTICS_NORECOMPUTE = ON"),
    ] {
        if on {
            out.push(option.to_owned());
        }
    }
    if s.fill_factor != 0 {
        out.push(format!("FILLFACTOR = {}", s.fill_factor));
    }
    for (on, option) in [
        (s.deny_row_locks, "ALLOW_ROW_LOCKS = OFF"),
        (s.deny_page_locks, "ALLOW_PAGE_LOCKS = OFF"),
        (s.sequential_key, "OPTIMIZE_FOR_SEQUENTIAL_KEY = ON"),
    ] {
        if on {
            out.push(option.to_owned());
        }
    }
    if let Some(compression) = &s.compression {
        out.push(format!("DATA_COMPRESSION = {compression}"));
    }
    if s.xml_compression {
        out.push("XML_COMPRESSION = ON".to_owned());
    }
    if let Some(delay) = s.compression_delay.filter(|d| *d > 0) {
        out.push(format!("COMPRESSION_DELAY = {delay}"));
    }
    out
}

impl Place {
    fn describe(&self) -> String {
        match self {
            Place::Filegroup(name) => format!("filegroup {}", ident(name)),
            Place::PartitionScheme(name) => format!("partition scheme {}", ident(name)),
        }
    }
}

fn storage_warnings(s: &Storage, index: &str, table: &str, warnings: &mut Vec<String>) {
    let of = if index.is_empty() { String::new() } else { format!(" for index {}", ident(index)) };
    if let Some(place) = &s.place {
        warnings.push(format!("{}{of} on {table}", place.describe()));
    }
    for (on, option) in [
        (s.unscripted.mixed_compression, "data compression that differs by partition"),
        (s.unscripted.incremental, "STATISTICS_INCREMENTAL"),
        (s.unscripted.suppress_dup_key_messages, "SUPPRESS_DUP_KEY_MESSAGES"),
    ] {
        if on {
            warnings.push(format!("{option}{of} on {table}"));
        }
    }
}

fn key(k: &Key, table: &str, warnings: &mut Vec<String>) -> String {
    storage_warnings(&k.storage, &k.name, table, warnings);
    format!(
        "CONSTRAINT {} {} {} ({}){}",
        ident(&k.name),
        if k.primary { "PRIMARY KEY" } else { "UNIQUE" },
        clustering(k.clustered),
        sorted(&k.columns),
        with_options(&k.storage)
    )
}

fn replication(state: &State) -> &'static str {
    if state.not_for_replication { "NOT FOR REPLICATION " } else { "" }
}

fn foreign_key(f: &ForeignKey) -> String {
    let mut out = format!(
        "CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})",
        ident(&f.name),
        names(&f.columns),
        qualified(&f.ref_schema, &f.ref_table),
        names(&f.ref_columns)
    );
    for (event, action) in [("DELETE", &f.on_delete), ("UPDATE", &f.on_update)] {
        if action != "NO_ACTION" {
            out.push_str(&format!(" ON {event} {}", action.replace('_', " ")));
        }
    }
    if f.state.not_for_replication {
        out.push_str(" NOT FOR REPLICATION");
    }
    out
}

/// A constraint created inside `CREATE TABLE` is enabled and trusted. NOT FOR REPLICATION already makes it untrusted.
fn constraint_state(table: &str, constraint: &str, state: &State) -> Option<String> {
    let name = ident(constraint);
    if state.disabled {
        Some(format!("ALTER TABLE {table} NOCHECK CONSTRAINT {name};"))
    } else if state.untrusted && !state.not_for_replication {
        Some(format!(
            "ALTER TABLE {table} NOCHECK CONSTRAINT {name};\nALTER TABLE {table} WITH NOCHECK CHECK CONSTRAINT {name};"
        ))
    } else {
        None
    }
}

fn index_text(i: &Index, table: &str, warnings: &mut Vec<String>) -> Option<String> {
    let name = ident(&i.name);
    if i.unreadable_filter {
        warnings.push(format!("filtered index {name} on {table}, whose filter this login cannot read"));
        return None;
    }
    let mut out = match i.kind {
        1 | 2 => format!(
            "CREATE {}{} INDEX {name} ON {table} ({})",
            if i.unique { "UNIQUE " } else { "" },
            clustering(i.kind == 1),
            sorted(&i.keys)
        ),
        5 => format!("CREATE CLUSTERED COLUMNSTORE INDEX {name} ON {table}"),
        6 => format!("CREATE NONCLUSTERED COLUMNSTORE INDEX {name} ON {table} ({})", names(&i.include)),
        kind => {
            let what = match kind {
                3 => "XML index".to_owned(),
                4 => "spatial index".to_owned(),
                7 => "hash index".to_owned(),
                _ => format!("index of type {kind}"),
            };
            warnings.push(format!("{what} {name} on {table}"));
            return None;
        }
    };
    if i.kind <= 2 && !i.include.is_empty() {
        out.push_str(&format!(" INCLUDE ({})", names(&i.include)));
    }
    if !i.order.is_empty() {
        out.push_str(&format!(" ORDER ({})", names(&i.order)));
    }
    if let Some(filter) = &i.filter {
        out.push_str(&format!(" WHERE {filter}"));
    }
    let storage = match i.kind {
        // A columnstore index reports row and page locks as off, though neither option applies to it.
        5 | 6 => Storage { deny_row_locks: false, deny_page_locks: false, ..i.storage.clone() },
        _ => i.storage.clone(),
    };
    out.push_str(&with_options(&storage));
    storage_warnings(&i.storage, &i.name, table, warnings);
    let set = if i.filter.is_some() || i.on_view || i.computed { INDEX_OPTIONS } else { "" };
    Some(format!("{set}{out};\nGO\n"))
}

fn statistics_text(s: &Statistics, table: &str, warnings: &mut Vec<String>) -> Option<String> {
    let name = ident(&s.name);
    if s.unreadable_filter {
        warnings.push(format!("filtered statistics {name} on {table}, whose filter this login cannot read"));
        return None;
    }
    for (on, option) in [(s.incremental, "INCREMENTAL"), (s.persisted_sample, "PERSIST_SAMPLE_PERCENT")] {
        if on {
            warnings.push(format!("{option} for statistics {name} on {table}"));
        }
    }
    let filter = s.filter.as_ref().map_or(String::new(), |f| format!(" WHERE {f}"));
    let options: Vec<&str> = [(s.no_recompute, "NORECOMPUTE"), (s.auto_drop, "AUTO_DROP = ON")]
        .into_iter()
        .filter_map(|(on, option)| on.then_some(option))
        .collect();
    let with = if options.is_empty() { String::new() } else { format!(" WITH {}", options.join(", ")) };
    Some(format!("CREATE STATISTICS {name} ON {table} ({}){filter}{with};\n", names(&s.columns)))
}

/// `OBJECT_DEFINITION` keeps the name a module was created with, so a module renamed by
/// `sp_rename` or moved by `ALTER SCHEMA ... TRANSFER` would replay under its old name. A
/// one-part name would replay in the default schema of whoever runs the script.
fn module_text(m: &Module, warnings: &mut Vec<String>) -> String {
    let name = qualified(&m.schema, &m.name);
    let definition = m.definition.trim();
    let stale = |parts: &[String], schema: &str, object: &str| match parts {
        [_] => true,
        [s, n] => s != schema || n != object,
        _ => false,
    };
    let mut edits = vec![];
    match module_name(definition) {
        None => warnings.push(format!("current name in the CREATE header on {name}")),
        Some(header) => {
            if stale(&header.parts, &m.schema, &m.name) {
                edits.push((header.span, name.clone()));
            }
            if let (Some((on, span)), Some((schema, table))) = (header.on, &m.parent)
                && stale(&on, schema, table)
            {
                edits.push((span, qualified(schema, table)));
            }
        }
    }
    let mut definition = definition.to_owned();
    for (span, current) in edits.into_iter().rev() {
        definition.replace_range(span, &current);
    }
    warnings.extend(m.omitted.iter().map(|o| o.warning(&name)));
    let mut out = format!("{}{definition}\nGO\n", set_options(m.ansi_nulls, m.quoted_identifier));
    if !m.order.is_empty() {
        let lines: String = m
            .order
            .iter()
            .map(|(when, event)| {
                format!(
                    "EXEC sys.sp_settriggerorder @triggername = {}, @order = N'{when}', @stmttype = N'{event}';\n",
                    quote_literal(&name)
                )
            })
            .collect();
        out.push_str(&format!("{lines}GO\n"));
    }
    if let Some(table) = &m.disabled_on {
        out.push_str(&format!("DISABLE TRIGGER {name} ON {table};\nGO\n"));
    }
    out
}

impl Property {
    /// The index, trigger, column, constraint, or parameter the property is on, if any.
    fn part(&self) -> Option<(&str, &str)> {
        self.levels.get(2).map(|(kind, name)| (kind.as_str(), name.as_str()))
    }
}

fn properties(props: &[Property], warnings: &mut Vec<String>) -> Option<String> {
    let lines: Vec<String> = props
        .iter()
        .filter_map(|p| {
            let value = match (&p.value, p.base_type.as_deref()) {
                (None, _) => "NULL".to_owned(),
                (Some(v), Some("nvarchar")) => quote_literal(v),
                (Some(v), Some("varchar")) => format!("'{}'", v.replace('\'', "''")),
                (Some(_), base_type) => {
                    let object = p.levels.iter().map(|(_, n)| ident(n)).collect::<Vec<_>>().join(".");
                    warnings.push(format!(
                        "extended property {} of type {} on {object}",
                        ident(&p.name),
                        base_type.unwrap_or("unknown")
                    ));
                    return None;
                }
            };
            let levels: String = p
                .levels
                .iter()
                .enumerate()
                .map(|(i, (kind, name))| {
                    format!(", @level{i}type = N'{kind}', @level{i}name = {}", quote_literal(name))
                })
                .collect();
            Some(format!(
                "EXEC sys.sp_addextendedproperty @name = {}, @value = {value}{levels};\n",
                quote_literal(&p.name)
            ))
        })
        .collect();
    (!lines.is_empty()).then(|| format!("{}GO\n", lines.concat()))
}

fn set_options(ansi_nulls: bool, quoted_identifier: bool) -> String {
    let on = |b: bool| if b { "ON" } else { "OFF" };
    format!("SET ANSI_NULLS {}\nGO\nSET QUOTED_IDENTIFIER {}\nGO\n", on(ansi_nulls), on(quoted_identifier))
}

/// `sys.sequences.cache_size` is null when the sequence uses the server's default cache, so that case omits `CACHE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SequenceCache {
    Off,
    Default,
    Size(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequenceScript {
    pub schema: String,
    pub name: String,
    pub type_name: String,
    pub start: String,
    pub increment: String,
    pub min: String,
    pub max: String,
    pub cache: SequenceCache,
    pub cycle: bool,
    pub privileges: Vec<Privilege>,
    pub omitted: Vec<Omitted>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableTypeColumn {
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    pub identity: bool,
    pub computed: bool,
    pub defaulted: bool,
}

fn warn_object(name: &str, list: &[Privilege], omitted: &[Omitted]) -> Vec<String> {
    let mut warnings = Vec::new();
    warnings.extend(privileges(name, list));
    warnings.extend(omitted.iter().map(|item| item.warning(name)));
    warnings
}

pub fn sequence_script(s: &SequenceScript) -> Ddl {
    let name = qualified(&s.schema, &s.name);
    let cache = match &s.cache {
        SequenceCache::Off => " NO CACHE".to_owned(),
        SequenceCache::Default => String::new(),
        SequenceCache::Size(size) => format!(" CACHE {size}"),
    };
    let cycle = if s.cycle { "CYCLE" } else { "NO CYCLE" };
    let text = format!(
        "CREATE SEQUENCE {name} AS {} START WITH {} INCREMENT BY {} MINVALUE {} MAXVALUE {}{cache} {cycle};\n",
        s.type_name, s.start, s.increment, s.min, s.max
    );
    Ddl { text, warnings: warn_object(&name, &s.privileges, &s.omitted) }
}

pub fn alias_type(
    schema: &str,
    name: &str,
    base: &str,
    nullable: bool,
    privileges: &[Privilege],
    omitted: &[Omitted],
) -> Ddl {
    let name = qualified(schema, name);
    let null = if nullable { "NULL" } else { "NOT NULL" };
    Ddl { text: format!("CREATE TYPE {name} FROM {base} {null};\n"), warnings: warn_object(&name, privileges, omitted) }
}

pub fn table_type(
    schema: &str,
    name: &str,
    columns: &[TableTypeColumn],
    extra: &[String],
    privileges: &[Privilege],
    omitted: &[Omitted],
) -> Ddl {
    let name = qualified(schema, name);
    let mut warnings = Vec::new();
    let body = columns
        .iter()
        .map(|column| {
            let quoted = ident(&column.name);
            if column.identity {
                warnings.push(format!("column identity on {name}.{quoted}"));
            }
            if column.computed {
                warnings.push(format!("computed column on {name}.{quoted}"));
            }
            if column.defaulted {
                warnings.push(format!("column default on {name}.{quoted}"));
            }
            let null = if column.nullable { "NULL" } else { "NOT NULL" };
            format!("    {quoted} {} {null}", column.type_name)
        })
        .collect::<Vec<_>>()
        .join(",\n");
    warnings.extend(extra.iter().cloned());
    warnings.extend(warn_object(&name, privileges, omitted));
    Ddl { text: format!("CREATE TYPE {name} AS TABLE (\n{body}\n);\n"), warnings }
}

pub fn synonym_script(schema: &str, name: &str, target: &str, privileges: &[Privilege], omitted: &[Omitted]) -> Ddl {
    let name = qualified(schema, name);
    Ddl { text: format!("CREATE SYNONYM {name} FOR {target};\n"), warnings: warn_object(&name, privileges, omitted) }
}

#[cfg(test)]
mod tests;
