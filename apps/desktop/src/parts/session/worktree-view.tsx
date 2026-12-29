import { useLayoutEffect, useRef, useState } from "react";
import { Icon } from "../../ui/icons.tsx";
import { Checkbox, NO_AUTO } from "../../ui/kit.tsx";

interface Item { path: string; title: string; name: string; sub: string; visible: boolean }
export interface WorktreeMenuModel {
  /// The session it belongs to (`agentKey`).
  key: string;
  label: string; items: Item[]; shown: string; follow: boolean; open: boolean; search: string;
  /// Every worktree of the repository is listed, not only the session's.
  all: boolean;
  pick(path: string | null): void; searchChanged(value: string): void; showAll(all: boolean): void; toggle(): void;
}

/// The worktree Files and Changes show: under the message field, or in a dock's head where no strip shows.
/// Under the field it opens `upward`, kept inside the conversation, which clips it.
export function WorktreeMenu({ upward = false, ...p }: WorktreeMenuModel & { upward?: boolean }) {
  const menu = useRef<HTMLDivElement>(null);
  const [fit, setFit] = useState<{ left: number; maxHeight: number } | null>(null);
  useLayoutEffect(() => {
    const el = menu.current, around = el?.closest(".agconv")?.getBoundingClientRect(), anchor = el?.parentElement?.getBoundingClientRect();
    if (!upward || !el || !around || !anchor) return;
    const gap = 8;
    setFit({ left: Math.min(0, around.right - gap - el.offsetWidth - anchor.left), maxHeight: Math.min(560, anchor.top - around.top - 2 * gap) });
  }, [upward, p.open]);

  return <>
    <button className="agpbtn agwt" aria-haspopup="menu" aria-expanded={p.open} title="The worktree Files and Changes show" onClick={p.toggle}><code>{p.label}</code><Icon name="caretDown" size={10} /></button>
    {p.open && <div ref={menu} className="agwtm" role="menu" style={upward && fit ? fit : undefined}>
      <button role="menuitemcheckbox" aria-checked={p.follow} data-wt="follow" onClick={() => p.pick(null)}><b>Follow the agent</b></button>
      <hr />
      <div className="agwt-find">
        <input type="search" className="agwt-search" autoFocus {...NO_AUTO} aria-label="Search worktrees" placeholder="Search worktrees" value={p.search} onInput={e => p.searchChanged(e.currentTarget.value)} onChange={() => {}} />
        <label className="agwt-all"><Checkbox checked={p.all} change={p.showAll} />Show all</label>
      </div>
      {p.items.map(item => <button key={item.path} hidden={!item.visible} role="menuitemradio" aria-checked={item.path === p.shown} data-wt={item.path} title={item.title} onClick={() => p.pick(item.path)}><code>{item.name}</code><small>{item.sub}</small></button>)}
      <small className="agwt-empty" hidden={p.items.some(item => item.visible)}>No matching worktrees</small>
    </div>}
  </>;
}
