// Shared command-center building blocks. Each one draws the exact markup the
// views wrote by hand (`cc-sec`, `cc-panel cc-empty`, `cc-line`, `chip`,
// `dspin`), so a view can switch to it without a visible change.
import { Children, cloneElement, createContext, isValidElement, lazy, Suspense, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type ButtonHTMLAttributes, type HTMLAttributes, type KeyboardEvent, type ReactNode, type Ref, type RefObject, type SyntheticEvent } from "react";
import parse from "html-react-parser";
import { copy } from "./clipboard.ts";
import { Icon, type IconName } from "./icons.tsx";
import type { DropdownProps } from "./dropdown.tsx";
import { spoken } from "./format.ts";
import { isMobile } from "./platform.ts";

const LoadedDropdown = lazy(() => import("./dropdown.tsx").then(({ Dropdown }) => ({ default: Dropdown<string> })));

/// `Dropdown`, loaded on first draw, so modules that only import a view stay free of the menu library.
export function Picker<K extends string>({ onChange, ...props }: DropdownProps<K>) {
  const choose = (id: string) => {
    const option = props.options.find(option => option.id === id);
    if (option) onChange(option.id);
  };

  return <Suspense fallback={null}><LoadedDropdown {...props} onChange={choose} /></Suspense>;
}

/// Sanitized HTML as React elements keyed by place, so a block that stays keeps its
/// element: the reader's selection, and a diagram drawn next to it, survive an update.
export function useHtml(html: string) {
  return useMemo(() => {
    const nodes = parse(html);
    return (Array.isArray(nodes) ? nodes : [nodes]).map((node, i) => isValidElement(node) ? cloneElement(node, { key: i }) : node);
  }, [html]);
}

/// Truncate a long owner separately so the repository stays readable.
export function ProjectLabel({ name, color }: { name: string; color: string | null }) {
  const split = name.endsWith("/") ? 0 : name.lastIndexOf("/") + 1;
  return <>
    {color && <span className="cc-pdot" style={{ background: color }}/>}
    <span className="pj-active-name">{split > 0 && <span>{name.slice(0, split)}</span>}<b>{name.slice(split)}</b></span>
  </>;
}

/// A project's rows under its name in `ProjectColumns`: `size` is how many it holds unfolded,
/// `note` a chip beside its name, `error` a line under it, folded or not, `visit` its button and `links` the window gestures of its name.
export interface ProjectGroup {
  key: string; name: string; title: string; color: string | null; count: number; size: number; note: string | null; error: string | null;
  open: boolean; toggle(): void; links: ButtonProps | null; visit: ReactNode; rows: ReactNode;
}

/// Groups of rows by project, in two columns where they fit.
export function ProjectColumns({ groups }: { groups: ProjectGroup[] }) {
  // Balance by unfolded height, again only once a group comes or goes, so folding or a
  // refresh never moves a group across the page and closes what is open in it.
  const listed = groups.map(group => group.key).sort().join("\n");
  const right = useMemo(() => {
    const keys = new Set<string>(), heights = [0, 0];
    for (const { key, size } of groups) {
      const column = heights[0] <= heights[1] ? 0 : 1;
      heights[column] += size + 1;
      if (column) keys.add(key);
    }
    return keys;
  }, [listed]);

  const columns: ReactNode[][] = [[], []];
  groups.forEach(({ key, name, title, color, count, note, error, open, toggle, links, visit, rows }, order) => {
    columns[right.has(key) ? 1 : 0].push(<section className="pj-active" key={key} style={{ order }}>
      <h4>
        <Button look="plain" className="pj-fold" aria-expanded={open} aria-label={spoken(name, note)} title={title} {...links} onClick={toggle}>
          <span className={open ? "twist open" : "twist"}><Icon name="chev"/></span>
          <ProjectLabel name={name} color={color}/>
          {note && <span className="chip wait">{note}</span>}
          <small>{count}</small>
        </Button>
        {visit}
      </h4>
      {error && <div className="pl-bad">{error}</div>}
      {open && rows}
    </section>);
  });

  return <div className="bd-projects">
    <div>{columns[0]}</div>
    {columns[1].length > 0 && <div>{columns[1]}</div>}
  </div>;
}

