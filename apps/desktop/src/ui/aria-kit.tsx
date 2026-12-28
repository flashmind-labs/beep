import { useEffect, useRef, type RefObject } from "react";
import type { Key } from "react-aria-components";
import { Input } from "react-aria-components/Input";
import { SearchField } from "react-aria-components/SearchField";
import { ToggleButton } from "react-aria-components/ToggleButton";
import { ToggleButtonGroup } from "react-aria-components/ToggleButtonGroup";
import { Icon } from "./icons.tsx";
import { NO_AUTO } from "./kit.tsx";
import { dialogOpen } from "./parts.tsx";
import { commandKey } from "./platform.ts";

// Kit controls on React Aria, kept apart from kit.tsx because loading React
// Aria sets up global listeners a bare test DOM cannot take. Segmented draws
// `div[role=radiogroup]` with `button[role=radio][aria-checked]` where `.hv-seg`
// is `span[role=group]` with `button[aria-pressed]`; rules on
// `[aria-pressed=true]` must also match `[data-selected]`, and its buttons
// carry the class `react-aria-ToggleButton`.

/// One choice of a few, as a row of buttons.
export function Segmented<K extends string>({ label, options, value, onChange, className = "hv-seg" }: {
  label: string; options: readonly { id: K; label: string; disabled?: boolean }[]; value: K | null; onChange(id: K): void; className?: string;
}) {
  const change = (keys: Set<Key>) => {
    const picked = options.find(option => keys.has(option.id));
    if (picked) onChange(picked.id);
  };

  return <ToggleButtonGroup className={className} aria-label={label} selectionMode="single" disallowEmptySelection selectedKeys={value === null ? [] : [value]} onSelectionChange={change}>
    {options.map(option => <ToggleButton key={option.id} id={option.id} isDisabled={option.disabled}>{option.label}</ToggleButton>)}
  </ToggleButtonGroup>;
}

/// A page's search field, which `/` and Cmd/Ctrl+F focus.
export function FindField({ label, value, onChange, glass = false }: { label: string; value: string; onChange(text: string): void; glass?: boolean }) {
  const field = useRef<HTMLInputElement>(null);
  useSearchKeys(field);

  return <SearchField className={glass ? "pj-find glass" : "pj-find"} aria-label={label} value={value} onChange={onChange}>
    {glass && <Icon name="find" size={13}/>}
    <Input ref={field} placeholder={label} {...NO_AUTO}/>
    {!value && <kbd className="pj-find-key" aria-hidden="true">/</kbd>}
  </SearchField>;
}

/// `/` or Cmd/Ctrl+F focuses the search while its page shows and no
/// field, dialog or other handler has the key.
function useSearchKeys(field: RefObject<HTMLInputElement | null>) {
  useEffect(() => {
    const keys = (event: KeyboardEvent) => {
      const input = field.current;
      if (!input || event.defaultPrevented || event.isComposing || event.altKey || !input.checkVisibility() || dialogOpen()) return;

      const target = event.target instanceof HTMLElement ? event.target : null;
      const typing = !!target && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName));
      const find = commandKey(event) && !event.shiftKey && event.key.toLowerCase() === "f";
      const slash = event.key === "/" && !event.metaKey && !event.ctrlKey && !typing;
      if (!find && !slash) return;

      event.preventDefault();
      input.focus();
      input.select();
    };
    document.addEventListener("keydown", keys);
    return () => document.removeEventListener("keydown", keys);
  }, [field]);
}
