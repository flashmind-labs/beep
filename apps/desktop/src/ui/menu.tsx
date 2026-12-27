// Right-click menus in the window, and the sheet that asks before a step
// that cannot be undone, such as removing a machine.
import { focusBack, openSheet } from "./parts.tsx";
import { flushSync } from "react-dom";
import { createDocumentScope } from "./document-root.tsx";
import { ConfirmView, MenuBox, RenameView, type MenuPlace } from "./menu-views.tsx";
import type { IconName } from "./icons.tsx";

/// A line that does something; `warn` reads it in red. Untagged, as most
/// menus hold only these.
export interface MenuAction {
  kind?: "action";
  label: string;
  icon?: IconName;
  /// Right-aligned mono hint, such as a keyboard shortcut or item count.
  detail?: string;
  /// Right-aligned mono value tag, such as the active sync engine.
  tag?: string;
  /// Draws a trailing chevron for items that open a sheet or submenu.
  chevron?: boolean;
  /// Indents a dependent row under the toggle above it.
  sub?: boolean;
  warn?: boolean;
  disabled?: boolean;
  on: () => void;
}

/// A line that switches a setting, shown with an inline switch.
interface MenuToggle {
  kind: "toggle";
  label: string;
  icon?: IconName;
  checked: boolean;
  on: () => void;
}

/// Lines under a small label.
interface MenuSection {
  kind: "section";
  label: string;
  items: readonly MenuLine[];
}

/// A rule between groups of lines.
interface MenuSeparator { kind: "separator" }

export type MenuLine = MenuAction | MenuToggle;
export type MenuItem = MenuLine | MenuSection | MenuSeparator;

/// The lines of `items` in order, as the menu numbers them for choosing.
function menuLines(items: readonly MenuItem[]): MenuLine[] {
  return items.flatMap(item => {
    switch (item.kind) {
      case "section": return item.items;
      case "separator": return [];
      default: return [item];
    }
  });
}

let open: { close: () => void; escape: () => void; by: HTMLElement | null } | null = null;

/// Opens a menu titled `title` where `e` was clicked, in place of the system's. The
/// returned function swaps in a fuller list while the menu is still open.
export function openMenu(
  e: { clientX: number; clientY: number; preventDefault?: () => void; stopPropagation?: () => void },
  title: string,
  items: readonly MenuItem[],
  subtitle?: string,
) {
  e.preventDefault?.();
  e.stopPropagation?.();
  return showMenu({ x: e.clientX, y: e.clientY }, title, items, subtitle);
}

/// Opens a menu above the button `by`, or closes the one it opened.
export function openMenuBy(by: HTMLElement, title: string, items: readonly MenuItem[]) {
  if (open?.by === by) open.escape();
  else showMenu(by, title, items);
}

function showMenu(at: MenuPlace, title: string, items: readonly MenuItem[], subtitle?: string) {
  closeMenu();
  const back = document.activeElement;
  const owner = createDocumentScope<"menu">();
  let current = items;
  let MenuView: typeof import("./context-menu-view.tsx").ContextMenu | null = null;
  const mine = {
    by: at instanceof HTMLElement ? at : null,
    close: () => { owner.dispose(); if (open === mine) open = null; },
    escape: () => { mine.close(); focusBack(back); },
  };
  const choose = (index: number) => {
    const item = menuLines(current)[index];
    if (item) { mine.close(); item.on(); }
  };
  const draw = () => {
    const View = MenuView;
    owner.set([{ slot: "menu", host: document.body, content: <MenuBox at={at} close={mine.close} escape={mine.escape}>{View ? <View title={title} subtitle={subtitle} items={current} choose={choose} /> : null}</MenuBox> }]);
  };

  draw();
  open = mine;
  void import("./context-menu-view.tsx").then(({ ContextMenu }) => {
    if (open !== mine) return;
    MenuView = ContextMenu;
    draw();
  });
  return (list: readonly MenuItem[]) => {
    if (open !== mine) return;
    current = list;
    draw();
  };
}

export function closeMenu() {
  open?.close();
}

/// What a tick found out: the note it shows, what it lists under it, and, when what it lists
/// goes with the action, what the button says then and what `run` is given for it.
export interface TickFound {
  note: string;
  lines: readonly string[];
  action: string | null;
  confirm: string | null;
  /// Whether what was ticked may be done.
  allows: boolean;
  /// A last line, under the list.
  after: string | null;
}

/// What the confirm sheet says and does.
export interface ConfirmOptions {
  title: string;
  /// What happens, then what to know after.
  text: string;
  note?: string;
  /// The button that does it, such as "Remove".
  action: string;
  /// Allow dismissal while the operation continues in the background.
  dismissWhileBusy?: boolean;
  /// An unticked box under the text, with `note` in place of the sheet's
  /// note while it is ticked.
  tick?: {
    label: string;
    note: string;
    /// Looks, on ticking, at what the tick would do; the button waits for it. It looks
    /// again after a failed `run`.
    check?: {
      busy: string;
      /// What the button says when it could not look.
      failed: string;
      run(): Promise<TickFound>;
    };
  };
  /// Does it, told whether the box is ticked; a failure shows in the sheet,
  /// which stays open to try again. With the box ticked, text it gives back
  /// stays shown in the sheet until it is closed.
  run: (ticked: boolean, found: TickFound | null) => Promise<unknown>;
  /// Told what came of a `run` whose sheet was closed before it ended.
  closed?: (text: string, bad: boolean) => void;
}

/// Asks before `options.run`: Esc or Cancel closes the sheet, the action
/// button runs it and closes the sheet once it worked.
export function confirmSheet(options: ConfirmOptions) {
  closeMenu();
  let busy = false;
  const allowed = () => !busy || options.dismissWhileBusy === true;
  const { close: shut, render } = openSheet(options.title, "am-sheet", {
    canClose: allowed,
    onKey: event => {
      if (event.key === "Escape") { event.preventDefault(); close(); }
      event.stopImmediatePropagation();
      return true;
    },
  });
  const close = () => { if (allowed()) shut(); };
  flushSync(() => render(<ConfirmView options={options} close={close} pending={value => { busy = value; }} />));
}

export interface RenameOptions { title: string; value: string; run(text: string): Promise<unknown> }

/// Saves a renamed value while keeping the draft available after a failure.
export function renameSheet(options: RenameOptions) {
  closeMenu();
  let busy = false;
  const { close: shut, render } = openSheet(options.title, "am-sheet", { canClose: () => !busy });
  const close = () => { if (!busy) shut(); };
  flushSync(() => render(<RenameView options={options} close={close} pending={value => { busy = value; }} />));
}
