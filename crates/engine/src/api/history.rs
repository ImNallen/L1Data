use crate::model::*;
use crate::{Engine, saved};

impl Engine {
    pub fn history_browse(&self, q: HistoryBrowseQuery) -> Result<HistoryBrowsePage, HistoryError> {
        self.shared.store.history_browse(&q)
    }

    pub fn history_group(&self, q: HistoryGroupQuery) -> Result<HistoryGroupPage, HistoryError> {
        self.shared.store.history_group(&q)
    }

    pub fn clear_history(&self) -> Result<(), HistoryClearError> {
        self.shared.store.clear_history().map_err(|e| HistoryClearError::Store { message: e.to_string() })
    }

    pub fn saved_query_save(
        &self,
        text: &str,
        target: RunTarget,
        database_kind: DatabaseKind,
    ) -> Result<SaveQueryReply, SavedQueryError> {
        saved::save(&self.shared, text, target, database_kind)
    }

    pub fn saved_query_update(&self, id: SavedQueryId, edit: SavedQueryEdit) -> Result<SavedQueries, SavedQueryError> {
        saved::update(&self.shared, id, edit)
    }

    pub fn saved_query_delete(&self, id: SavedQueryId) -> Result<SavedQueries, SavedQueryError> {
        saved::delete(&self.shared, id)
    }

    pub fn saved_query_used(&self, id: SavedQueryId) -> Result<SavedQueries, SavedQueryError> {
        saved::used(&self.shared, id)
    }
}
