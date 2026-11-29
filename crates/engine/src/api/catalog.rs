use super::PROBE_TIMEOUT;
use crate::connection::{CatalogSlot, DbSlot, Instance, Wanted};
use crate::console::{Owed, SessionSlot, Work};
use crate::model::*;
use crate::session::Session;
use crate::view::{Known, Selection};
use crate::{Engine, Shared, connection, console, text, view};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

impl Shared {
    fn next_catalog_version(&self) -> u64 {
        self.next_catalog_version.fetch_add(1, Ordering::Relaxed)
    }

    /// Databases of `id` that may have a slot (`keep`): the home database, the shown ones, the
    /// database of every console on the connection, and the database of every running assistant
    /// turn. The ones that get a slot without being asked (`open`) are the same minus the shown
    /// databases past the auto-open cap.
    fn wanted(&self, instance: &Instance) -> Wanted {
        let mut keep = BTreeSet::from([instance.home.clone()]);
        for console in self.all_consoles() {
            let config = console.latest.lock().config.clone();
            if config.connection_id == instance.config.id {
                keep.insert(config.database);
            }
        }
        keep.extend(self.assistant.running_databases(instance.config.id));
        let shown = instance.shown();
        let mut open = keep.clone();
        open.extend(view::auto_open(&shown));
        keep.extend(shown);
        Wanted { keep, open }
    }

    /// Converges the current instance's slots to `wanted` and starts a load for each slot not
    /// loaded yet.
    pub(crate) fn reconcile(self: &Arc<Self>, id: ConnectionId) {
        if let Some(instance) = self.instance(id) {
            self.reconcile_instance(&instance);
        }
    }

    fn reconcile_instance(self: &Arc<Self>, instance: &Arc<Instance>) {
        self.converge(instance, || self.wanted(instance));
    }

    pub(crate) fn converge(self: &Arc<Self>, instance: &Arc<Instance>, wanted: impl FnOnce() -> Wanted) {
        let id = instance.config.id;
        let opened = instance.converge(id, wanted);
        self.republish_connection(id);
        for slot in opened {
            let shared = self.clone();
            let instance = instance.clone();
            self.spawn(async move {
                let _ = shared.ensure_catalog(&instance, &slot).await;
            });
        }
    }

    /// The slot of a wanted database, created on first use. The instance it converges is the one
    /// fetched here, so a reconnect in between cannot leave it without the slot; the slot is
    /// missing afterwards only when the instance closed or the database left `pg_database`.
    pub(crate) fn slot(self: &Arc<Self>, db: &DatabaseRef) -> Result<(Arc<Instance>, Arc<DbSlot>), CatalogError> {
        let instance = self.instance(db.connection_id).ok_or(CatalogError::NotConnected)?;
        let db = DatabaseRef {
            connection_id: db.connection_id,
            database: instance.canonical_database(&db.database).to_owned(),
        };
        if !instance.knows(&db.database) {
            return Err(CatalogError::UnknownDatabase { database: db.database.clone() });
        }
        if instance.slot(&db.database).is_none() {
            if !self.wanted(&instance).keep.contains(&db.database) {
                return Err(CatalogError::NotShown { database: db.database.clone() });
            }
            self.converge(&instance, || {
                let mut wanted = self.wanted(&instance);
                wanted.open.insert(db.database.clone());
                wanted
            });
        }
        let slot = instance.slot(&db.database).ok_or_else(|| {
            if instance.knows(&db.database) {
                CatalogError::NotConnected
            } else {
                CatalogError::UnknownDatabase { database: db.database.clone() }
            }
        })?;
        Ok((instance, slot))
    }