/// A section: its head (title, count, then `action`) over a panel of `children`.
export function Section({ id, title, count = 0, action, children }: { id?: string; title: ReactNode; count?: number | string; action?: ReactNode; children: ReactNode }) {
  return <div id={id}><SectionHead title={title} count={count}>{action}</SectionHead><div className="cc-panel">{children}</div></div>;
}

/// A section's head alone: its title and count, then notes or buttons.
export function SectionHead({ title, count = 0, children }: { title: ReactNode; count?: number | string; children?: ReactNode }) {
  return <div className="cc-sec"><h4>{title}{!!count && <span className="n">{count}</span>}</h4>{children}</div>;
}

/// The title row of a sheet, with the key that closes it. `children` go inside the title.
export function SheetHead({ title, children }: { title: ReactNode; children?: ReactNode }) {
  return <div className="am-head"><b>{title}{children}</b><kbd>esc</kbd></div>;
}

/// Grey bars while a list loads, one per width in percent.
export function SkeletonRows({ widths }: { widths: readonly number[] }) {
  return <div className="dskel-rows">{widths.map(width => <div className="dskel" key={width} style={{ width: `${width}%` }} />)}</div>;
}

/// Says in `data-fade` which ends of a strip that scrolls sideways hide more, for its stylesheet.
export function markFade(strip: HTMLElement) {
  const left = strip.scrollLeft > 1;
  const right = strip.scrollLeft + strip.clientWidth < strip.scrollWidth - 1;
  const fade = left && right ? "both" : left ? "left" : right ? "right" : null;
  if (fade) strip.dataset.fade = fade;
  else delete strip.dataset.fade;
}

/// Keeps `markFade` right as the strip's `content` or width changes; its `onScroll` calls it too.
export function useEdgeFade(ref: RefObject<HTMLElement | null>, content: unknown) {
  useLayoutEffect(() => {
    if (ref.current) markFade(ref.current);
  }, [content]);

  useLayoutEffect(() => {
    const strip = ref.current;
    if (!strip || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => markFade(strip));
    observer.observe(strip);
    return () => observer.disconnect();
  }, []);
}

const onResize = (changed: () => void) => {
  window.addEventListener("resize", changed);
  return () => window.removeEventListener("resize", changed);
};

/// Whether the phone layout applies, for markup that differs there. A window resize can change it.
export function useMobileLayout() {
  return useSyncExternalStore(onResize, isMobile);
}

/// Marks a row, card or button that opens in an already-open project window.
export function WindowMark() {
  return <i className="cc-win-ic" title="Opens in its window" aria-hidden="true"><Icon name="openWindow" size={12} /></i>;
}

/// One row of a section: `lead` (a harness or icon), a title over one muted
/// line, then `right`. A click anywhere opens it. `current` marks the row in hand.
export function LineRow({ lead, title, sub, mark, right, onOpen, onContext, dim = false, current = false, otherWindow = false, rowTitle, textTitle, dataKey, events }: {
  lead: ReactNode; title: string; sub: ReactNode; /** Shown after the title. */ mark?: ReactNode; right?: ReactNode; onOpen(): void; onContext?(event: MouseEvent): void;
  events?: Pick<HTMLAttributes<HTMLDivElement>, "onClickCapture" | "onAuxClick" | "onMouseEnter" | "onMouseLeave" | "onContextMenu" | "draggable" | "onDragStart">;
  dim?: boolean; current?: boolean; otherWindow?: boolean; rowTitle?: string; textTitle?: string; dataKey?: string;
}) {
  return <div data-key={dataKey} className={`cc-row cc-line${lead ? "" : " bare"}`} aria-current={current || undefined} title={rowTitle} style={dim ? { opacity: .55 } : undefined} onClick={onOpen} onContextMenu={onContext ? event => onContext(event.nativeEvent) : undefined} {...events}>
    {lead}<button type="button" className="t" title={textTitle ?? title}>{otherWindow ? <em className="cc-win-t"><b>{title}{mark}</b><WindowMark /></em> : <b>{title}{mark}</b>}<span>{sub}</span></button><span className="r">{right}</span>
  </div>;
}

