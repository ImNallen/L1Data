import { useEffect, useMemo } from "react";
import { useShallow } from "zustand/react/shallow";
import type { RelationDetail, ResultMeta } from "../../ipc/bindings";
import { sourceColumn, useCatalog, viewFor, type CatalogView } from "../../state/catalog";
import { sameDb } from "../../state/dbKey";
import { detailKey, useRelationDetail } from "../../state/relationDetail";

type TableColumn = { oid: number; name: string; key: boolean };

export type KeyLink = {
  direction: "parent" | "children";
  name: string;
  columns: string[];
  schema: string;
  table: string;
  resultColumns: number[];
  refColumns: string[];
};

export function tableColumns(view: CatalogView | undefined, meta: Pick<ResultMeta, "db" | "columns">): (TableColumn | null)[] {
  if (!view || !sameDb(view.catalog.db, meta.db)) return meta.columns.map(() => null);
  return meta.columns.map((c) => {
    const hit = sourceColumn(view, c.source);
    return hit && c.source ? { oid: c.source.tableOid, name: hit.name, key: hit.fk || hit.pk } : null;
  });
}

export function keyedRelations(columns: (TableColumn | null)[], menuColumn?: number): number[] {
  return [...new Set(columns.flatMap((c, i) => (c && (c.key || i === menuColumn) ? [c.oid] : [])))];
}

export function keyLinks(columns: (TableColumn | null)[], detailOf: (oid: number) => RelationDetail | null | undefined): KeyLink[] {
  return [...new Set(columns.map((c) => c?.oid))].flatMap((oid) => {
    if (oid === undefined) return [];
    const detail = detailOf(oid);
    if (!detail) return [];
    const own = columns.flatMap((c) => (c?.oid === oid ? [c.name] : []));
    const tableShownTwice = new Set(own).size < own.length;
    const at = (name: string) => columns.flatMap((c, i) => (c?.oid === oid && c.name === name ? [i] : []));
    const keys: Omit<KeyLink, "resultColumns">[] = [];
    for (const { kind, name, columns } of detail.keys) {
      if (kind.kind === "Foreign") keys.push({ direction: "parent", name, columns, schema: kind.refSchema, table: kind.refTable, refColumns: kind.refColumns });
    }
    for (const { name, schema, table, columns } of detail.referencedBy) {
      keys.push({ direction: "children", name, schema, table, columns: columns.map((p) => p.target), refColumns: columns.map((p) => p.source) });
    }
    return keys.flatMap((key) => {
      const link = (resultColumns: number[]) => ({ ...key, resultColumns });
      const hits = key.columns.map(at);
      if (hits.length === 1) return hits[0]!.map((i) => link([i]));
      return !tableShownTwice && hits.every((h) => h.length === 1) ? [link(hits.map((h) => h[0]!))] : [];
    });
  });
}

export function useKeyLinks(meta: ResultMeta, menuColumn?: number): KeyLink[] {
  const view = useCatalog((s) => viewFor(s.views, meta.db));
  const columns = useMemo(() => tableColumns(view, meta), [view, meta]);
  const relations = useMemo(() => keyedRelations(columns, menuColumn), [columns, menuColumn]);
  const version = view?.catalog.version;
  useEffect(() => {
    if (version !== undefined) for (const oid of relations) void useRelationDetail.getState().ensure(meta.db, version, oid);
  }, [meta.db, version, relations]);
  // Only the details of the relations this result shows, so opening other tables' details elsewhere leaves the grid alone.
  const details = useRelationDetail(useShallow((s) => relations.map((oid) => s.entries[detailKey(meta.db, oid)]?.detail)));
  return useMemo(() => keyLinks(columns, (oid) => details[relations.indexOf(oid)]), [columns, relations, details]);
}
