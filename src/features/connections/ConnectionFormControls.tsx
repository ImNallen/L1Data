import { EyeIcon, EyeOffIcon } from "lucide-react";
import { useRef, useState, type ReactNode } from "react";
import { cx, inputClass } from "../../ui/primitives";
import { CONNECTION_COLORS, type ConnectionColorId } from "./connectionColors";
import { type PasswordEdit } from "./connectionForm";

/** The id of the hint a `Field` draws for its control. The control points `aria-describedby` at it. */
export const hintOf = (id: string) => `${id}-hint`;

/** `live` reads the hint aloud when it changes, for a hint that turns into the field's error. */
export function Field({
  label,
  htmlFor,
  labelId,
  aside,
  hint,
  live,
  className,
  children,
}: {
  label: string;
  htmlFor?: string;
  labelId?: string;
  aside?: ReactNode;
  hint?: ReactNode;
  live?: boolean;
  className?: string;
  children: ReactNode;
}) {
  const id = htmlFor ?? labelId;
  return (
    <div className={cx("min-w-0", className)}>
      <div className="mb-1.5 flex items-baseline justify-between gap-2">
        <label id={labelId} htmlFor={htmlFor} className="text-ui-12 font-medium text-muted">
          {label}
        </label>
        {aside && <span className="text-ui-11.5 text-dim">{aside}</span>}
      </div>
      {children}
      {hint && (
        <div id={id && hintOf(id)} aria-live={live ? "polite" : undefined} className="mt-1.5 text-ui-12 text-dim">
          {hint}
        </div>
      )}
    </div>
  );
}

export type SegmentOption<T> = { value: T; label: string; disabled?: boolean; selectedClass?: string };

/** One choice of a few, as a thumb set into a track. A value no option has, such as a sign-in method from a newer version, selects none. */
export function Segmented<T extends string | null>({
  options,
  value,
  onChange,
  labelledBy,
  describedBy,
  testId,
}: {
  options: readonly SegmentOption<T>[];
  value: T;
  onChange: (value: T) => void;
  labelledBy: string;
  describedBy?: string;
  testId: string;
}) {
  const group = useRef<HTMLDivElement>(null);
  const enabled = options.filter((o) => !o.disabled);
  const current = enabled.findIndex((o) => o.value === value);
  const tabStop = enabled[Math.max(current, 0)]?.value;
  const optionId = (v: T) => `${testId}-${v ?? "none"}`;
  const step = (delta: number) => {
    const next = enabled[(current + delta + enabled.length) % enabled.length];
    if (!next || next.value === value) return;
    onChange(next.value);
    group.current?.querySelector<HTMLElement>(`[data-testid="${optionId(next.value)}"]`)?.focus();
  };
  return (
    <div
      ref={group}
      role="radiogroup"
      aria-labelledby={labelledBy}
      aria-describedby={describedBy}
      data-testid={testId}
      className="flex h-8 gap-0.5 rounded-lg bg-segment-track p-[3px] shadow-[inset_0_1px_2px_rgb(0_0_0/0.06)]"
      onKeyDown={(e) => {
        const delta = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
        if (delta === undefined) return;
        e.preventDefault();
        step(delta);
      }}
    >
      {options.map((o) => {
        const checked = o.value === value;
        return (
          <button
            key={optionId(o.value)}
            type="button"
            role="radio"
            aria-checked={checked}
            disabled={o.disabled}
            tabIndex={o.value === tabStop ? 0 : -1}
            data-testid={optionId(o.value)}
            onClick={() => !checked && onChange(o.value)}
            className={cx(
              "min-w-0 flex-1 truncate rounded-md border-[0.5px] px-2 text-ui-12.5 transition-colors disabled:pointer-events-none disabled:opacity-40",
              checked
                ? cx("border-segment-thumb-border bg-segment-thumb font-medium shadow-[0_1px_2px_rgb(0_0_0/0.08)]", o.selectedClass ?? "text-fg")
                : "border-transparent text-muted hover:text-fg",
            )}
          >
            {o.label}
          </button>
        );
      })}
    </div>
  );
}