    /// The Ready catalog, or one load of it. Loads of one database are single-flight: callers
    /// that arrive during a load wait for it and get its result. A load that fails after an
    /// earlier one succeeded serves the last good catalog; the failure shows on the connection
    /// snapshot, and the next call tries again.
    pub(crate) async fn ensure_catalog(
        self: &Arc<Self>,
        instance: &Arc<Instance>,
        slot: &Arc<DbSlot>,
    ) -> Result<Arc<Catalog>, CatalogError> {
        if let Some(catalog) = slot.ready() {
            return Ok(catalog);
        }
        let mut meta = slot.meta.lock().await;
        if let Some(catalog) = slot.ready() {
            return Ok(catalog);
        }
        match self.load_catalog(instance, slot, &mut meta).await {
            Ok(catalog) => Ok(catalog),
            Err(e) => slot.last().ok_or(e),
        }
    }

    /// One load under the slot's session lock. Opens the session when the slot has none.
    async fn load_catalog(
        self: &Arc<Self>,
        instance: &Arc<Instance>,
        slot: &DbSlot,
        meta: &mut Option<Session>,
    ) -> Result<Arc<Catalog>, CatalogError> {
        let id = instance.config.id;
        if slot.last().is_none() {
            slot.set(CatalogSlot::Opening);
            self.republish_connection(id);
        }
        let session = match self.session_in(instance, slot, meta).await {
            Ok(session) => session,
            Err(e) => {
                let message = connection::connect_error_text(&e);
                slot.fail(message.clone());
                self.republish_connection(id);
                return Err(CatalogError::Failed { message });
            }
        };
        let version = self.next_catalog_version();
        let extra = view::system_schemas_to_load(
            &instance.view.read().database(&slot.db.database, &instance.home),
            instance.config.database_kind,
        );
        match session.catalog(slot.db.clone(), version, &extra).await {
            Ok(catalog) => {
                let catalog = Arc::new(catalog);
                slot.set(CatalogSlot::Ready(catalog.clone()));
                let owed_check = instance.show_checks.lock().remove(&slot.db.database);
                if owed_check {
                    self.check_shown_schemas(instance, &slot.db.database, &catalog).await;
                }
                self.republish_connection(id);
                Ok(catalog)
            }
            Err(e) => {
                let message = match session.closed_reason() {
                    Some(reason) => {
                        *meta = None;
                        reason
                    }
                    None => e.message,
                };
                slot.fail(message.clone());
                if slot.db.database == instance.home && meta.is_none() {
                    self.mark_lost(id, instance, message.clone());
                } else {
                    self.republish_connection(id);
                }
                Err(CatalogError::Failed { message })
            }
        }
    }

    /// The deferred half of `ViewEdit::Database { shown: true }`: a database shown while its
    /// catalog was unknown, whose stored `Only` selection resolves to no schema once the catalog
    /// is known, falls back to its default schema.
    async fn check_shown_schemas(self: &Arc<Self>, instance: &Arc<Instance>, database: &str, catalog: &Catalog) {
        let _edits = self.view_edits.lock().await;
        if instance.is_closed() {
            return;
        }
        let view = instance.view();
        let entry = view.database(database, &instance.home);
        if !matches!(entry.schemas, Selection::Only { .. }) || !view::resolve_schemas(&entry, catalog).is_empty() {
            return;
        }
        let known = Known { home: &instance.home, databases: &[], catalogs: &HashMap::new() };
        let next =
            view.apply(&ViewEdit::Schemas { database: database.to_owned(), preset: Preset::DefaultOnly }, &known);
        if let Err(e) = self.store.set_view(instance.config.id, &next) {
            eprintln!("connection view save failed: {e}");
        }
        *instance.view.write() = next;
    }

    /// Re-reads `pg_database` on the home session into the instance and drops the probe cache,
    /// since a database may have been dropped and recreated under the same name.
    async fn reread_databases(self: &Arc<Self>, instance: &Arc<Instance>) -> Result<(), CatalogError> {
        let failed = |message: String| CatalogError::Failed { message };
        let home = instance.slot(&instance.home).ok_or(CatalogError::NotConnected)?;
        let mut meta = home.meta.lock().await;
        let session = self
            .session_in(instance, &home, &mut meta)
            .await
            .map_err(|e| failed(connection::connect_error_text(&e)))?;
        let (databases, _) = session.list_databases().await.map_err(|e| failed(e.message))?;
        instance.probes.lock().clear();
        *instance.databases.write() = Arc::new(databases);
        Ok(())
    }