/// The fold a list keeps its ended rows under, closed until opened.
export function EndedFold({ count, open, onToggle }: { count: number; open: boolean; onToggle(): void }) {
  return <button type="button" className="dagfold" aria-expanded={open} onClick={onToggle}><span className="chev" aria-hidden>{open ? "▾" : "▸"}</span>Ended<span className="n">{count}</span></button>;
}

/// A panel with nothing to list: `title` in bold, then `text` (red when it is
/// an `error`), after a spinner while it `spin`s.
export function EmptyPanel({ title = null, text = null, error = false, spin = false }: { title?: ReactNode; text?: ReactNode; error?: boolean; spin?: boolean }) {
  return <div className="cc-panel cc-empty">{spin && <Spinner />}{title !== null && <b>{title}</b>}{text !== null && <span className={error ? "cc-err" : undefined}>{text}</span>}</div>;
}

/// A status chip: `kind` colors it (`run`, `wait`, `bad`, `done`, ...), with
/// a running dot first while it `spin`s.
export function Chip({ kind, text, spin = false, title }: { kind: string; text: ReactNode; spin?: boolean; title?: string }) {
  return <span className={kind ? `chip ${kind}` : "chip"} title={title}>{spin && <Spinner dot />}{text}</span>;
}

/// A chip that toggles a choice on and off, with `icon` before its label.
export function ChipToggle({ label, selected, onToggle, icon = null }: { label: string; selected: boolean; onToggle(): void; icon?: IconName | null }) {
  return <button type="button" className="dbtn dchip" aria-pressed={selected} onClick={onToggle}>{icon && <Icon name={icon} size={11} />}{label}</button>;
}

/// Turns off browser and macOS autofill, autocorrect, auto-capitalization and spellcheck.
export const NO_AUTO = { autoComplete: "off", autoCorrect: "off", autoCapitalize: "off", spellCheck: false } as const;

/// How much a button stands out. A dialog or form has one `primary`, its main action;
/// `secondary` is bordered, `quiet` is text until hovered, `plain` keeps a view's own style.
export type ButtonLook = "primary" | "secondary" | "quiet" | "plain";
const LOOK_CLASS: Record<ButtonLook, string> = { primary: " pri", secondary: "", quiet: " quiet", plain: "" };

type ButtonProps = Omit<ButtonHTMLAttributes<HTMLButtonElement>, "type"> & {
  look?: ButtonLook; danger?: boolean; small?: boolean; type?: "button" | "submit"; ref?: Ref<HTMLButtonElement>;
};

/// The app's button (`dbtn`). `danger` colors it for an action that removes or stops
/// something; `className` adds a view's own layout class.
export function Button({ look = "secondary", danger = false, small = false, type = "button", className, ...rest }: ButtonProps) {
  const name = `${look === "plain" ? "" : "dbtn"}${LOOK_CLASS[look]}${danger ? " warn" : ""}${small ? " small" : ""}${className ? ` ${className}` : ""}`;
  return <button type={type} className={name.trim()} {...rest} />;
}

