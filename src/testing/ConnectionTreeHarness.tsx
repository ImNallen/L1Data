import { useRef } from "react";
import { ConnectionTree } from "../features/sidebar/ConnectionTree";

/** Exercises the tree's keyboard contract independently of the split sidebar. */
export function ConnectionTreeHarness() {
  const tree = useRef<HTMLDivElement>(null);
  return (
    <>
      <button type="button" data-testid="before-tree">
        Before tree
      </button>
      <ConnectionTree ref={tree} />
      <button type="button" data-testid="after-tree">
        After tree
      </button>
    </>
  );
}