    /// The slot's open session, reopened if it died or was never opened.
    pub(crate) async fn session_in<'m>(
        self: &Arc<Self>,
        instance: &Arc<Instance>,
        slot: &DbSlot,
        meta: &'m mut Option<Session>,
    ) -> Result<&'m mut Session, ConnectError> {
        if meta.as_ref().is_some_and(|s| s.closed_reason().is_some()) {
            *meta = None;
        }
        if meta.is_none() {
            if instance.is_closed() {
                return Err(ConnectError::Network { message: "disconnected".into() });
            }
            let params = self.params(&instance.config, &slot.db.database)?;
            let session = Session::open_metadata(&params, &self.timezone).await?;
            self.watch_slot_session(instance, &slot.db, session.backend_pid, session.closed_watch());
            *meta = Some(session);
        }
        Ok(meta.as_mut().expect("opened above"))
    }

    /// The home session's death loses the instance. Another slot's death fails only its database,
    /// and the next load on it reopens the session. The task holds the instance weakly: the
    /// session it watches lives inside the instance, so a strong handle would keep that session
    /// open past a disconnect.
    pub(crate) fn watch_slot_session(
        self: &Arc<Self>,
        instance: &Arc<Instance>,
        db: &DatabaseRef,
        backend_pid: i32,
        mut closed: tokio::sync::watch::Receiver<Option<String>>,
    ) {
        let shared = self.clone();
        let instance: Weak<Instance> = Arc::downgrade(instance);
        let db = db.clone();
        self.spawn(async move {
            while closed.changed().await.is_ok() {
                let Some(reason) = closed.borrow().clone() else { continue };
                let Some(instance) = instance.upgrade() else { return };
                if db.database == instance.home {
                    shared.mark_lost(db.connection_id, &instance, reason);
                } else if let Some(slot) = instance.slot(&db.database) {
                    let mut meta = slot.meta.lock().await;
                    if meta.as_ref().is_some_and(|s| s.backend_pid == backend_pid) {
                        *meta = None;
                        slot.fail(reason);
                        shared.republish_connection(db.connection_id);
                    }
                }
                return;
            }
        });
    }

    pub(crate) fn schedule_refreshes(self: &Arc<Self>, db: DatabaseRef, owed: Owed) {
        if owed.catalog {
            match self.instance(db.connection_id) {
                Some(instance) if instance.config.database_kind == DatabaseKind::SqlServer => {
                    let tracked_slots: Vec<_> = instance.slots.lock().values().cloned().collect();
                    for slot in tracked_slots {
                        self.schedule_slot_catalog_refresh(instance.clone(), slot);
                    }
                }
                _ => self.schedule_catalog_refresh(db.clone()),
            }
        }
        if owed.databases {
            self.schedule_database_list_refresh(db.connection_id);
        }
    }

    fn schedule_catalog_refresh(self: &Arc<Self>, db: DatabaseRef) {
        let Ok((instance, slot)) = self.slot(&db) else { return };
        self.schedule_slot_catalog_refresh(instance, slot);
    }

    fn schedule_slot_catalog_refresh(self: &Arc<Self>, instance: Arc<Instance>, slot: Arc<DbSlot>) {
        if !slot.refresh.request() {
            return;
        }
        let shared = self.clone();
        self.spawn(async move {
            loop {
                let mut meta = slot.meta.lock().await;
                let _ = shared.load_catalog(&instance, &slot, &mut meta).await;
                drop(meta);
                if !slot.refresh.again() {
                    return;
                }
            }
        });
    }

    fn schedule_database_list_refresh(self: &Arc<Self>, id: ConnectionId) {
        let shared = self.clone();
        self.spawn(async move {
            let Some(instance) = shared.instance(id) else { return };
            match shared.reread_databases(&instance).await {
                Ok(()) => shared.reconcile_instance(&instance),
                Err(e) => eprintln!("database list refresh failed: {e:?}"),
            }
        });
    }

    /// The catalog of one database, loaded on first use. Only the home database, the shown ones,
    /// the databases of this connection's consoles, and those of running assistant turns get one.
    pub(crate) async fn catalog(self: &Arc<Self>, db: &DatabaseRef) -> Result<Arc<Catalog>, CatalogError> {
        let (instance, slot) = self.slot(db)?;
        self.ensure_catalog(&instance, &slot).await
    }

    pub(crate) async fn relation_detail(
        self: &Arc<Self>,
        db: &DatabaseRef,
        oid: u32,
    ) -> Result<RelationDetail, DetailError> {
        let (instance, slot) = self.slot(db).map_err(|error| DetailError::Catalog { error })?;
        // A `Failed` slot still serves its last catalog; reloading here would retry on every expand.
        let version = match slot.last() {
            Some(catalog) => catalog.version,
            None => {
                self.ensure_catalog(&instance, &slot).await.map_err(|error| DetailError::Catalog { error })?.version
            }
        };
        let mut meta = slot.meta.lock().await;
        let session = self
            .session_in(&instance, &slot, &mut meta)
            .await
            .map_err(|e| DetailError::Failed { message: connection::connect_error_text(&e) })?;
        session
            .detail(slot.db.clone(), oid, version)
            .await
            .map_err(|e| DetailError::Failed { message: e.message })?
            .ok_or(DetailError::Gone)
    }

    pub(crate) async fn object_script(
        self: &Arc<Self>,
        db: &DatabaseRef,
        target: &ScriptTarget,
    ) -> Result<ObjectScript, DetailError> {
        let (instance, slot) = self.slot(db).map_err(|error| DetailError::Catalog { error })?;
        let mut meta = slot.meta.lock().await;
        let session = self
            .session_in(&instance, &slot, &mut meta)
            .await
            .map_err(|e| DetailError::Failed { message: connection::connect_error_text(&e) })?;
        session.script(target).await
    }
}