/// A button that shows only `icon`. `label` says what it does, in its tooltip and to a
/// screen reader; `title` replaces the tooltip when there is more to say. While `busy`
/// it spins.
export function IconButton({ icon, label, busy = false, title = label, className, ...rest }: Omit<ButtonProps, "children" | "aria-label"> & { icon: IconName; label: string; busy?: boolean }) {
  return <Button className={`ibtn${className ? ` ${className}` : ""}`} aria-label={label} title={title} {...rest}>{busy ? <Spinner /> : <Icon name={icon} size={14} />}</Button>;
}

/// Keeps a click or key on a control from reaching the row around it.
const contain = (event: SyntheticEvent) => event.stopPropagation();

/// The app's checkbox (`dcheck`). `mixed` draws the half-checked state for a
/// choice only partly made. `contained` keeps clicks from the row it sits in.
export function Checkbox({ checked, change, mixed = false, disabled = false, label, tabIndex, contained = false }: {
  checked: boolean; change(checked: boolean): void; mixed?: boolean; disabled?: boolean; label?: string; tabIndex?: number; contained?: boolean;
}) {
  const box = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => { if (box.current) box.current.indeterminate = mixed; }, [mixed]);
  return <input ref={box} type="checkbox" className="dcheck" checked={checked} disabled={disabled} aria-label={label} tabIndex={tabIndex}
    onClick={contained ? contain : undefined} onKeyDown={contained ? contain : undefined} onChange={event => change(event.currentTarget.checked)} />;
}

/// The app's on/off switch (`dswitch`). `contained` keeps clicks and keys from the row it sits in.
export function Switch({ on, flip, label, disabled = false, id, contained = false, title, className }: {
  on: boolean; flip(): void; label: string; disabled?: boolean; id?: string; contained?: boolean; title?: string; className?: string;
}) {
  return <button type="button" className={className ? `dswitch ${className}` : "dswitch"} role="switch" id={id} aria-checked={on} aria-label={label} disabled={disabled} title={title}
    onClick={event => { if (contained) contain(event); flip(); }} onKeyDown={contained ? contain : undefined} />;
}

/// A small status chip on a settings row (`dgchip`); `kind` colors it, such as `ready`, `warn` or `err`.
export function GitChip({ children, title = null, kind }: { children: ReactNode; title?: string | null; kind?: string }) {
  return <span className={`dgchip${kind ? ` ${kind}` : ""}`} title={title ?? undefined}>{children}</span>;
}

/// A row of a settings page: its label and help on the left (`flag` after the label), the control
/// on the right.
export function SettingField({ label, help, flag, children }: { label: string; help: string; flag?: ReactNode; children: ReactNode }) {
  return <div className="hv-f"><span><b>{label}</b>{flag}<small>{help}</small></span>{children}</div>;
}

/// The thin bar along the top of a message field while something it waits on copies, such as an
/// upload or a move, filled to `pct`.
export function ProgressBar({ pct, label }: { pct: number; label: string }) {
  const clamped = Math.max(0, Math.min(100, pct));
  return <div className="agupbar" role="progressbar" aria-label={label} aria-valuenow={pct} title={`${label}: ${pct}%`}><span style={{ transform: `scaleX(${clamped / 100})` }} /></div>;
}

/// A progress indicator: the 4x4 Neural Spark dot-matrix (`dspin`, or with `dot`
/// the smaller `drun` for background work). A `label` makes it an image screen
/// readers announce.
export function Spinner({ dot = false, className, label, title }: { dot?: boolean; className?: string; label?: string; title?: string }) {
  return <span className={`${dot ? "drun" : "dspin"}${className ? ` ${className}` : ""}`} role={label ? "img" : undefined} aria-label={label} title={title}><DotMatrix size="sm" /></span>;
}

interface MatrixCell { key: number; x: number; y: number; cls: string }

