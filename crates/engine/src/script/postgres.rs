use super::{Ddl, Privilege, privileges};
use crate::text::{quote_ident_if_needed as ident, quote_literal};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    pub schema: String,
    pub name: String,
    pub unlogged: bool,
    pub foreign: Option<Foreign>,
    pub of_type: Option<String>,
    pub access_method: Option<String>,
    pub options: Vec<String>,
    pub tablespace: Option<String>,
    pub comment: Option<String>,
    pub columns: Vec<Column>,
    pub owned_sequences: Vec<Sequence>,
    pub sequence_states: Vec<SequenceState>,
    pub constraints: Vec<Constraint>,
    pub parent: Parent,
    pub partition_key: Option<String>,
    pub partitions: Vec<Table>,
    pub indexes: Vec<Index>,
    pub attached_indexes: Vec<AttachedIndex>,
    pub replica_identity: ReplicaIdentity,
    pub triggers: Vec<Trigger>,
    pub rules: Vec<Rule>,
    pub row_security: bool,
    pub force_row_security: bool,
    pub policies: Vec<Policy>,
    pub statistics: Vec<Statistics>,
    pub unscripted: Unscripted,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unscripted {
    pub privileges: Vec<Privilege>,
    pub sequence_privileges: Vec<SequencePrivileges>,
    /// The relation, its columns, and its sequences that carry a security label, by name.
    pub security_labels: Vec<String>,
    pub publications: Vec<String>,
    /// Publications of every table in the relation's schema.
    pub schema_publications: Vec<String>,
    pub owner: Owner,
    /// Inherited not-null constraints whose name or `NOT VALID` state a replay cannot give them.
    pub inherited_not_nulls: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub name: String,
    pub connecting_role: bool,
}

impl Default for Owner {
    fn default() -> Owner {
        Owner { name: String::new(), connecting_role: true }
    }
}

/// What a sequence the table owns carries that creating it does not give it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SequenceState {
    pub schema: String,
    pub name: String,
    pub unlogged: Option<bool>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SequencePrivileges {
    pub schema: String,
    pub name: String,
    pub privileges: Vec<Privilege>,
}

