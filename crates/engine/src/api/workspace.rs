use crate::model::*;
use crate::{Engine, KV_SETTINGS, KV_WORKSPACE, Shared, access};

impl Shared {
    /// A notebook's database resolves as its cells' do, so they still match.
    pub(crate) fn resolve_workspace(&self, workspace: &mut Workspace) {
        let tabs =
            workspace.tabs.iter_mut().filter_map(|t| Some((t.console.connection_id?, t.console.database.as_mut()?)));
        let notebooks =
            workspace.notebooks.iter_mut().filter_map(|n| n.db.as_mut().map(|db| (db.connection_id, &mut db.database)));
        for (id, database) in tabs.chain(notebooks) {
            if let Some(instance) = self.instance(id) {
                *database = instance.canonical_database(database).to_owned();
            }
        }
    }
}

impl Engine {
    pub fn save_workspace(&self, mut w: Workspace) -> Result<(), WorkspaceError> {
        self.shared.resolve_workspace(&mut w);
        self.shared.store.kv_set(KV_WORKSPACE, &w).map_err(|e| WorkspaceError::Store { message: e.to_string() })
    }

    pub fn settings(&self) -> Settings {
        self.shared.settings()
    }

    pub fn set_settings(&self, s: Settings) -> Result<(), SettingsError> {
        let mut access = self.shared.access.lock();
        let mut lease = Ok(());
        if access.mode != s.assistant_access {
            *access = access::AccessLease::new(s.assistant_access);
            lease = self.shared.store.kv_set("assistant_access", &*access);
            self.shared.access.changed(*access);
            self.shared.revoke_assistant_access();
        }
        let saved = self.shared.store.kv_set(KV_SETTINGS, &s);
        let before = std::mem::replace(&mut *self.shared.settings.write(), s.clone());
        drop(access);
        self.shared.reprobe_changed(&before.providers, &s.providers);
        lease.and(saved).map_err(|e| SettingsError::Unsaved { message: e.to_string() })
    }
}