/// Builds a static grid of rounded dot-matrix cells along two braided spark paths.
/// The enclosing composited layer pulses smoothly on the GPU so SVG cells never
/// trigger main-thread style resolution or software repaints.
function buildMatrix(grid: number, paths: readonly (readonly (readonly [number, number])[])[], offset: number): readonly MatrixCell[] {
  const stepOf = new Map<number, number>();
  paths.forEach((path, pathIndex) => {
    path.forEach(([x, y], step) => {
      const idx = y * grid + x;
      if (!stepOf.has(idx)) stepOf.set(idx, ((step + pathIndex * offset) % path.length) / path.length);
    });
  });

  const cells: MatrixCell[] = [];
  for (let y = 0; y < grid; y++) {
    for (let x = 0; x < grid; x++) {
      const idx = y * grid + x;
      const direct = stepOf.get(idx);
      if (direct !== undefined) {
        const lit = direct < 0.28;
        cells.push({ key: idx, x: x * 4, y: y * 4, cls: lit ? "lit" : "mid" });
        continue;
      }

      let near: number | undefined;
      for (const [dx, dy] of [[1, 0], [-1, 0], [0, 1], [0, -1]] as const) {
        const nx = x + dx, ny = y + dy;
        if (nx >= 0 && nx < grid && ny >= 0 && ny < grid) {
          const hit = stepOf.get(ny * grid + nx);
          if (hit !== undefined && (near === undefined || hit < near)) near = hit;
        }
      }
      if (near !== undefined) {
        const phase = (near + 0.04) % 1;
        cells.push({ key: idx, x: x * 4, y: y * 4, cls: phase < 0.25 ? "mid" : "off" });
      } else {
        cells.push({ key: idx, x: x * 4, y: y * 4, cls: "off" });
      }
    }
  }
  return cells;
}

// Two counter-weaving spark walks on a 7x7 grid (for inline live activity).
const MATRIX_7 = buildMatrix(7, [
  [[1, 1], [1, 2], [2, 2], [2, 3], [3, 3], [3, 4], [4, 4], [4, 5], [5, 4], [5, 3], [4, 2], [3, 1]],
  [[5, 1], [4, 1], [3, 2], [2, 3], [1, 4], [1, 5], [2, 5], [3, 5], [4, 4], [5, 3], [5, 2], [4, 2]],
], 5);

// Compact braided spark walk on a 4x4 grid (for Spinners).
const MATRIX_4 = buildMatrix(4, [
  [[0, 1], [1, 1], [1, 2], [2, 2], [2, 1], [3, 1], [2, 0], [1, 0]],
  [[3, 2], [2, 2], [2, 3], [1, 3], [1, 2], [0, 2], [1, 1], [2, 1]],
], 4);

/// Inline Neural Spark dot-matrix: `md` (7x7) for live thinking/activity lines,
/// or `sm` (4x4) inside `Spinner`. Pure SVG with GPU-composited opacity pulse
/// so hidden/unfocused windows and Reduce Motion stop it with no timers.
export function DotMatrix({ size = "md" }: { size?: "sm" | "md" }) {
  const cells = size === "sm" ? MATRIX_4 : MATRIX_7;
  const box = size === "sm" ? "0 0 15 15" : "0 0 27 27";
  return <svg className={`dmx ${size}`} viewBox={box} aria-hidden="true">
    {cells.map(cell => <rect key={cell.key} x={cell.x} y={cell.y} width="3" height="3" rx="0.9" className={cell.cls} />)}
  </svg>;
}

/// Enter or Space on a focusable row that is not itself a button runs `run`,
/// as a click on it would. Keys from controls inside the row pass by.
export function onRowKey(run: () => void) {
  return (event: KeyboardEvent<HTMLElement>) => {
    if (event.target !== event.currentTarget || (event.key !== "Enter" && event.key !== " ")) return;
    event.preventDefault();
    run();
  };
}

