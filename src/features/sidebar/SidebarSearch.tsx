import { SearchIcon, XIcon } from "lucide-react";
import { useRef, useState } from "react";
import { cx, IconButton } from "../../ui/primitives";

/** The settings sidebar's filter box. `count` is how many settings the query matches. */
export function SidebarSearch({
  testId,
  query,
  count,
  onQueryChange,
}: {
  testId: string;
  query: string;
  count: number;
  onQueryChange: (query: string) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const [focused, setFocused] = useState(false);

  return (
    <div className="mx-3 mb-1.5 flex h-[30px] shrink-0 items-center gap-1">
      <label
        className={cx(
          "group flex h-full min-w-0 flex-1 cursor-text items-center gap-[7px] rounded-md border pr-1.5 pl-[9px] text-dim",
          focused ? "border-focus bg-transparent" : "border-transparent bg-hover",
        )}
      >
        <SearchIcon size={13} className="shrink-0" />
        <input
          ref={input}
          data-testid={testId}
          aria-label="Search"
          type="text"
          value={query}
          placeholder="Search"
          spellCheck={false}
          autoComplete="off"
          onChange={(e) => onQueryChange(e.target.value)}
          onFocus={() => setFocused(true)}
          onBlur={() => setFocused(false)}
          className="h-full min-w-0 flex-1 bg-transparent text-ui-12 text-fg outline-none placeholder:text-dim"
        />
        {query && (
          <>
            <span data-testid={`${testId}-count`} className="shrink-0 text-ui-10.5 text-dim tabular-nums">
              {count}
            </span>
            <IconButton
              data-testid={`${testId}-clear`}
              aria-label="Clear search"
              className="size-5"
              onClick={() => {
                onQueryChange("");
                input.current?.focus();
              }}
            >
              <XIcon size={13} />
            </IconButton>
          </>
        )}
      </label>
    </div>
  );
}