impl Engine {
    pub async fn catalog(&self, db: DatabaseRef) -> Result<Arc<Catalog>, CatalogError> {
        self.shared.catalog(&db).await
    }

    pub async fn refresh_catalog(&self, db: DatabaseRef) -> Result<u64, CatalogError> {
        let (instance, slot) = self.shared.slot(&db)?;
        let mut meta = slot.meta.lock().await;
        Ok(self.shared.load_catalog(&instance, &slot, &mut meta).await?.version)
    }

    /// Re-reads `pg_database`, drops the probe cache, reconciles the slots, and refreshes every
    /// catalog that has been loaded or has failed. The "Refresh" item on the connection menu.
    pub async fn refresh_connection(&self, id: ConnectionId) -> Result<(), CatalogError> {
        let s = &self.shared;
        let instance = s.instance(id).ok_or(CatalogError::NotConnected)?;
        s.reread_databases(&instance).await?;
        s.reconcile_instance(&instance);
        for name in instance.slot_names() {
            let Some(slot) = instance.slot(&name) else { continue };
            if !matches!(slot.status(), CatalogStatus::Idle | CatalogStatus::Loading) {
                s.schedule_catalog_refresh(slot.db.clone());
            }
        }
        Ok(())
    }

    /// Applies one picker edit to the connection's stored view: apply, persist, reconcile the
    /// slots, reload the catalogs whose system schemas changed, republish. Refused while
    /// disconnected: a checkbox edit resolves against the instance's lists, which an edit without
    /// one would materialize from nothing.
    pub async fn edit_view(&self, id: ConnectionId, edit: ViewEdit) -> Result<(), CatalogError> {
        let s = &self.shared;
        let _edits = s.view_edits.lock().await;
        let instance = s.instance(id).ok_or(CatalogError::NotConnected)?;
        let view = instance.view();
        let databases = instance.databases.read().clone();
        // Showing a database whose catalog is unknown defers the empty-selection reset to its
        // first load. The check is registered before the catalogs are read: a load that finishes
        // in between is then seen here, and the check is withdrawn as `apply` covers it.
        let deferred = match &edit {
            ViewEdit::Database { name, shown: true } => Some(name.clone()),
            _ => None,
        };
        if let Some(name) = &deferred {
            instance.show_checks.lock().insert(name.clone());
        }
        let catalogs = instance.catalogs();
        let known = Known { home: &instance.home, databases: &databases, catalogs: &catalogs };
        let next = view.apply(&edit, &known);
        s.store.set_view(id, &next).map_err(|e| CatalogError::Failed { message: e.to_string() })?;
        // A schema choice or a hide supersedes a pending check; the check must not later reset
        // a selection the user made on purpose.
        let settled = match &edit {
            ViewEdit::Database { name, .. } if deferred.is_none() || catalogs.contains_key(name) => Some(name),
            ViewEdit::Schemas { database, .. } | ViewEdit::Schema { database, .. } => Some(database),
            _ => None,
        };
        if let Some(name) = settled {
            instance.show_checks.lock().remove(name);
        }
        let reload: Vec<String> = instance
            .slot_names()
            .into_iter()
            .filter(|db| {
                view::system_schemas_to_load(&view.database(db, &instance.home), instance.config.database_kind)
                    != view::system_schemas_to_load(&next.database(db, &instance.home), instance.config.database_kind)
            })
            .collect();
        *instance.view.write() = next;
        s.reconcile_instance(&instance);
        for database in reload {
            s.schedule_catalog_refresh(DatabaseRef { connection_id: id, database });
        }
        Ok(())
    }

