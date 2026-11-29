use super::{Ddl, Omitted, Privilege, ident, privileges, qualified};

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