export function SecretInput({
  id,
  testId,
  label,
  value,
  placeholder,
  onChange,
}: {
  id?: string;
  testId: string;
  label: string;
  value: string;
  placeholder: string;
  onChange: (value: string) => void;
}) {
  const [reveal, setReveal] = useState(false);
  const noun = label.toLowerCase();
  return (
    <div className="relative w-full">
      <input
        id={id}
        data-testid={testId}
        aria-label={label}
        type={reveal ? "text" : "password"}
        className={cx(inputClass, "pr-8")}
        value={value}
        placeholder={placeholder}
        onChange={(e) => onChange(e.target.value)}
      />
      <button
        type="button"
        data-testid={`${testId}-reveal`}
        aria-label={reveal ? `Hide ${noun}` : `Show ${noun}`}
        aria-pressed={reveal}
        onClick={() => setReveal(!reveal)}
        className="absolute top-1/2 right-1 grid size-6 -translate-y-1/2 place-items-center rounded-md text-dim hover:bg-hover hover:text-fg"
      >
        {reveal ? <EyeOffIcon size={14} /> : <EyeIcon size={14} />}
      </button>
    </div>
  );
}

export function ClearSecretButton({ testId, noun, cleared, onToggle }: { testId: string; noun: string; cleared: boolean; onToggle: () => void }) {
  return (
    <button type="button" data-testid={testId} onClick={onToggle} className="shrink-0 hover:text-fg">
      {cleared ? `Keep the saved ${noun}` : `Remove the saved ${noun}`}
    </button>
  );
}

export function secretPlaceholder(edit: PasswordEdit, saved: boolean, noun: string, empty: string): string {
  if (edit.kind === "keep") return `Saved ${noun}`;
  return edit.kind === "clear" && saved ? `${noun[0]?.toUpperCase()}${noun.slice(1)} will be removed` : empty;
}

type ColorChoice = ConnectionColorId | null;
const COLOR_CHOICES: readonly ColorChoice[] = [null, ...CONNECTION_COLORS.map((c) => c.id)];

export function ColorPicker({ value, onChange, labelledBy }: { value: ColorChoice; onChange: (c: ColorChoice) => void; labelledBy: string }) {
  const group = useRef<HTMLDivElement>(null);
  const step = (delta: number) => {
    const next = COLOR_CHOICES[(COLOR_CHOICES.indexOf(value) + delta + COLOR_CHOICES.length) % COLOR_CHOICES.length] ?? null;
    onChange(next);
    group.current?.querySelector<HTMLElement>(`[data-testid="conn-color-${next ?? "none"}"]`)?.focus();
  };
  return (
    <div
      ref={group}
      role="radiogroup"
      aria-labelledby={labelledBy}
      className="flex h-8 items-center gap-1.5"
      onKeyDown={(e) => {
        const delta = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
        if (delta === undefined) return;
        e.preventDefault();
        step(delta);
      }}
    >
      {COLOR_CHOICES.map((id) => {
        const color = CONNECTION_COLORS.find((c) => c.id === id);
        const checked = id === value;
        return (
          <button
            key={id ?? "none"}
            type="button"
            role="radio"
            aria-checked={checked}
            aria-label={color?.label ?? "No color"}
            tabIndex={checked ? 0 : -1}
            data-testid={`conn-color-${id ?? "none"}`}
            onClick={() => onChange(id)}
            className={cx("grid size-6 place-items-center rounded-md", checked && "ring-2 ring-run ring-offset-2 ring-offset-raised")}
          >
            {color ? (
              <span className="size-4 rounded-[4px]" style={{ backgroundColor: color.hex }} />
            ) : (
              <span className="size-4 rounded-[4px] border border-dashed border-dim" />
            )}
          </button>
        );
      })}
    </div>
  );
}