    /// Counts the non-system schemas of the named databases that have no slot and no cached
    /// count, each through a short-lived session, at most `PROBE_PERMITS` at a time. Fire and
    /// forget: each result lands on the connection snapshot.
    pub fn probe_databases(&self, id: ConnectionId, databases: Vec<String>) {
        let s = &self.shared;
        let Some(instance) = s.instance(id) else { return };
        let candidates: Vec<String> =
            databases.into_iter().filter(|name| instance.slot(name).is_none() && instance.knows(name)).collect();
        let mut fresh = Vec::new();
        {
            let mut probes = instance.probes.lock();
            for name in candidates {
                if !probes.contains_key(&name) {
                    probes.insert(name.clone(), SchemaCount::Probing);
                    fresh.push(name);
                }
            }
        }
        if fresh.is_empty() {
            return;
        }
        s.republish_connection(id);
        for name in fresh {
            let (shared, instance) = (s.clone(), instance.clone());
            s.spawn(async move {
                let _permit = instance.probe_gate.acquire().await;
                if instance.is_closed() {
                    return;
                }
                let probe = async {
                    let params =
                        shared.params(&instance.config, &name).map_err(|e| connection::connect_error_text(&e))?;
                    let mut session = Session::open_metadata(&params, &shared.timezone)
                        .await
                        .map_err(|e| connection::connect_error_text(&e))?;
                    session.count_schemas().await.map_err(|e| e.message)
                };
                let count = match tokio::time::timeout(PROBE_TIMEOUT, probe).await {
                    Ok(Ok(count)) => SchemaCount::Known { count },
                    Ok(Err(message)) => SchemaCount::Unavailable { message },
                    Err(_) => {
                        SchemaCount::Unavailable { message: format!("timed out after {} s", PROBE_TIMEOUT.as_secs()) }
                    }
                };
                if instance.is_closed() {
                    return;
                }
                // A re-read cleared the cache while this probe ran; its count is of the old list.
                let mut probes = instance.probes.lock();
                if probes.get(&name) != Some(&SchemaCount::Probing) {
                    return;
                }
                probes.insert(name, count);
                drop(probes);
                shared.republish_connection(id);
            });
        }
    }

