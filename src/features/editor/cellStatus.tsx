import { CheckIcon, CircleAlertIcon } from "lucide-react";
import { useSyncExternalStore } from "react";
import type { RunState, TabId } from "../../ipc/bindings";
import { runSummary, type ResultPick } from "../../state/status";
import { useWorkspace } from "../../state/workspace";
import { cx } from "../../ui/primitives";
import { useNow } from "../../ui/useNow";
import { staleReason } from "../notebooks/cellReferences";
import { onBuffersChanged } from "./editorStates";

const onStaleInputs = (changed: () => void) => {
  const buffers = onBuffersChanged(changed);
  const workspace = useWorkspace.subscribe(changed);
  return () => {
    buffers();
    workspace();
  };
};

/** Why the cell's last run no longer matches the cells it inlined, or "" while it does. */
export function useStaleReason(id: TabId): string {
  const reason = () => staleReason(id);
  return useSyncExternalStore(onStaleInputs, reason, reason);
}

/** A cell's last run, as the results pane would sum it up, so it shows while the cell's results do not. */
export function RunStatus({ testId, run, picked, className }: { testId: string; run: RunState; picked: ResultPick | undefined; className?: string }) {
  const now = useNow(run.kind === "Running", 1000);
  const summary = runSummary(run, picked, now);
  if (!summary) return null;
  return (
    <span
      data-testid={testId}
      title={summary.text}
      className={cx(
        "flex max-w-[40%] shrink-0 items-center gap-1 text-ui-11 font-normal tabular-nums",
        summary.tone === "error" ? "text-danger" : "text-dim",
        className,
      )}
    >
      {summary.tone === "ok" && <CheckIcon size={13} aria-hidden className="shrink-0 text-green" />}
      {summary.tone === "error" && <CircleAlertIcon size={12} className="shrink-0" aria-label="Query failed" />}
      <span className="truncate">{summary.text}</span>
    </span>
  );
}
