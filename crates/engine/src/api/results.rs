use crate::model::*;
use crate::{Engine, aggregate, export, plan, profile, results, showplan, sql};

impl Engine {
    pub fn result_page(&self, r: ResultRef, start: u32, len: u32) -> Result<RowPage, ResultError> {
        let set = self.shared.result_set(r).ok_or(ResultError::Gone)?;
        set.page(start, len).ok_or(ResultError::OutOfRange)
    }

    pub fn result_cell(&self, r: ResultRef, row: u32, col: u16) -> Result<Option<String>, ResultError> {
        let set = self.shared.result_set(r).ok_or(ResultError::Gone)?;
        set.cell(row, col).ok_or(ResultError::OutOfRange)
    }

    pub async fn result_cell_matches(
        &self,
        r: ResultRef,
        cell: ResultCell,
        query: String,
    ) -> Result<bool, ResultError> {
        let set = self.shared.result_set(r).ok_or(ResultError::Gone)?;
        let shared = self.shared.clone();
        self.shared
            .runtime
            .spawn_blocking(move || set.cell_matches(cell, &query, || shared.result_set(r).is_some()))
            .await
            .expect("result_cell_matches task panicked")
    }

    pub async fn result_find(
        &self,
        r: ResultRef,
        query: String,
        direction: ResultFindDirection,
    ) -> Result<ResultFind, ResultError> {
        let set = self.shared.result_set(r).ok_or(ResultError::Gone)?;
        let shared = self.shared.clone();
        self.shared
            .runtime
            .spawn_blocking(move || set.find(&query, direction, || shared.result_set(r).is_some()))
            .await
            .expect("result_find task panicked")
    }

    pub async fn result_aggregate(
        &self,
        r: ResultRef,
        rows: RowSpan,
        cols: ColSpan,
    ) -> Result<CellAggregate, ResultError> {
        let set = self.shared.result_set(r).ok_or(ResultError::Gone)?;
        self.shared
            .runtime
            .spawn_blocking(move || {
                let copied = set.copy_rect(rows, cols)?;
                Ok(aggregate::aggregate(&copied))
            })
            .await
            .expect("result_aggregate task panicked")
    }

    pub async fn result_series(
        &self,
        r: ResultRef,
        x: Option<u16>,
        y: u16,
        max_points: u32,
    ) -> Result<ChartSeries, ResultError> {
        let set = self.shared.result_set(r).ok_or(ResultError::Gone)?;
        self.shared
            .runtime
            .spawn_blocking(move || set.series(x, y, max_points))
            .await
            .expect("result_series task panicked")
    }

    pub async fn result_profile(&self, r: ResultRef, col: u16) -> Result<ColumnProfile, ResultError> {
        let set = self.shared.result_set(r).ok_or(ResultError::Gone)?;
        self.shared
            .runtime
            .spawn_blocking(move || Ok(profile::profile(&set.column(col)?)))
            .await
            .expect("result_profile task panicked")
    }

    /// The SQL of the rows behind one row of a grouped result. It rewrites the SQL that produced the
    /// result, and only the SQL that may run again unasked.
    pub fn result_drill(&self, r: ResultRef, point: DrillPoint) -> Result<DrillQuery, DrillError> {
        let set = self.shared.result_set(r).ok_or(DrillError::Gone)?;
        let unsupported = |reason: &str| DrillError::Unsupported { reason: reason.into() };
        if set.origin.page {
            return Err(unsupported("A table page filters the table instead."));
        }
        let sql = match &set.origin.rerun {
            results::Rerun::Ready(sql) => sql,
            results::Rerun::Unvetted { .. } => {
                return Err(unsupported("The chart's query calls functions that may not be safe to run again."));
            }
            results::Rerun::Refused(reason) => return Err(unsupported(reason)),
        };
        let query = |sql: String| DrillQuery { sql, db: set.db.clone(), schema: set.origin.schema.clone() };
        if set.database_kind == DatabaseKind::SqlServer {
            let refused = |reason: sql::tsql::drill::Refusal| {
                if reason.ungrouped() { DrillError::Ungrouped } else { unsupported(&reason.to_string()) }
            };
            let drill = sql::tsql::drill::plan(sql).map_err(refused)?;
            let types = drill
                .columns()
                .map(|c| set.columns.get(usize::from(c)).map(|k| k.r#type.display.as_str()))
                .collect::<Option<Vec<_>>>()
                .ok_or(DrillError::OutOfRange)?;
            types.iter().try_for_each(|t| sql::tsql::drill::comparable(t)).map_err(refused)?;
            return match point {
                DrillPoint::Probe => Ok(query(String::new())),
                DrillPoint::Row { row, title } => {
                    let values = drill
                        .columns()
                        .map(|c| set.cell(row, c))
                        .collect::<Option<Vec<_>>>()
                        .ok_or(DrillError::OutOfRange)?;
                    let text = drill.sql(&types, &values, &title).map_err(refused)?;
                    match sql::tsql::rerun_refusal(&text) {
                        None => Ok(query(text)),
                        Some(reason) => Err(unsupported(reason)),
                    }
                }
            };
        }
        let drill = sql::drill::plan(sql).map_err(|reason| {
            if sql::drill::UNGROUPED.contains(&reason) { DrillError::Ungrouped } else { unsupported(reason) }
        })?;
        let keys = drill
            .columns()
            .map(|c| set.columns.get(usize::from(c)))
            .collect::<Option<Vec<_>>>()
            .ok_or(DrillError::OutOfRange)?;
        // PostgreSQL cannot read a text literal as an anonymous record, so `(ROW(a, b)) = '(1,2)'` always fails.
        if keys.iter().any(|k| k.r#type.display == "record") {
            return Err(unsupported("A grouped column is an anonymous ROW, which cannot be compared to its text."));
        }
        match point {
            DrillPoint::Probe => Ok(query(String::new())),
            DrillPoint::Row { row, title } => {
                let values = drill
                    .columns()
                    .map(|c| set.cell(row, c))
                    .collect::<Option<Vec<_>>>()
                    .ok_or(DrillError::OutOfRange)?;
                Ok(query(drill.sql(&values, &title)))
            }
        }
    }

    pub fn result_plan(&self, r: ResultRef) -> Result<Plan, ResultError> {
        let set = self.shared.result_set(r).ok_or(ResultError::Gone)?;
        if set.meta().truncated.is_some() {
            return Err(ResultError::NotAPlan { what: "The plan was truncated.".into() });
        }
        let format = set.plan_format.ok_or(ResultError::NotAPlan { what: "The result is not a plan.".into() })?;
        let cell = set.cell(0, 0).ok_or(ResultError::NotAPlan { what: "The result is not a plan.".into() })?;
        drop(set);
        let Some(document) = cell else {
            return Err(ResultError::NotAPlan { what: "The result is not a plan.".into() });
        };
        let parsed = match format {
            PlanFormat::Json => plan::parse(&document),
            PlanFormat::Xml => showplan::parse(&document),
        };
        parsed.map_err(|what| ResultError::NotAPlan { what })
    }

    /// Writes one result to `path` as `format`. The file appears at `path` only when complete, and
    /// every error leaves `path` as it was.
    pub async fn result_export(
        &self,
        r: ResultRef,
        format: ExportFormat,
        scope: ExportScope,
        path: String,
    ) -> Result<ExportSummary, ExportError> {
        export::export(&self.shared, r, format, scope, path).await
    }
}
