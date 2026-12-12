import { expect, it } from "vitest";
import type { ColumnMeta, KeyInfo, RelationDetail } from "../../ipc/bindings";
import { buildCatalogView } from "../../state/catalog";
import { shopCatalog } from "../../testing/shopCatalog";
import { keyedRelations, keyLinks, tableColumns } from "./foreignKeys";

const catalog = shopCatalog("c1", 1);
const orders = catalog.schemas[1]!.relations.find((r) => r.name === "orders")!;
orders.columns[1]!.fk = true;
const view = buildCatalogView(catalog);

const foreign = (name: string, columns: string[], refTable: string, refColumns: string[]): KeyInfo => ({
  name,
  columns,
  kind: { kind: "Foreign", refSchema: "public", refTable, refColumns, onDelete: "NoAction", onUpdate: "NoAction" },
});
const detail: RelationDetail = {
  db: catalog.db,
  oid: orders.oid,
  catalogVersion: 1,
  defaults: [],
  keys: [
    { name: "orders_pkey", columns: ["id"], kind: { kind: "Primary" } },
    foreign("orders_customer_id_fkey", ["customer_id"], "customers", ["id"]),
    foreign("orders_customer_id_status_fkey", ["customer_id", "status"], "addresses", ["customer_id", "id"]),
  ],
  indexes: [],
  referencedBy: [],
  triggers: [],
};

const column = (name: string, attnum?: number): ColumnMeta => ({
  name,
  type: { display: "bigint", category: "Integer" },
  source: attnum === undefined ? null : { tableOid: orders.oid, attnum },
});

it("links each foreign key whose columns are all in the result, by result column index in key order", () => {
  const someColumns = tableColumns(view, { db: catalog.db, columns: [column("customer_id", 2), column("n")] });
  expect(keyLinks(someColumns, () => detail)).toEqual([
    {
      direction: "parent",
      name: "orders_customer_id_fkey",
      columns: ["customer_id"],
      schema: "public",
      table: "customers",
      resultColumns: [0],
      refColumns: ["id"],
    },
  ]);

  const allColumns = tableColumns(view, { db: catalog.db, columns: [column("status", 3), column("id", 1), column("customer_id", 2)] });
  expect(keyLinks(allColumns, () => detail).map((l) => [l.table, l.resultColumns])).toEqual([
    ["customers", [2]],
    ["addresses", [2, 0]],
  ]);
});

it("gives each copy of a single-column key its own link", () => {
  const twoCopies = tableColumns(view, { db: catalog.db, columns: [column("customer_id", 2), column("id", 1), column("customer_id", 2)] });
  expect(keyLinks(twoCopies, () => detail).map((l) => [l.name, l.resultColumns])).toEqual([
    ["orders_customer_id_fkey", [0]],
    ["orders_customer_id_fkey", [2]],
  ]);
});

it("refuses a multi-column key when the result holds a column of its table twice, as a self-join does", () => {
  const selfJoin = tableColumns(view, { db: catalog.db, columns: [column("id", 1), column("customer_id", 2), column("id", 1), column("status", 3)] });
  expect(keyLinks(selfJoin, () => detail).map((l) => [l.name, l.resultColumns])).toEqual([["orders_customer_id_fkey", [1]]]);
});

it("maps only columns that name a table column, and only in the catalog of the database the rows came from", () => {
  const unsourced = { db: catalog.db, columns: [column("id"), column("customer_id")] };
  expect(tableColumns(view, unsourced)).toEqual([null, null]);
  const sourced = { db: catalog.db, columns: [column("id", 1), column("customer_id", 2)] };
  expect(tableColumns(view, sourced)).toEqual([
    { oid: orders.oid, name: "id", key: true },
    { oid: orders.oid, name: "customer_id", key: true },
  ]);
  expect(tableColumns(view, { ...sourced, db: { connectionId: "c1", database: "reporting" } })).toEqual([null, null]);
});

it("prefetches primary and foreign keys and looks up other columns on demand", () => {
  expect(keyedRelations(tableColumns(view, { db: catalog.db, columns: [column("id", 1), column("status", 3)] }))).toEqual([orders.oid]);
  const other = tableColumns(view, { db: catalog.db, columns: [column("status", 3)] });
  expect(keyedRelations(other)).toEqual([]);
  expect(keyedRelations(other, 0)).toEqual([orders.oid]);
  expect(keyedRelations(tableColumns(view, { db: catalog.db, columns: [column("id", 1), column("customer_id", 2)] }))).toEqual([orders.oid]);
});

it("matches incoming composite keys by source identity in key order, only with every part present", () => {
  const incoming = {
    ...detail,
    keys: [],
    referencedBy: [
      {
        name: "fk_invoice",
        schema: "billing",
        table: "invoices",
        columns: [
          { source: "buyer", target: "customer_id" },
          { source: "sale", target: "id" },
        ],
      },
    ],
  };
  const columns = tableColumns(view, { db: catalog.db, columns: [column("sale_id", 1), column("buyer_id", 2)] });
  expect(keyLinks(columns, () => incoming)).toEqual([
    {
      direction: "children",
      name: "fk_invoice",
      schema: "billing",
      table: "invoices",
      columns: ["customer_id", "id"],
      refColumns: ["buyer", "sale"],
      resultColumns: [1, 0],
    },
  ]);
  expect(keyLinks(columns.slice(1), () => incoming)).toEqual([]);
  expect(keyLinks([...columns, ...columns], () => incoming)).toEqual([]);
});
