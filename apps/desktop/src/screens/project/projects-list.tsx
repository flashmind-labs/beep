import { useCallback, useLayoutEffect, useRef, useState, type CSSProperties, type RefObject } from "react";
import { plural } from "../../ui/format.ts";
import { projectWindowProps, setProjectOnTop } from "../../parts/project/projectops.ts";
import { go, openFromMain } from "../../parts/center/nav.ts";
import { ProjectChat } from "../../parts/session/chat-row.tsx";
import { runningKey, type RunningAgent } from "../../stores/agents/running-state.ts";
import { useOpensInOtherWindow } from "../../stores/project/projectwindow.ts";
import { searchOverview, type OverviewCardRow, type UseSection } from "../../stores/project/overview-state.ts";
import { busyFirst, type Project } from "../../stores/project/projects-state.ts";
import { FindField } from "../../ui/aria-kit.tsx";
import { Icon, PROJECT_COLORS } from "../../ui/icons.tsx";
import { EmptyPanel, WindowMark } from "../../ui/kit.tsx";
import { HazeArt } from "../../ui/painted-art.tsx";
import { overviewCardModel } from "./overview-card.tsx";
import { WebSync } from "./web-sync.tsx";
import { GroupSection, useFolds, useProjectSearch } from "./overview-view.tsx";

/// The desktop's Projects page, by use: a card for every project pinned or with open conversations, stacked
/// without gaps, then a line for each other one, the first few until the rest are asked for.
export function ProjectsList({ sections: all, chats, sync, editing }: { sections: UseSection<Project>[]; chats: ReadonlyMap<string, readonly RunningAgent[]>; sync(name: string): string | null; editing: { id: string; draft: string } | null }) {
  const { query, search } = useProjectSearch(), { shut, fold } = useFolds();
  const [whole, setWhole] = useState<ReadonlySet<string>>(new Set()), held = useRef<HeldFocus | null>(null);
  useLayoutEffect(() => { held.current = null; });
  const searching = !!query.trim(), sections = searchOverview(all, query);
  const toggleWhole = (key: string) => setWhole(before => {
    const next = new Set(before);
    if (!next.delete(key)) next.add(key);
    return next;
  });
  const boxes = (cards: readonly OverviewCardRow<Project>[]) => cards.map(card => <ProjectBox key={card.name} card={card} chats={asksFirst(chats.get(card.name) ?? [])} sync={sync(card.name)} held={held}/>);

  return <>
    <HazeArt />
    <div className="pj-toolbar"><FindField label="Search projects" value={query} onChange={search}/></div>
    {searching && !sections.length && <EmptyPanel text="No projects match."/>}
    {sections.map(({ key, label, group, cards }) => {
      const quiet = cards.filter(card => !card.pinned && !chats.get(card.name)?.length), open = cards.filter(card => !quiet.includes(card));
      const more = searching ? 0 : quiet.length - QUIET_SHOWN, listed = more > 0 && !whole.has(key) ? quiet.slice(0, QUIET_SHOWN) : quiet;

      return <GroupSection key={key} box={null} group={group} label={label} note={String(cards.length)} empty={!cards.length} editing={group && editing?.id === group.id ? editing : null}
        folded={!searching && shut.has(key)} fold={() => fold(key)}>
        {open.length > 0 && <div className="pj-boxes stacked">{boxes(open)}</div>}
        {quiet.length > 0 && <div className="pj-boxes">{boxes(listed)}</div>}
        {more > 0 && <button type="button" className="pj-more" ref={button => { if (quiet.some(card => card.name === held.current?.project && !listed.includes(card))) button?.focus(); }} aria-expanded={whole.has(key)} onClick={() => toggleWhole(key)}>{whole.has(key) ? "Show fewer" : plural(more, "more project", "more projects")}</button>}
      </GroupSection>;
    })}
  </>;
}

/// The conversations a card lists; the project's page has the rest.
const CHATS_SHOWN = 4;
/// The projects without open conversations a section lists at first.
const QUIET_SHOWN = 8;
/// One that waits on the user is never among those left out.
const asksFirst = (chats: readonly RunningAgent[]) => busyFirst(chats).sort((a, b) => Number(b.status === "asking") - Number(a.status === "asking"));

/// The button of a card's header that had the keyboard focus when the card left its grid: a pin, or a
/// first or last conversation, draws the card anew in the other one, which takes the focus back. The
/// button for the rest takes it when the card is now among those.
interface HeldFocus { project: string; button: number }

function ProjectBox({ card, chats, sync, held }: { card: OverviewCardRow<Project>; chats: readonly RunningAgent[]; sync: string | null; held: RefObject<HeldFocus | null> }) {
  const box = overviewCardModel(card, sync), { name } = box, otherWindow = useOpensInOtherWindow(name), links = projectWindowProps(name);
  const cut = box.repo.lastIndexOf("/") + 1, more = chats.length - CHATS_SHOWN, quiet = !chats.length;
  const place = <><span className="at">{box.where}</span><span className="ago">{box.ago}</span></>;
  const keepFocus = useCallback((article: HTMLElement) => {
    const buttons = [...article.querySelectorAll<HTMLElement>("header button")];
    if (held.current?.project === name) buttons[held.current.button]?.focus();

    return () => {
      const focused = document.activeElement;
      if (focused && article.contains(focused) && focused.matches(":focus-visible")) held.current = { project: name, button: Math.max(0, buttons.findIndex(button => button === focused)) };
    };
  }, [name, held]);

  return <article ref={keepFocus} className={quiet ? "pj-box quiet" : "pj-box"} style={{ "--lines": Math.min(chats.length, CHATS_SHOWN + 1) } as CSSProperties} aria-label={box.repo} {...links.menu}>
    <header>
      <span className="pj-swatch" style={{ "--c": PROJECT_COLORS[box.index % PROJECT_COLORS.length] } as CSSProperties}/>
      <button type="button" className="open" title={[name, box.everywhere, box.sync].filter(Boolean).join("\n")} aria-label={box.repo} {...links.clicks} onClick={() => openFromMain({ view: "projects", arg: { project: name } }, name)}><span>{box.repo.slice(0, cut)}</span><b>{box.repo.slice(cut)}</b>{otherWindow && <WindowMark/>}</button>
      <button type="button" className="pa" title="New conversation" aria-label={`New conversation in ${box.repo}`} onClick={() => go("pane", { draft: { project: name, machine: null } })}><Icon name="plus"/></button>
      <button type="button" className={`pa${box.pinned ? " on" : ""}`} title={box.pinned ? "Unpin" : "Pin to top"} aria-label={`${box.pinned ? "Unpin" : "Pin"} ${box.repo}`} onClick={() => void setProjectOnTop(name, !box.pinned)}><Icon name="pin"/></button>
      {quiet && <span className="meta">{place}</span>}
    </header>
    {!quiet && <div className="chats">
      {chats.slice(0, CHATS_SHOWN).map(chat => <ProjectChat key={runningKey(chat)} chat={chat} project={name}/>)}
      {more > 0 && <button type="button" className="cc-si more" aria-label={`${more} more in ${box.repo}`} onClick={() => openFromMain({ view: "projects", arg: { project: name, tile: "agents" } }, name)}>{more} more</button>}
    </div>}
    <WebSync project={name} places={box.places}/>
    {!quiet && <footer>{place}</footer>}
  </article>;
}
