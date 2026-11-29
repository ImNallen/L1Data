use super::{
    Ddl, Owner, Privilege, Sequence, Unscripted, comment, create_sequence, ident, qualified, quote_literal, script,
    unscripted,
};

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