    /// Counts on the SQL Server tab's native session, or PostgreSQL's metadata session.
    pub async fn exact_row_count(
        &self,
        tab_id: TabId,
        db: DatabaseRef,
        schema: String,
        table: String,
        query: TableQuery,
    ) -> Result<u64, CountError> {
        let (instance, slot) = self.shared.slot(&db).map_err(|_| CountError::NotConnected)?;
        if instance.config.database_kind == DatabaseKind::Postgres {
            let sql = text::table_count(DatabaseKind::Postgres, &schema, &table, None, &query)
                .map_err(|message| CountError::Failed { message })?;
            let mut meta = slot.meta.lock().await;
            let session = self
                .shared
                .session_in(&instance, &slot, &mut meta)
                .await
                .map_err(|e| CountError::Failed { message: connection::connect_error_text(&e) })?;
            return session.count(&sql).await.map_err(|e| CountError::Failed { message: e.message });
        }

        let s = &self.shared;
        let failed = |message: &str| CountError::Failed { message: message.into() };
        let console = s.console(tab_id).ok_or_else(|| failed("The count tab is not configured."))?;
        let validate = |inner: &console::ConsoleInner| {
            if !s.instance(db.connection_id).is_some_and(|current| Arc::ptr_eq(&current, &instance)) {
                return Err(CountError::NotConnected);
            }
            if console.closed.load(Ordering::Relaxed)
                || !s.console(tab_id).is_some_and(|current| Arc::ptr_eq(&current, &console))
                || inner.config.connection_id != db.connection_id
                || instance.canonical_database(&inner.config.database) != instance.canonical_database(&db.database)
            {
                return Err(failed("The count tab's target changed."));
            }
            let current =
                s.config(inner.config.connection_id).ok_or_else(|| failed("The count tab is not configured."))?;
            if current.database_kind != DatabaseKind::SqlServer {
                return Err(failed("The count tab is not on SQL Server."));
            }
            if matches!(inner.session, SessionSlot::Busy { .. }) {
                return Err(failed("The count tab is busy."));
            }
            Ok(())
        };
        {
            let inner = console.inner.lock().await;
            validate(&inner)?;
        }
        let catalog = if !query.filters.is_empty() {
            Some(self.shared.catalog(&db).await.map_err(|error| match error {
                CatalogError::Failed { message } => CountError::Failed { message },
                _ => CountError::Failed { message: "Cannot load column types for table filters.".into() },
            })?)
        } else {
            None
        };
        let relation = catalog.as_ref().and_then(|catalog| catalog.relation(&schema, &table));
        let (config, needs_session) = {
            let inner = console.inner.lock().await;
            validate(&inner)?;
            (inner.config.clone(), matches!(inner.session, SessionSlot::Empty | SessionSlot::Lost { .. }))
        };
        let sql = text::table_count(DatabaseKind::SqlServer, &schema, &table, relation, &query)
            .map_err(|message| CountError::Failed { message })?;
        let fresh = if needs_session {
            Some(
                s.open_tab_session(&config)
                    .await
                    .map_err(|error| CountError::Failed { message: connection::connect_error_text(&error) })?,
            )
        } else {
            None
        };
        let run_id = s.next_run_id();
        let mut inner = console.inner.lock().await;
        validate(&inner)?;
        if let Some(idle) = fresh
            && matches!(inner.session, SessionSlot::Empty | SessionSlot::Lost { .. })
        {
            inner.session = SessionSlot::Idle(idle);
        }
        let (session, stop) =
            console.take_session(&mut inner, run_id, Work::Count).ok_or_else(|| failed("The count tab is busy."))?;
        console.publish(&mut inner, s);
        drop(inner);

        let (reply, result) = tokio::sync::oneshot::channel();
        s.spawn_holding(
            console.clone(),
            run_id,
            console::count_task(console, s.clone(), session, run_id, sql, stop, reply),
        );
        result.await.unwrap_or_else(|_| Err(failed("The count task stopped.")))
    }

    /// Defaults, keys, indexes, and triggers of one relation, read on the database's metadata
    /// session when the tree opens the relation. The engine keeps no copy.
    pub async fn relation_detail(&self, db: DatabaseRef, oid: u32) -> Result<RelationDetail, DetailError> {
        self.shared.relation_detail(&db, oid).await
    }

    /// The DDL that creates `target`, read on the database's metadata session.
    pub async fn object_script(&self, db: DatabaseRef, target: ScriptTarget) -> Result<ObjectScript, DetailError> {
        self.shared.object_script(&db, &target).await
    }
}
