use crate::model::*;
use crate::{Engine, params, text};

impl Engine {
    /// The statement chooser and the editor's run mark. Pure, so the sync command never needs the runtime.
    pub fn script_outline(&self, text: &str, cursor: DocOffset, database_kind: DatabaseKind) -> ScriptOutline {
        text::script_outline(text, cursor, database_kind)
    }

    /// The names a run of `text` needs values for, including the names the cells it references use. Pure, so the sync
    /// command never needs the runtime.
    pub fn script_params(
        &self,
        text: &str,
        target: RunTarget,
        database_kind: DatabaseKind,
        cells: &[CellSource],
    ) -> Result<Vec<Param>, RunError> {
        params::prepare(text.into(), target, database_kind, &params::Values::default(), cells)
            .map(params::Prepared::params)
    }

    /// The editor's reference underline and jump. Pure, so the sync command never needs the runtime.
    pub fn cell_references(&self, text: &str, database_kind: DatabaseKind) -> Vec<CellReference> {
        text::cell_references(text, database_kind)
    }

    /// The editor's completion. Pure, so the sync command never needs the runtime.
    pub fn completion_context(&self, text: &str, cursor: DocOffset, database_kind: DatabaseKind) -> CompletionContext {
        text::completion_context(text, cursor, database_kind)
    }

    /// The editor's format action. Pure, so the sync command never needs the runtime.
    pub fn editor_format(
        &self,
        text: &str,
        target: RunTarget,
        database_kind: DatabaseKind,
    ) -> Result<FormatEdit, FormatError> {
        text::format_edit(text, target, database_kind)
    }

    pub fn table_script(&self, db: DatabaseRef, schema: &str, table: &str) -> Result<TableScript, String> {
        let kind = self.shared.config(db.connection_id).ok_or("Unknown connection")?.database_kind;
        Ok(text::table_script(kind, schema, table))
    }

    pub fn table_order(
        &self,
        db: DatabaseRef,
        schema: &str,
        table: &str,
        order_by: &str,
        edit: TableOrderEdit,
    ) -> Result<TableOrderView, String> {
        let kind = self.shared.config(db.connection_id).ok_or("Unknown connection")?.database_kind;
        let catalog = match kind {
            DatabaseKind::Postgres => None,
            DatabaseKind::SqlServer => self
                .shared
                .instance(db.connection_id)
                .and_then(|instance| instance.slot(instance.canonical_database(&db.database)))
                .and_then(|slot| slot.last()),
        };
        text::table_order(kind, catalog.as_ref().and_then(|c| c.relation(schema, table)), order_by, edit)
    }
}
