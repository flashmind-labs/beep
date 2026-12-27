import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { reason } from "./format.ts";
import type { ConfirmOptions, RenameOptions, TickFound } from "./menu.tsx";
import { Button, Checkbox, NO_AUTO, SheetHead } from "./kit.tsx";
import { useDialogRef } from "./parts.tsx";

/// Where a menu opens: at a click, or above the button that opened it.
export type MenuPlace = { x: number; y: number } | HTMLElement;

/// The box of a menu at `at`, kept inside the window. A click outside it,
/// leaving the window or the user scrolling closes it; Esc also gives focus
/// back. One above a button follows it, as when a phone's keyboard closes.
export function MenuBox({ at, close, escape, children }: { at: MenuPlace; close(): void; escape(): void; children?: ReactNode }) {
  const menuBox = useRef<HTMLDivElement>(null);
  const dialog = useDialogRef(menuBox);
  const [place, setPlace] = useState<CSSProperties>({});
  useLayoutEffect(() => {
    const box = menuBox.current;
    if (!box) return;

    const fit = () => {
      const w = box.offsetWidth, h = box.offsetHeight;
      if (at instanceof HTMLElement) {
        // Held by its bottom edge, so it grows up from the button as its lines land. The page's
        // height, not the window's: iOS shrinks the window alone while the keyboard is up.
        const button = at.getBoundingClientRect(), page = document.documentElement.clientHeight;
        const left = Math.max(4, Math.min(button.left, innerWidth - w - 4)), bottom = Math.max(4, Math.min(page - button.top + 6, page - h - 4));
        const origin = `${Math.max(0, button.left + button.width / 2 - left)}px 100%`;
        return setPlace(was => was.left === left && was.bottom === bottom && was.transformOrigin === origin ? was : { left, bottom, transformOrigin: origin });
      }
      setPlace(was => {
        // A list that shrinks, as a search narrows it, stays where it is.
        const x = typeof was.left === "number" ? was.left : at.x, y = typeof was.top === "number" ? was.top : at.y;
        const left = Math.max(4, Math.min(x, innerWidth - w - 4)), top = Math.max(4, Math.min(y, innerHeight - h - 4));
        const origin = `${Math.max(0, Math.min(w, at.x - left))}px ${Math.max(0, Math.min(h, at.y - top))}px`;
        return was.left === left && was.top === top && was.transformOrigin === origin ? was : { left, top, transformOrigin: origin };
      });
    };
    fit();

    // Lines can land after this pass, and a wider list must still fit.
    const resized = new ResizeObserver(fit);
    resized.observe(box);
    if (at instanceof HTMLElement) {
      if (at.parentElement) resized.observe(at.parentElement);
      window.addEventListener("resize", fit);
    }
    return () => { resized.disconnect(); window.removeEventListener("resize", fit); };
  }, [at, children]);
  useEffect(() => {
    // Its own button closes it on the click, not before.
    const own = (target: EventTarget | null) => target instanceof Node && (menuBox.current?.contains(target) || at instanceof HTMLElement && at.contains(target));
    const away = (event: Event) => { if (!own(event.target)) close(); };
    const keys = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.isComposing) return;
      escape();
      event.preventDefault();
      event.stopImmediatePropagation();
    };
    window.addEventListener("mousedown", away, true);
    window.addEventListener("keydown", keys, true);
    window.addEventListener("blur", close);
    // Only the user's scroll closes it: views that draw again restore their
    // own scroll, and the tapped button may scroll into view.
    window.addEventListener("wheel", away, { capture: true, passive: true });
    window.addEventListener("touchmove", away, { capture: true, passive: true });
    return () => {
      window.removeEventListener("mousedown", away, true);
      window.removeEventListener("keydown", keys, true);
      window.removeEventListener("blur", close);
      window.removeEventListener("wheel", away, true);
      window.removeEventListener("touchmove", away, true);
    };
  }, [at, close, escape]);

  return <div className="cc-menu" ref={dialog} style={place}>{children}</div>;
}

/// What a tick's check came to: still looking, what it found, or why it could not look.
type Look = { state: "idle" } | { state: "looking" } | { state: "found"; found: TickFound } | { state: "failed"; why: string };