/// An index column's statistics target, by the column's number in the index.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ColumnStatistics {
    pub column: i32,
    pub target: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Foreign {
    pub server: String,
    pub options: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Parent {
    #[default]
    None,
    Partition {
        schema: String,
        name: String,
        bound: String,
    },
    Inherits(Vec<(String, String)>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ReplicaIdentity {
    #[default]
    Default,
    Nothing,
    Full,
    Index,
}

/// A partition's copy of its parent's index, which the replay creates under a name PostgreSQL
/// chooses, so the script finds it by `parent`, the parent's index, and gives it back `name`.
/// The copy takes the parent index's storage parameters and tablespace, so `tablespace` is set
/// only when the copy's differs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttachedIndex {
    pub name: String,
    pub parent: String,
    pub clustered: bool,
    pub replica_identity: bool,
    pub comment: Option<String>,
    pub options: Vec<String>,
    pub parent_options: Vec<String>,
    pub tablespace: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub type_name: String,
    pub collation: Option<(String, String)>,
    pub not_null: bool,
    pub default: Option<String>,
    pub generated: Option<Generated>,
    pub identity: Option<Identity>,
    pub comment: Option<String>,
    pub declared: bool,
    pub inherited: Option<Inherited>,
    pub statistics: Option<i32>,
    pub storage: String,
    pub type_storage: String,
    pub compression: String,
    pub options: Vec<String>,
    pub fdw_options: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inherited {
    pub replay_order: i64,
    pub default: Option<String>,
    /// A parent passes its `NOT NULL` on, which a `NO INHERIT` one does not.
    pub not_null: bool,
    pub storage: String,
    pub compression: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Generated {
    Stored,
    Virtual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub always: bool,
    pub sequence: Sequence,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sequence {
    pub schema: String,
    pub name: String,
    pub column: String,
    pub type_name: String,
    pub start: i64,
    pub increment: i64,
    pub min: i64,
    pub max: i64,
    pub cache: i64,
    pub cycle: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Constraint {
    pub name: String,
    pub definition: String,
    pub comment: Option<String>,
    pub after_indexes: bool,
    /// The storage parameters and tablespace of the constraint's index, which `pg_get_constraintdef` leaves out.
    pub index_options: Vec<String>,
    pub index_tablespace: Option<String>,
    /// Inherited or cloned from a parent, so the replay creates it and the script keeps only its comment.
    pub inherited: bool,
    /// A foreign key to another table of the same partition tree, which may not exist yet where the
    /// constraint's own table is created.
    pub after_tree: bool,
    /// The column of a `NOT NULL` constraint, which takes the place of the column's own `NOT NULL`.
    pub not_null_column: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Index {
    pub name: String,
    pub definition: Option<String>,
    pub comment: Option<String>,
    pub clustered: bool,
    pub replica_identity: bool,
    pub tablespace: Option<String>,
    pub statistics: Vec<ColumnStatistics>,
    pub invalid: bool,
    pub partitioned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trigger {
    pub name: String,
    pub definition: String,
    pub enabled: char,
    pub comment: Option<String>,
    pub cloned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rule {
    pub name: String,
    pub definition: String,
    pub enabled: char,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Policy {
    pub name: String,
    pub permissive: bool,
    pub command: char,
    pub roles: Vec<String>,
    pub using: Option<String>,
    pub check: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Statistics {
    pub schema: String,
    pub name: String,
    pub definition: String,
    pub target: Option<i32>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub schema: String,
    pub name: String,
    pub materialized: bool,
    pub populated: bool,
    pub access_method: Option<String>,
    pub options: Vec<String>,
    pub tablespace: Option<String>,
    /// `pg_get_viewdef`, which ends in `;`.
    pub query: String,
    pub comment: Option<String>,
    pub columns: Vec<Column>,
    pub indexes: Vec<Index>,
    pub triggers: Vec<Trigger>,
    pub rules: Vec<Rule>,
    pub unscripted: Unscripted,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Routine {
    pub definition: String,
    pub procedure: bool,
    pub signature: String,
    pub comment: Option<String>,
    pub privileges: Vec<Privilege>,
    pub owner: Owner,
    pub security_definer: bool,
    pub extensions: Vec<String>,
    pub security_labels: bool,
}

pub fn qualified(schema: &str, name: &str) -> String {
    format!("{}.{}", ident(schema), ident(name))
}

pub fn table(t: &Table) -> Ddl {
    let mut statements = vec![];
    let mut warnings = vec![];
    table_statements(t, &mut statements, &mut warnings);
    tree_foreign_keys(t, &mut statements);
    Ddl { text: script(statements), warnings }
}

fn tree_foreign_keys(t: &Table, out: &mut Vec<String>) {
    let name = qualified(&t.schema, &t.name);
    for k in t.constraints.iter().filter(|k| k.after_tree && !k.inherited) {
        out.push(format!("ALTER TABLE {name} ADD CONSTRAINT {} {}", ident(&k.name), constraint_definition(k)));
        out.extend(comment(&format!("CONSTRAINT {} ON {name}", ident(&k.name)), &k.comment));
    }
    for p in &t.partitions {
        tree_foreign_keys(p, out);
    }
}

fn makes_index(k: &Constraint) -> bool {
    ["PRIMARY KEY", "UNIQUE", "EXCLUDE"].iter().any(|kind| k.definition.starts_with(kind))
}

/// A partition's constraint that backs an index is added after the partition's attached indexes
/// have their names back, because `CREATE TABLE ... PARTITION OF` creates the copies of the
/// parent's indexes first, and one of them may take the constraint's name.
fn table_statements(t: &Table, out: &mut Vec<String>, warnings: &mut Vec<String>) {
    let name = qualified(&t.schema, &t.name);
    let keyword = if t.foreign.is_some() { "FOREIGN TABLE" } else { "TABLE" };
    let partition = matches!(t.parent, Parent::Partition { .. });
    let (late, early): (Vec<_>, Vec<_>) =
        t.constraints.iter().filter(|k| !k.inherited && !k.after_tree).partition(|k| k.after_indexes);
    let (deferred, inline): (Vec<_>, Vec<_>) =
        early.into_iter().partition(|k| k.definition.ends_with(" NOT VALID") || partition && makes_index(k));
    let constraints = inline.iter().map(|k| format!("CONSTRAINT {} {}", ident(&k.name), constraint_definition(k)));
    out.extend(t.owned_sequences.iter().map(create_sequence));

    let mut head = format!("CREATE {}{keyword} {name}", if t.unlogged { "UNLOGGED " } else { "" });
    match (&t.parent, &t.of_type) {
        (Parent::Partition { schema, name: parent, bound }, _) => {
            head.push_str(&format!(" PARTITION OF {}", qualified(schema, parent)));
            let overrides = t
                .columns
                .iter()
                .filter_map(|c| generation_override(c).map(|g| format!("{} WITH OPTIONS{g}", ident(&c.name))));
            let body: Vec<_> = overrides.chain(constraints).collect();
            if !body.is_empty() {
                head.push_str(&format!(" (\n    {}\n)", body.join(",\n    ")));
            }
            head.push_str(&format!("\n    {bound}"));
        }
        (Parent::None, Some(of_type)) => {
            head.push_str(&format!(" OF {of_type}"));
            let options = t.columns.iter().map(|c| (c, column_options(c, t))).filter(|(_, o)| !o.is_empty());
            let body: Vec<_> =
                options.map(|(c, o)| format!("{} WITH OPTIONS{o}", ident(&c.name))).chain(constraints).collect();
            if !body.is_empty() {
                head.push_str(&format!(" (\n    {}\n)", body.join(",\n    ")));
            }
        }
        (parent, _) => {
            let columns = t.columns.iter().filter(|c| c.declared).map(|c| {
                let options = match &c.inherited {
                    Some(_) => c
                        .identity
                        .as_ref()
                        .filter(|_| !identity_waits(t, c))
                        .map(|i| format!(" {}", identity_clause(i, &t.schema, &t.name)))
                        .or_else(|| generation_override(c))
                        .or_else(|| merged_default(c))
                        .unwrap_or_default(),
                    None => column_options(c, t),
                };
                format!("{}{options}", column_head(c))
            });
            let body: Vec<_> = columns.chain(constraints).collect();
            head.push_str(&format!(" (\n    {}\n)", body.join(",\n    ")));
            if let Parent::Inherits(parents) = parent {
                head.push_str(&format!(
                    " INHERITS ({})",
                    parents.iter().map(|(s, n)| qualified(s, n)).collect::<Vec<_>>().join(", ")
                ));
            }
        }
    }
    if let Some(key) = &t.partition_key {
        head.push_str(&format!(" PARTITION BY {key}"));
    }
    if let Some(method) = &t.access_method {
        head.push_str(&format!(" USING {}", ident(method)));
    }
    if let Some(foreign) = &t.foreign {
        head.push_str(&format!(" SERVER {}{}", ident(&foreign.server), fdw_options("", &foreign.options)));
    }
    if !t.options.is_empty() {
        head.push_str(&format!(" WITH ({})", t.options.join(", ")));
    }
    if let Some(space) = &t.tablespace {
        head.push_str(&format!(" TABLESPACE {}", ident(space)));
    }
    out.push(head);
    out.extend(restore_attached_names(t));
    for c in t.columns.iter().filter(|c| identity_waits(t, c)) {
        out.extend(c.identity.as_ref().map(|i| {
            format!("ALTER TABLE {name} ALTER COLUMN {} ADD {}", ident(&c.name), identity_clause(i, &t.schema, &t.name))
        }));
    }

    out.extend(
        t.owned_sequences
            .iter()
            .map(|s| format!("ALTER SEQUENCE {} OWNED BY {name}.{}", qualified(&s.schema, &s.name), ident(&s.column))),
    );
    out.extend(t.sequence_states.iter().filter_map(|s| {
        s.unlogged.map(|unlogged| {
            format!(
                "ALTER SEQUENCE {} SET {}",
                qualified(&s.schema, &s.name),
                if unlogged { "UNLOGGED" } else { "LOGGED" }
            )
        })
    }));
    let add =
        |k: &&Constraint| format!("ALTER TABLE {name} ADD CONSTRAINT {} {}", ident(&k.name), constraint_definition(k));
    out.extend(deferred.iter().map(add));
    for c in &t.columns {
        out.extend(column_changes(
            c,
            keyword,
            &name,
            !partition && c.declared && c.inherited.is_none(),
            !partition && merged_default(c).is_some(),
            not_null_constraint(t, c).is_some(),
        ));
    }
    indexes(&t.indexes, keyword, &t.schema, &name, out, warnings);
    out.extend(late.iter().map(add));
    match &t.replica_identity {
        _ if t.foreign.is_some() => {}
        ReplicaIdentity::Nothing => out.push(format!("ALTER TABLE {name} REPLICA IDENTITY NOTHING")),
        ReplicaIdentity::Full => out.push(format!("ALTER TABLE {name} REPLICA IDENTITY FULL")),
        ReplicaIdentity::Default | ReplicaIdentity::Index => {}
    }
    for tr in &t.triggers {
        out.extend(trigger(tr, keyword, &name));
    }
    for r in &t.rules {
        out.extend(rule(r, keyword, &name));
    }
    if t.row_security {
        out.push(format!("ALTER TABLE {name} ENABLE ROW LEVEL SECURITY"));
    }
    if t.force_row_security {
        out.push(format!("ALTER TABLE {name} FORCE ROW LEVEL SECURITY"));
    }
    for p in &t.policies {
        out.push(policy(p, &name));
        out.extend(comment(&format!("POLICY {} ON {name}", ident(&p.name)), &p.comment));
    }
    for s in &t.statistics {
        let stat = qualified(&s.schema, &s.name);
        out.push(s.definition.clone());
        if let Some(target) = s.target {
            out.push(format!("ALTER STATISTICS {stat} SET STATISTICS {target}"));
        }
        out.extend(comment(&format!("STATISTICS {stat}"), &s.comment));
    }
    out.extend(comment(&format!("{keyword} {name}"), &t.comment));
    for k in t.constraints.iter().filter(|k| backing_index(t, k).is_none() && (!k.after_tree || k.inherited)) {
        out.extend(comment(&format!("CONSTRAINT {} ON {name}", ident(&k.name)), &k.comment));
    }
    for c in &t.columns {
        out.extend(comment(&format!("COLUMN {name}.{}", ident(&c.name)), &c.comment));
    }
    for s in &t.sequence_states {
        out.extend(comment(&format!("SEQUENCE {}", qualified(&s.schema, &s.name)), &s.comment));
    }
    warnings.extend(unscripted(&t.unscripted, &t.schema, &name, None));
    for c in t.columns.iter().filter(|c| !partition && !c.declared && generation_override(c).is_some()) {
        warnings.push(format!(
            "the generation expression of {name}.{}, which a replay takes from its parent",
            ident(&c.name)
        ));
    }
    if !in_replay_order(&t.columns) {
        warnings.push(format!("the column order of {name}, because a replay puts inherited columns first"));
    }
    for p in &t.partitions {
        table_statements(p, out, warnings);
    }
}

fn in_replay_order(columns: &[Column]) -> bool {
    let positions: Vec<i64> =
        columns.iter().map(|c| c.inherited.as_ref().map_or(i64::MAX, |p| p.replay_order)).collect();
    positions.windows(2).all(|w| w[0] <= w[1])
}

/// `decides` says why the owner matters even when it is the connecting role.
fn unscripted(u: &Unscripted, schema: &str, name: &str, decides: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = owner(&u.owner, name, decides).into_iter().collect();
    out.extend(privileges(name, &u.privileges));
    out.extend(u.sequence_privileges.iter().filter_map(|s| privileges(&qualified(&s.schema, &s.name), &s.privileges)));
    out.extend(u.security_labels.iter().map(|labeled| format!("security labels on {labeled}")));
    let membership = |publications: &[String], through: &str| {
        let list: Vec<String> = publications.iter().map(|p| ident(p)).collect();
        (!list.is_empty()).then(|| {
            format!(
                "membership of {name} in {} {}{through}",
                if list.len() == 1 { "publication" } else { "publications" },
                list.join(", ")
            )
        })
    };
    out.extend(membership(&u.publications, ""));
    out.extend(membership(&u.schema_publications, &format!(" through schema {}", ident(schema))));
    if !u.inherited_not_nulls.is_empty() {
        let list: Vec<String> = u.inherited_not_nulls.iter().map(|n| ident(n)).collect();
        let noun = if list.len() == 1 { "not-null constraint" } else { "not-null constraints" };
        out.push(format!(
            "{noun} {} of {name}, which a replay takes from its parent, with the parent's name and validated",
            list.join(", ")
        ));
    }
    out
}

fn owner(o: &Owner, object: &str, decides: Option<&str>) -> Option<String> {
    match decides {
        Some(why) => Some(format!("owner {} of {object}, {why}", ident(&o.name))),
        None => (!o.connecting_role).then(|| format!("owner {} of {object}", ident(&o.name))),
    }
}

/// The index parameters go before an exclusion constraint's `WHERE` and before `DEFERRABLE`.
fn constraint_definition(k: &Constraint) -> String {
    let mut parameters = String::new();
    if !k.index_options.is_empty() {
        parameters.push_str(&format!(" WITH ({})", k.index_options.join(", ")));
    }
    if let Some(space) = &k.index_tablespace {
        parameters.push_str(&format!(" USING INDEX TABLESPACE {}", ident(space)));
    }
    let at = [" WHERE ", " DEFERRABLE"]
        .iter()
        .filter_map(|needle| top_level(&k.definition, needle))
        .min()
        .unwrap_or(k.definition.len());
    format!("{}{parameters}{}", &k.definition[..at], &k.definition[at..])
}

fn not_null_constraint<'a>(t: &'a Table, c: &Column) -> Option<&'a Constraint> {
    t.constraints.iter().find(|k| !k.inherited && k.not_null_column.as_deref() == Some(c.name.as_str()))
}

/// In one `CREATE TABLE` a column's identity conflicts with a `NO INHERIT` not-null constraint on it,
/// so the identity is added once the constraint exists.
fn identity_waits(t: &Table, c: &Column) -> bool {
    not_null_constraint(t, c).is_some_and(|k| k.definition.ends_with(" NO INHERIT"))
}

fn column_options(c: &Column, t: &Table) -> String {
    let mut out = String::new();
    if let Some(identity) = c.identity.as_ref().filter(|_| !identity_waits(t, c)) {
        out.push_str(&format!(" {}", identity_clause(identity, &t.schema, &t.name)));
    }
    match (c.generated, &c.default) {
        (Some(kind), Some(expr)) => out.push_str(&generation(kind, expr)),
        (None, Some(expr)) => out.push_str(&format!(" DEFAULT {expr}")),
        _ => {}
    }
    if c.not_null && not_null_constraint(t, c).is_none() {
        out.push_str(" NOT NULL");
    }
    out
}

/// The inherited constraint that an attached index of `t` backs, which has the index's name.
fn backing_index<'a>(t: &'a Table, k: &Constraint) -> Option<&'a AttachedIndex> {
    t.attached_indexes.iter().find(|a| k.inherited && makes_index(k) && a.name == k.name)
}

/// Runs right after the partition is created. Every index of the tree that exists then holds its
/// source name, which no other index wants, or is one of this partition's new copies. So a copy
/// that holds a wanted name moves aside under a name made from its OID until its own entry. When
/// something the script did not create holds a wanted name, it keeps it, and the copy takes the
/// OID name with a warning, because the name PostgreSQL chose may be one the script creates next.
/// The statements that name a copy run on the copy the block found, so they never reach the other.
fn restore_attached_names(t: &Table) -> Option<String> {
    if t.attached_indexes.is_empty() {
        return None;
    }
    let relation = qualified(&t.schema, &t.name);
    let row = |a: &AttachedIndex, last: &str| {
        format!("        [{}, {}, {}]", quote_literal(&relation), quote_literal(&a.parent), quote_literal(last))
    };
    let names: Vec<String> = t.attached_indexes.iter().map(|a| row(a, &a.name)).collect();
    let then: Vec<String> = t
        .attached_indexes
        .iter()
        .flat_map(|a| attached_changes(t, a, &relation).into_iter().map(move |s| (a, s)))
        .map(|(a, s)| row(a, &s))
        .collect();
    let find = "        attached := (SELECT h.inhrelid FROM pg_catalog.pg_inherits h JOIN pg_catalog.pg_index i ON i.indexrelid = h.inhrelid
                     WHERE h.inhparent = pg_catalog.to_regclass(entry[2]) AND i.indrelid = entry[1]::regclass);";
    let mut body = format!(
        "DECLARE
    entry text[];
    attached regclass;
    occupant regclass;
BEGIN
    FOREACH entry SLICE 1 IN ARRAY ARRAY[
{}
    ] LOOP
{find}
        occupant := (SELECT c.oid FROM pg_catalog.pg_class c WHERE c.relname = entry[3]
                     AND c.relnamespace = (SELECT a.relnamespace FROM pg_catalog.pg_class a WHERE a.oid = attached));
        IF attached IS NULL THEN
            RAISE WARNING 'L1 Data found no index on % attached to %, so it could not name it %', entry[1], entry[2], entry[3];
        ELSIF occupant IS NULL THEN
            EXECUTE pg_catalog.format('ALTER INDEX %s RENAME TO %I', attached, entry[3]);
        ELSIF occupant <> attached AND EXISTS (SELECT FROM pg_catalog.pg_inherits h JOIN pg_catalog.pg_index i ON i.indexrelid = h.inhrelid
                                               WHERE h.inhrelid = occupant AND i.indrelid = entry[1]::regclass) THEN
            EXECUTE pg_catalog.format('ALTER INDEX %s RENAME TO %I', occupant, 'l1_' || occupant::oid);
            EXECUTE pg_catalog.format('ALTER INDEX %s RENAME TO %I', attached, entry[3]);
        ELSIF occupant <> attached THEN
            IF (SELECT c.relname FROM pg_catalog.pg_class c WHERE c.oid = attached) <> 'l1_' || attached::oid THEN
                EXECUTE pg_catalog.format('ALTER INDEX %s RENAME TO %I', attached, 'l1_' || attached::oid);
            END IF;
            RAISE WARNING 'L1 Data named index % instead of %, because %, which this script did not create, has that name', attached, entry[3], occupant;
        END IF;
    END LOOP;
",
        names.join(",\n")
    );
    if !then.is_empty() {
        body.push_str(&format!(
            "    FOREACH entry SLICE 1 IN ARRAY ARRAY[
{}
    ] LOOP
{find}
        IF attached IS NOT NULL THEN
            EXECUTE pg_catalog.format(entry[3], (SELECT c.relname FROM pg_catalog.pg_class c WHERE c.oid = attached), attached);
        END IF;
    END LOOP;
",
            then.join(",\n")
        ));
    }
    body.push_str("END");
    let tag = std::iter::once("$l1$".to_owned())
        .chain((1..).map(|n| format!("$l1_{n}$")))
        .find(|tag| !body.contains(tag.as_str()))
        .unwrap_or_default();
    Some(format!("DO {tag}\n{body}\n{tag}"))
}

/// `format` templates the restore block runs on a copy, with `%1$I` its name and `%2$s` the copy.
fn attached_changes(t: &Table, a: &AttachedIndex, relation: &str) -> Vec<String> {
    let escape = |s: &str| s.replace('%', "%%");
    let key = |o: &str| o.split_once('=').map_or(o, |(k, _)| k).to_owned();
    let mut out = vec![];
    let reset: Vec<String> =
        a.parent_options.iter().map(|o| key(o)).filter(|k| !a.options.iter().any(|o| key(o) == *k)).collect();
    if !reset.is_empty() {
        out.push(format!("ALTER INDEX %2$s RESET ({})", escape(&reset.join(", "))));
    }
    let set: Vec<&str> = a.options.iter().filter(|o| !a.parent_options.contains(o)).map(String::as_str).collect();
    if !set.is_empty() {
        out.push(format!("ALTER INDEX %2$s SET ({})", escape(&set.join(", "))));
    }
    if let Some(space) = &a.tablespace {
        out.push(format!("ALTER INDEX %2$s SET TABLESPACE {}", escape(&ident(space))));
    }
    let relation = escape(relation);
    if a.clustered {
        out.push(format!("ALTER TABLE {relation} CLUSTER ON %1$I"));
    }
    if a.replica_identity {
        out.push(format!("ALTER TABLE {relation} REPLICA IDENTITY USING INDEX %1$I"));
    }
    out.extend(a.comment.as_ref().map(|c| format!("COMMENT ON INDEX %2$s IS {}", escape(&quote_literal(c)))));
    for k in t.constraints.iter().filter(|k| backing_index(t, k) == Some(a)) {
        out.extend(
            k.comment
                .as_ref()
                .map(|c| format!("COMMENT ON CONSTRAINT %1$I ON {relation} IS {}", escape(&quote_literal(c)))),
        );
    }
    out
}

fn generation(kind: Generated, expr: &str) -> String {
    format!(" GENERATED ALWAYS AS ({expr}) {}", if kind == Generated::Stored { "STORED" } else { "VIRTUAL" })
}

/// `PARTITION OF` and `INHERITS` copy the parent's generation expression, which a child may override.
fn generation_override(c: &Column) -> Option<String> {
    let (kind, expr, parent) = (c.generated?, c.default.as_ref()?, c.inherited.as_ref()?);
    (parent.default.as_ref() != Some(expr)).then(|| generation(kind, expr))
}

/// A column the child declares and also inherits keeps its own default in `CREATE TABLE`,
/// because parents whose defaults conflict make the child's declaration fail without it.
fn merged_default(c: &Column) -> Option<String> {
    if !c.declared || c.inherited.is_none() || c.generated.is_some() || c.identity.is_some() {
        return None;
    }
    c.default.as_ref().map(|d| format!(" DEFAULT {d}"))
}

fn column_head(c: &Column) -> String {
    let mut out = format!("{} {}", ident(&c.name), c.type_name);
    if let Some((schema, name)) = &c.collation {
        out.push_str(&format!(
            " COLLATE {}",
            if schema == "pg_catalog" { ident(name) } else { qualified(schema, name) }
        ));
    }
    out
}

fn column_changes(
    c: &Column,
    keyword: &str,
    relation: &str,
    declared: bool,
    declared_default: bool,
    has_not_null_constraint: bool,
) -> Vec<String> {
    let (default, not_null, storage, compression) = match &c.inherited {
        _ if declared => (c.default.as_ref(), c.not_null, &c.type_storage, ""),
        Some(p) => (
            if declared_default { c.default.as_ref() } else { p.default.as_ref() },
            p.not_null,
            &p.storage,
            p.compression.as_str(),
        ),
        None => (None, false, &c.type_storage, ""),
    };
    let mut changes = vec![];
    if c.generated.is_none() && c.identity.is_none() && c.default.as_ref() != default {
        changes.push(c.default.as_ref().map_or("DROP DEFAULT".into(), |d| format!("SET DEFAULT {d}")));
    }
    if c.not_null != not_null && !has_not_null_constraint {
        changes.push(if c.not_null { "SET NOT NULL" } else { "DROP NOT NULL" }.into());
    }
    if let Some(target) = c.statistics {
        changes.push(format!("SET STATISTICS {target}"));
    }
    if &c.storage != storage {
        let kind = match c.storage.as_str() {
            "p" => "PLAIN",
            "e" => "EXTERNAL",
            "m" => "MAIN",
            _ => "EXTENDED",
        };
        changes.push(format!("SET STORAGE {kind}"));
    }
    if c.compression != compression {
        changes.push(format!(
            "SET COMPRESSION {}",
            match c.compression.as_str() {
                "p" => "pglz",
                "l" => "lz4",
                _ => "default",
            }
        ));
    }
    if !c.options.is_empty() {
        changes.push(format!("SET ({})", c.options.join(", ")));
    }
    if !c.fdw_options.is_empty() {
        changes.push(fdw_options("ADD ", &c.fdw_options).trim_start().to_owned());
    }
    changes
        .into_iter()
        .map(|change| format!("ALTER {keyword} {relation} ALTER COLUMN {} {change}", ident(&c.name)))
        .collect()
}

fn fdw_options(lead: &str, options: &[String]) -> String {
    if options.is_empty() {
        return String::new();
    }
    let pairs: Vec<String> = options
        .iter()
        .map(|o| {
            let (k, v) = o.split_once('=').unwrap_or((o, ""));
            format!("{lead}{} {}", ident(k), quote_literal(v))
        })
        .collect();
    format!(" OPTIONS ({})", pairs.join(", "))
}

fn sequence_options(s: &Sequence) -> Vec<String> {
    let (type_min, type_max) = match s.type_name.as_str() {
        "smallint" => (i64::from(i16::MIN), i64::from(i16::MAX)),
        "integer" => (i64::from(i32::MIN), i64::from(i32::MAX)),
        _ => (i64::MIN, i64::MAX),
    };
    let (min, max) = if s.increment > 0 { (1, type_max) } else { (type_min, -1) };
    let start = if s.increment > 0 { s.min } else { s.max };
    let mut options = vec![];
    if s.start != start {
        options.push(format!("START WITH {}", s.start));
    }
    if s.increment != 1 {
        options.push(format!("INCREMENT BY {}", s.increment));
    }
    if s.min != min {
        options.push(format!("MINVALUE {}", s.min));
    }
    if s.max != max {
        options.push(format!("MAXVALUE {}", s.max));
    }
    if s.cache != 1 {
        options.push(format!("CACHE {}", s.cache));
    }
    if s.cycle {
        options.push("CYCLE".into());
    }
    options
}

fn create_sequence(s: &Sequence) -> String {
    let options = sequence_options(s);
    let mut out = format!("CREATE SEQUENCE {} AS {}", qualified(&s.schema, &s.name), s.type_name);
    if !options.is_empty() {
        out.push_str(&format!(" {}", options.join(" ")));
    }
    out
}

/// A sequence scripted from its own row. `owned_column` empty means the sequence has no owner.
/// `sequence.column` stays empty here. The table path fills that field for an identity clause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandaloneSequence {
    pub sequence: Sequence,
    pub unlogged: bool,
    pub owned_schema: String,
    pub owned_table: String,
    pub owned_column: String,
    pub comment: Option<String>,
    pub privileges: Vec<Privilege>,
    pub owner: Owner,
    pub security_label: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptedObject {
    pub schema: String,
    pub name: String,
    pub comment: Option<String>,
    pub privileges: Vec<Privilege>,
    pub owner: Owner,
    pub security_label: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositeField {
    pub name: String,
    pub type_name: String,
    pub collation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeScript {
    pub subtype: String,
    pub opclass: Option<String>,
    pub collation: Option<String>,
    pub canonical: Option<String>,
    pub subtype_diff: Option<String>,
}

fn object_warnings(
    schema: &str,
    name: &str,
    privileges: &[Privilege],
    owner: &Owner,
    security_label: bool,
) -> Vec<String> {
    unscripted(
        &Unscripted {
            privileges: privileges.to_vec(),
            owner: owner.clone(),
            security_labels: if security_label { vec![name.to_owned()] } else { vec![] },
            ..Default::default()
        },
        schema,
        name,
        None,
    )
}

pub fn standalone_sequence(s: &StandaloneSequence) -> Ddl {
    let name = qualified(&s.sequence.schema, &s.sequence.name);
    let mut statements = vec![create_sequence(&s.sequence)];
    if !s.owned_column.is_empty() {
        statements.push(format!(
            "ALTER SEQUENCE {name} OWNED BY {}.{}",
            qualified(&s.owned_schema, &s.owned_table),
            ident(&s.owned_column)
        ));
    }
    if s.unlogged {
        statements.push(format!("ALTER SEQUENCE {name} SET UNLOGGED"));
    }
    statements.extend(comment(&format!("SEQUENCE {name}"), &s.comment));
    Ddl {
        text: script(statements),
        warnings: object_warnings(&s.sequence.schema, &name, &s.privileges, &s.owner, s.security_label),
    }
}

fn type_ddl(o: &ScriptedObject, name: &str, kind: &str, create: String) -> Ddl {
    let mut statements = vec![create];
    statements.extend(comment(&format!("{kind} {name}"), &o.comment));
    Ddl {
        text: script(statements),
        warnings: object_warnings(&o.schema, name, &o.privileges, &o.owner, o.security_label),
    }
}

pub fn enum_type(o: &ScriptedObject, labels: &[String]) -> Ddl {
    let name = qualified(&o.schema, &o.name);
    let labels = labels.iter().map(|label| quote_literal(label)).collect::<Vec<_>>().join(", ");
    type_ddl(o, &name, "TYPE", format!("CREATE TYPE {name} AS ENUM ({labels})"))
}

pub fn domain_type(
    o: &ScriptedObject,
    base: &str,
    collation: Option<&str>,
    default: Option<&str>,
    not_null: bool,
    checks: &[(String, String)],
) -> Ddl {
    let name = qualified(&o.schema, &o.name);
    let mut lines = vec![format!("CREATE DOMAIN {name} AS {base}")];
    if let Some(collation) = collation {
        lines.push(format!("    COLLATE {}", ident(collation)));
    }
    if let Some(default) = default {
        lines.push(format!("    DEFAULT {default}"));
    }
    if not_null {
        lines.push("    NOT NULL".into());
    }
    for (check_name, definition) in checks {
        lines.push(format!("    CONSTRAINT {} {definition}", ident(check_name)));
    }
    type_ddl(o, &name, "DOMAIN", lines.join("\n"))
}

pub fn composite_type(o: &ScriptedObject, fields: &[CompositeField]) -> Ddl {
    let name = qualified(&o.schema, &o.name);
    let body = fields
        .iter()
        .map(|field| {
            let mut line = format!("    {} {}", ident(&field.name), field.type_name);
            if let Some(collation) = &field.collation {
                line.push_str(&format!(" COLLATE {}", ident(collation)));
            }
            line
        })
        .collect::<Vec<_>>()
        .join(",\n");
    type_ddl(o, &name, "TYPE", format!("CREATE TYPE {name} AS (\n{body}\n)"))
}

pub fn range_type(o: &ScriptedObject, range: &RangeScript) -> Ddl {
    let name = qualified(&o.schema, &o.name);
    let mut lines = vec![format!("    SUBTYPE = {}", range.subtype)];
    if let Some(opclass) = &range.opclass {
        lines.push(format!("    SUBTYPE_OPCLASS = {opclass}"));
    }
    if let Some(collation) = &range.collation {
        lines.push(format!("    COLLATION = {}", ident(collation)));
    }
    if let Some(canonical) = &range.canonical {
        lines.push(format!("    CANONICAL = {canonical}"));
    }
    if let Some(diff) = &range.subtype_diff {
        lines.push(format!("    SUBTYPE_DIFF = {diff}"));
    }
    type_ddl(o, &name, "TYPE", format!("CREATE TYPE {name} AS RANGE (\n{}\n)", lines.join(",\n")))
}

pub fn extension_script(
    name: &str,
    schema: &str,
    version: &str,
    comment_text: Option<&str>,
    owner: &Owner,
    security_label: bool,
) -> Ddl {
    let quoted = ident(name);
    let stored = comment_text.map(str::to_owned);
    let mut statements =
        vec![format!("CREATE EXTENSION {quoted} WITH SCHEMA {} VERSION {}", ident(schema), quote_literal(version))];
    statements.extend(comment(&format!("EXTENSION {quoted}"), &stored));
    Ddl { text: script(statements), warnings: object_warnings(schema, &quoted, &[], owner, security_label) }
}

fn identity_clause(i: &Identity, schema: &str, table: &str) -> String {
    let s = &i.sequence;
    let mut options = sequence_options(s);
    if s.schema != schema || s.name != format!("{table}_{}_seq", s.column) {
        options.insert(0, format!("SEQUENCE NAME {}", qualified(&s.schema, &s.name)));
    }
    let head = format!("GENERATED {} AS IDENTITY", if i.always { "ALWAYS" } else { "BY DEFAULT" });
    if options.is_empty() { head } else { format!("{head} ({})", options.join(" ")) }
}

fn indexes(
    list: &[Index],
    keyword: &str,
    schema: &str,
    relation: &str,
    out: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    for i in list {
        let name = ident(&i.name);
        let qualified_name = qualified(schema, &i.name);
        out.extend(i.definition.as_deref().map(index));
        out.extend(
            i.statistics
                .iter()
                .map(|s| format!("ALTER INDEX {qualified_name} ALTER COLUMN {} SET STATISTICS {}", s.column, s.target)),
        );
        match (i.invalid, i.partitioned) {
            (false, _) => {}
            (true, false) => {
                warnings.push(format!("the invalid state of index {qualified_name}, which a replay builds valid"))
            }
            (true, true) => warnings.push(format!(
                "the partial attachment of index {qualified_name}, which a replay attaches to every partition"
            )),
        }
        if let (Some(space), Some(_)) = (&i.tablespace, &i.definition) {
            out.push(format!("ALTER INDEX {qualified_name} SET TABLESPACE {}", ident(space)));
        }
        if i.clustered {
            out.push(format!("ALTER {keyword} {relation} CLUSTER ON {name}"));
        }
        if i.replica_identity {
            out.push(format!("ALTER TABLE {relation} REPLICA IDENTITY USING INDEX {name}"));
        }
        out.extend(comment(&format!("INDEX {qualified_name}"), &i.comment));
    }
}

pub fn view(v: &View) -> Ddl {
    let name = qualified(&v.schema, &v.name);
    let keyword = if v.materialized { "MATERIALIZED VIEW" } else { "VIEW" };
    let check = v.options.iter().find_map(|o| o.strip_prefix("check_option=")).map(|c| c.to_uppercase());
    let options: Vec<_> = v.options.iter().filter(|o| !o.starts_with("check_option=")).cloned().collect();
    let mut head = format!("CREATE {keyword} {name}");
    if let Some(method) = &v.access_method {
        head.push_str(&format!(" USING {}", ident(method)));
    }
    if !options.is_empty() {
        head.push_str(&format!(" WITH ({})", options.join(", ")));
    }
    if let Some(space) = &v.tablespace {
        head.push_str(&format!(" TABLESPACE {}", ident(space)));
    }
    head.push_str(&format!(" AS\n{}", v.query.trim_end().trim_end_matches(';')));
    if let Some(check) = check {
        head.push_str(&format!("\n  WITH {check} CHECK OPTION"));
    }
    if v.materialized {
        head.push_str(if v.populated { "\nWITH DATA" } else { "\nWITH NO DATA" });
    }
    let mut statements = vec![head];
    for c in &v.columns {
        statements.extend(column_changes(c, keyword, &name, false, false, false));
    }
    let decides = if v.materialized {
        "whose privileges a refresh runs the query with"
    } else {
        "whose privileges the view's query is checked against"
    };
    let mut warnings = unscripted(&v.unscripted, &v.schema, &name, Some(decides));
    indexes(&v.indexes, keyword, &v.schema, &name, &mut statements, &mut warnings);
    for tr in &v.triggers {
        statements.extend(trigger(tr, keyword, &name));
    }
    for r in &v.rules {
        statements.extend(rule(r, keyword, &name));
    }
    statements.extend(comment(&format!("{keyword} {name}"), &v.comment));
    for c in &v.columns {
        statements.extend(comment(&format!("COLUMN {name}.{}", ident(&c.name)), &c.comment));
    }
    Ddl { text: script(statements), warnings }
}

pub fn routine(r: &Routine) -> Ddl {
    let target = format!("{} {}", if r.procedure { "PROCEDURE" } else { "FUNCTION" }, r.signature);
    let mut statements = vec![r.definition.trim_end().to_owned()];
    statements.extend(r.extensions.iter().map(|e| format!("ALTER {target} DEPENDS ON EXTENSION {}", ident(e))));
    statements.extend(comment(&target, &r.comment));
    let mut warnings: Vec<String> = owner(
        &r.owner,
        &r.signature,
        r.security_definer.then_some("whose privileges the SECURITY DEFINER function runs with"),
    )
    .into_iter()
    .collect();
    warnings.extend(privileges(&r.signature, &r.privileges));
    if r.security_labels {
        warnings.push(format!("security labels on {}", r.signature));
    }
    Ddl { text: script(statements), warnings }
}

/// An index attached to `attached_to`, its parent table's index, is attached again, as `pg_dump` does.
pub fn index_script(
    i: &Index,
    constraint: Option<&Constraint>,
    attached_to: Option<&str>,
    keyword: &str,
    schema: &str,
    relation: &str,
) -> Ddl {
    let mut statements: Vec<String> = constraint
        .map(|k| format!("ALTER {keyword} {relation} ADD CONSTRAINT {} {}", ident(&k.name), constraint_definition(k)))
        .into_iter()
        .collect();
    let mut warnings = vec![];
    indexes(std::slice::from_ref(i), keyword, schema, relation, &mut statements, &mut warnings);
    statements.extend(
        attached_to.map(|parent| format!("ALTER INDEX {parent} ATTACH PARTITION {}", qualified(schema, &i.name))),
    );
    if let Some(k) = constraint {
        statements.extend(comment(&format!("CONSTRAINT {} ON {relation}", ident(&k.name)), &k.comment));
    }
    Ddl { text: script(statements), warnings }
}

/// `pg_get_indexdef` prints `ON ONLY` for a partitioned table's index, which would create the
/// index without its partitions' copies.
pub fn index(definition: &str) -> String {
    match top_level(definition, " ON ONLY ") {
        Some(at) => format!("{} ON {}", &definition[..at], &definition[at + " ON ONLY ".len()..]),
        None => definition.to_owned(),
    }
}

fn enabled_state(enabled: char) -> Option<&'static str> {
    match enabled {
        'D' => Some("DISABLE"),
        'R' => Some("ENABLE REPLICA"),
        'A' => Some("ENABLE ALWAYS"),
        _ => None,
    }
}

pub fn trigger(t: &Trigger, keyword: &str, table: &str) -> Vec<String> {
    let state = enabled_state(t.enabled).or(t.cloned.then_some("ENABLE"));
    (!t.cloned)
        .then(|| t.definition.clone())
        .into_iter()
        .chain(state.map(|s| {
            format!(
                "ALTER {} {table} {s} TRIGGER {}",
                if keyword == "FOREIGN TABLE" { keyword } else { "TABLE" },
                ident(&t.name)
            )
        }))
        .chain(comment(&format!("TRIGGER {} ON {table}", ident(&t.name)), &t.comment))
        .collect()
}

fn rule(r: &Rule, keyword: &str, relation: &str) -> Vec<String> {
    let state = enabled_state(r.enabled);
    let keyword = if keyword == "VIEW" { "VIEW" } else { "TABLE" };
    std::iter::once(r.definition.trim_end().trim_end_matches(';').to_owned())
        .chain(state.map(|s| format!("ALTER {keyword} {relation} {s} RULE {}", ident(&r.name))))
        .chain(comment(&format!("RULE {} ON {relation}", ident(&r.name)), &r.comment))
        .collect()
}

fn policy(p: &Policy, table: &str) -> String {
    let mut out = format!("CREATE POLICY {} ON {table}", ident(&p.name));
    if !p.permissive {
        out.push_str(" AS RESTRICTIVE");
    }
    let command = match p.command {
        'r' => Some("SELECT"),
        'a' => Some("INSERT"),
        'w' => Some("UPDATE"),
        'd' => Some("DELETE"),
        _ => None,
    };
    if let Some(command) = command {
        out.push_str(&format!(" FOR {command}"));
    }
    if !p.roles.is_empty() {
        out.push_str(&format!(" TO {}", p.roles.iter().map(|r| ident(r)).collect::<Vec<_>>().join(", ")));
    }
    if let Some(using) = &p.using {
        out.push_str(&format!(" USING ({using})"));
    }
    if let Some(check) = &p.check {
        out.push_str(&format!(" WITH CHECK ({check})"));
    }
    out
}

fn comment(target: &str, text: &Option<String>) -> Option<String> {
    text.as_ref().map(|t| format!("COMMENT ON {target} IS {}", quote_literal(t)))
}

pub fn script(statements: Vec<String>) -> String {
    statements.iter().map(|s| format!("{s};\n")).collect::<Vec<_>>().join("\n")
}

/// Byte offset of the first `needle` outside quotes and parentheses.
pub fn top_level(s: &str, needle: &str) -> Option<usize> {
    let mut walk = Walk::default();
    s.char_indices().find_map(|(i, c)| (walk.step(c) == 0 && !walk.quoted() && s[i..].starts_with(needle)).then_some(i))
}

/// Byte offset just past the `)` that closes the `(` at `open`.
pub fn group_end(s: &str, open: usize) -> Option<usize> {
    let mut walk = Walk::default();
    for (i, c) in s[open..].char_indices() {
        let closes = c == ')' && !walk.quoted();
        if walk.step(c) == 0 && closes {
            return Some(open + i + 1);
        }
    }
    None
}

/// Parenthesis depth outside single- and double-quoted text. A doubled quote inside a quoted
/// run closes and reopens it, which leaves the state right.
#[derive(Default)]
struct Walk {
    depth: u32,
    quote: Option<char>,
}

impl Walk {
    fn quoted(&self) -> bool {
        self.quote.is_some()
    }

    fn step(&mut self, c: char) -> u32 {
        match (self.quote, c) {
            (Some(q), c) if c == q => self.quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => self.quote = Some(c),
            (None, '(') => self.depth += 1,
            (None, ')') => self.depth = self.depth.saturating_sub(1),
            _ => {}
        }
        self.depth
    }
}

#[cfg(test)]
mod tests;
