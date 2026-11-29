import { beginImport } from "../results/importState";
import { commands, type ConnectionConfig, type DatabaseRef, type Relation, type ScriptTarget } from "../../ipc/bindings";
import { isViewKind } from "../../state/catalog";
import { detailErrorText } from "../../ipc/errors";
import { useWorkspace } from "../../state/workspace";
import { ContextMenuItem, ContextMenuSeparator, ContextSubmenu } from "../../ui/primitives";
import { connect, confirmDelete, disconnect, refreshConnection } from "../connections/connectionActions";
import { openMapTab, openSqlTab } from "../editor/runActions";
import { tableKey } from "../schemaMap/model";
import { focusTable } from "../schemaMap/views";

function NewMenu({ db }: { db: DatabaseRef }) {
  return (
    <ContextSubmenu label="New" testId="tree-menu-new">
      <ContextMenuItem testId="tree-menu-query-console" onSelect={() => openSqlTab({ db })}>
        Query Console
      </ContextMenuItem>
    </ContextSubmenu>
  );
}

export function CellMenu({ db, schema }: { db: DatabaseRef; schema?: string }) {
  return (
    <>
      <ContextMenuItem testId="tree-menu-schema-map" onSelect={() => openMapTab({ db, schema: schema ?? null })}>
        Add schema map cell
      </ContextMenuItem>
      <NewMenu db={db} />
    </>
  );
}

export async function openObjectScript(db: DatabaseRef, target: ScriptTarget): Promise<void> {
  const res = await commands.objectScript(db, target);
  if (res.status === "error") return useWorkspace.getState().notify(detailErrorText(res.error));
  openSqlTab({ db, text: res.data.text, title: res.data.title });
  if (res.data.warnings.length > 0) useWorkspace.getState().notify(`L1 Data could not script: ${res.data.warnings.join("; ")}.`);
}

export function ScriptMenuItem({ db, target, label }: { db: DatabaseRef; target: ScriptTarget; label: string }) {
  return (
    <ContextMenuItem
      testId={label === "Script as CREATE" ? "tree-menu-script-create" : "tree-menu-open-source"}
      onSelect={() => void openObjectScript(db, target)}
    >
      {label}
    </ContextMenuItem>
  );
}

export function RelationMenu({ db, schema, rel }: { db: DatabaseRef; schema: string; rel: Relation }) {
  return (
    <>
      <ScriptMenuItem db={db} target={{ kind: "Relation", oid: rel.oid }} label="Script as CREATE" />
      {!isViewKind(rel.kind) && (
        <ContextMenuItem testId="tree-menu-show-in-map" onSelect={() => focusTable(openMapTab({ db, schema }), tableKey(schema, rel.name))}>
          Show in schema map
        </ContextMenuItem>
      )}
      {(rel.kind === "Table" || rel.kind === "PartitionedTable") && (
        <ContextMenuItem testId="tree-menu-import" onSelect={() => void beginImport({ db, schema, table: rel.name, oid: rel.oid })}>
          Import CSV…
        </ContextMenuItem>
      )}
      <ContextMenuSeparator />
      <NewMenu db={db} />
    </>
  );
}
export function ConnectionMenu({ config, shown }: { config: ConnectionConfig; shown: DatabaseRef[] | null }) {
  const connected = shown !== null;
  const open = useWorkspace((s) => s.open);
  return (
    <>
      {connected ? (
        <ContextMenuItem onSelect={() => void disconnect(config.id)}>Disconnect</ContextMenuItem>
      ) : (
        <ContextMenuItem onSelect={() => void connect(config.id)}>Connect</ContextMenuItem>
      )}
      <ContextMenuItem onSelect={() => openSqlTab({ db: shown?.[0] ?? { connectionId: config.id, database: config.database } })}>New SQL tab</ContextMenuItem>
      {connected && <ContextMenuItem onSelect={() => void refreshConnection(config.id)}>Refresh catalog</ContextMenuItem>}
      <ContextMenuSeparator />
      <ContextMenuItem testId="conn-edit" onSelect={() => open({ kind: "connection", editing: config.id })}>
        Edit…
      </ContextMenuItem>
      <ContextMenuItem danger onSelect={() => void confirmDelete(config.id)}>
        Delete
      </ContextMenuItem>
    </>
  );
}