/// How many of `total` rows to draw: `initial` first, then `step` more each time `end`, a marker
/// after the last drawn row, comes within 800px of its scroll area. `first` wraps the drawn rows;
/// once `rowOf` finds the first row in it, `height` is one row's measured height, for sizing the
/// marker as the rows not drawn yet.
export function useLazyCount<F extends HTMLElement>(total: number, initial: number | (() => number), step: number, rowOf: (first: F) => Element | null = first => first) {
  const [count, setCount] = useState(initial), [height, setHeight] = useState(0), end = useRef<HTMLDivElement>(null), first = useRef<F>(null);
  useEffect(() => {
    const el = end.current;
    if (!el || typeof IntersectionObserver === "undefined") { if (typeof IntersectionObserver === "undefined") setCount(total); return; }
    let root: Element | null = el.parentElement;
    while (root && !/(auto|scroll)/.test(getComputedStyle(root).overflowY)) root = root.parentElement;
    const observer = new IntersectionObserver(entries => {
      const row = !height && first.current ? rowOf(first.current) : null;
      if (row) { const measured = (el.getBoundingClientRect().top - row.getBoundingClientRect().top) / Math.min(count, total); if (measured > 0) setHeight(measured); }
      if (entries.some(entry => entry.isIntersecting)) setCount(value => Math.min(total, value + step));
    }, { root, rootMargin: "800px 0px" });
    observer.observe(el);
    return () => observer.disconnect();
  }, [count, height, total]);
  return { count, height, end, first };
}

/// A button that copies `text` and reads "Copied" for a moment, then `label` again.
/// With `icon` it shows the copy icon, then a check.
export function CopyButton({ text, label = "Copy", look = "secondary", small = false, icon = false, id, className }: { text: string; label?: ReactNode; look?: ButtonLook; small?: boolean; icon?: boolean; id?: string; className?: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1200);
    return () => clearTimeout(timer);
  }, [copied]);

  const onClick = () => { void copy(text).then(() => setCopied(true), error => console.warn("copying:", error)); };
  if (icon) return <Button look={look} small={small} id={id} className={className} aria-label={copied ? "Copied" : "Copy"} title={copied ? "Copied" : "Copy"} onClick={onClick}><Icon name={copied ? "check" : "copy"} /></Button>;

  return <Button look={look} small={small} id={id} className={className} onClick={onClick}>{copied ? "Copied" : label}</Button>;
}

/// Where the section titles of a page make themselves known, so Settings can list them.
export const SectionRegistry = createContext<((heading: HTMLElement) => () => void) | null>(null);

export function SectionTitle({ children }: { children: ReactNode }) {
  const register = useContext(SectionRegistry);
  const heading = useRef<HTMLDivElement>(null);
  useEffect(() => heading.current && register ? register(heading.current) : undefined, [register, children]);
  return <div ref={heading} className="dset-h">{children}</div>;
}

/// A run of settings rows in one card, under its title when it has one. Falsy children are dropped, and a group with no rows draws no heading.
export function Group({ title = null, children }: { title?: ReactNode; children: ReactNode }) {
  const rows = Children.toArray(children);
  if (rows.length === 0) return null;
  return <>
    {title && <SectionTitle>{title}</SectionTitle>}
    <div className="dset-group">{rows}</div>
  </>;
}

/// The lines its checkout changed, green and red, as its last turn left them.
export function LineCounts({ changes }: { changes: { additions: number; deletions: number } | null | undefined }) {
  if (!changes?.additions && !changes?.deletions) return null;
  return <span className="rail-diff" title="Lines added and removed in its checkout">
    {!!changes.additions && <i className="dv-plus">+{changes.additions}</i>}
    {!!changes.deletions && <i className="dv-minus">-{changes.deletions}</i>}
  </span>;
}

/// A running row's second line: what it does, else the first line of its last reply, with
/// its emphasis and code as notifications show them.
export function workLine(session: { doing: string | null; reply_html?: string | null }) {
  if (session.doing) return session.doing;
  return session.reply_html ? <i className="rail-reply nt-md" dangerouslySetInnerHTML={{ __html: session.reply_html }} /> : "";
}