export function ConfirmView({ options, close, pending }: { options: ConfirmOptions; close(): void; pending(value: boolean): void }) {
  const [busy, setBusy] = useState(false), [ticked, setTicked] = useState(false);
  const [error, setError] = useState<string | null>(null), [result, setResult] = useState<string | null>(null);
  const [look, setLook] = useState<Look>({ state: "idle" });
  const action = useRef<HTMLButtonElement>(null), currentTick = useRef(false), asked = useRef(0);
  useLayoutEffect(() => { action.current?.focus(); }, []);
  const shown = useRef(true);
  useEffect(() => { shown.current = true; return () => { shown.current = false; }; }, []);
  const check = () => {
    const found = options.tick?.check;
    if (!found) return;
    const at = ++asked.current;
    setLook({ state: "looking" });
    found.run().then(
      found => { if (at === asked.current) setLook({ state: "found", found }); },
      failure => { if (at === asked.current) setLook({ state: "failed", why: reason(failure) }); },
    );
  };
  const tick = (checked: boolean) => {
    currentTick.current = checked;
    setTicked(checked);
    setError(null);
    if (checked) check();
    else { asked.current += 1; setLook({ state: "idle" }); }
  };
  const found = look.state === "found" ? look.found : null;
  const run = async () => {
    if (busy || look.state === "looking") return;
    pending(true); setBusy(true); setError(null);
    try {
      const response = await options.run(ticked, found);
      pending(false); setBusy(false);
      const said = currentTick.current && typeof response === "string" && response ? response : null;
      if (!shown.current) { if (said) options.closed?.(said, false); }
      else if (said) setResult(said);
      else close();
    } catch (failure) {
      if (!shown.current) { options.closed?.(reason(failure), true); return; }
      pending(false); setBusy(false); setError(reason(failure));
      // What it found may be what changed.
      if (currentTick.current) check();
    }
  };
  if (result !== null) return <><SheetHead title={options.title} /><div className="am-msg">{result}</div><div className="gp-foot"><Button onClick={close}>Close</Button></div></>;
  const note = !ticked || !options.tick ? options.note
    : look.state === "looking" ? options.tick.check?.busy
    : look.state === "failed" ? look.why
    : found?.note ?? options.tick.note;
  const lines = found?.lines ?? [];
  const after = ticked ? found?.after ?? null : null;
  const label = found?.action ?? (ticked && look.state === "failed" ? options.tick?.check?.failed : null) ?? options.action;
  return <><SheetHead title={options.title} /><div className="am-msg">{options.text}</div>{options.tick && <label className="am-sub am-tick"><Checkbox checked={ticked} change={tick} />{options.tick.label}</label>}<div className="am-sub" hidden={!note}>{note}</div>{lines.length > 0 && <ul className="am-only">{lines.map(line => <li key={line}>{line}</li>)}</ul>}{after && <div className="am-sub">{after}</div>}<div className="am-msg bad" hidden={error === null}>{error}</div><div className="gp-foot"><Button look="quiet" onClick={close}>Cancel</Button><Button ref={action} danger disabled={busy || look.state === "looking"} onClick={() => { void run(); }}>{label}</Button></div></>;
}

export function RenameView({ options, close, pending }: { options: RenameOptions; close(): void; pending(value: boolean): void }) {
  const [text, setText] = useState(options.value), [busy, setBusy] = useState(false), [error, setError] = useState<string | null>(null);
  const field = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => { field.current?.focus(); field.current?.select(); }, []);
  const save = async () => {
    const value = text.trim();
    if (busy) return;
    if (!value || value === options.value) return close();
    pending(true); setBusy(true); setError(null);
    try {
      await options.run(value);
      pending(false); setBusy(false); close();
    } catch (failure) {
      pending(false); setBusy(false); setError(reason(failure));
    }
  };
  return <><SheetHead title={options.title} /><div className="am-line"><input ref={field} className="gp-field" value={text} {...NO_AUTO} onChange={event => setText(event.currentTarget.value)} onKeyDown={event => { if (event.key === "Enter" && !event.nativeEvent.isComposing) { event.preventDefault(); void save(); } }} /></div><div className="am-msg bad" hidden={error === null}>{error}</div><div className="gp-foot"><Button look="quiet" onClick={close}>Cancel</Button><Button look="primary" disabled={busy} onClick={() => { void save(); }}>Save</Button></div></>;
}

