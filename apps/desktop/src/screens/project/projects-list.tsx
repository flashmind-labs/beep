import type { CSSProperties } from "react";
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
import { HazeArt, ProjectScene } from "../../ui/painted-art.tsx";
import { overviewCardModel } from "./overview-card.tsx";
import { WebSync } from "./web-sync.tsx";
import { GroupSection, useFolds, useProjectSearch } from "./overview-view.tsx";

/// The desktop's Projects page: a card for every project, by use, with its open conversations as rows.
export function ProjectsList({ sections: all, chats, sync, editing }: { sections: UseSection<Project>[]; chats: ReadonlyMap<string, readonly RunningAgent[]>; sync(name: string): string | null; editing: { id: string; draft: string } | null }) {
  const { query, search } = useProjectSearch(), { shut, fold } = useFolds();
  const searching = !!query.trim(), sections = searchOverview(all, query);

  return <>
    <HazeArt />
    <div className="pj-toolbar"><FindField label="Search projects" value={query} onChange={search} glass/></div>
    {searching && !sections.length && <EmptyPanel text="No projects match."/>}
    {sections.map(({ key, label, group, cards }) => <GroupSection key={key} box={null} group={group} label={label} note={String(cards.length)} empty={!cards.length} editing={group && editing?.id === group.id ? editing : null}
      folded={!searching && shut.has(key)} fold={() => fold(key)}>
      <div className="pj-boxes">{cards.map(card => <ProjectBox key={card.name} card={card} chats={asksFirst(chats.get(card.name) ?? [])} sync={sync(card.name)}/>)}</div>
    </GroupSection>)}
  </>;
}

/// The conversations a card lists; the project's page has the rest.
const CHATS_SHOWN = 4;
/// One that waits on the user is never among those left out.
const asksFirst = (chats: readonly RunningAgent[]) => busyFirst(chats).sort((a, b) => Number(b.status === "asking") - Number(a.status === "asking"));

/// The project pinned or unpinned from the keyboard: its card moves to another section, which draws
/// it anew, and its button takes the focus there.
let refocus: string | null = null;

function ProjectBox({ card, chats, sync }: { card: OverviewCardRow<Project>; chats: readonly RunningAgent[]; sync: string | null }) {
  const box = overviewCardModel(card, sync), { name } = box, otherWindow = useOpensInOtherWindow(name), links = projectWindowProps(name);
  const cut = box.repo.lastIndexOf("/") + 1, more = chats.length - CHATS_SHOWN;

  return <article className="pj-box" aria-label={box.repo} {...links.menu}>
    <ProjectScene project={name}/>
    <header>
      <span className="pj-swatch" style={{ "--c": PROJECT_COLORS[box.index % PROJECT_COLORS.length] } as CSSProperties}/>
      <div className="id">
        <button type="button" className="open" title={[name, box.everywhere, box.sync].filter(Boolean).join("\n")} aria-label={box.repo} {...links.clicks} onClick={() => openFromMain({ view: "projects", arg: { project: name } }, name)}><span>{box.repo.slice(0, cut)}</span><b>{box.repo.slice(cut)}</b>{otherWindow && <WindowMark/>}</button>
        <small>{[box.where, box.ago].filter(Boolean).join(", ")}</small>
      </div>
      <button type="button" className="pa" title="New conversation" aria-label={`New conversation in ${box.repo}`} onClick={() => go("pane", { draft: { project: name, machine: null } })}><Icon name="plus"/></button>
      <button type="button" className={`pa${box.pinned ? " on" : ""}`} title={box.pinned ? "Unpin" : "Pin to top"} aria-label={`${box.pinned ? "Unpin" : "Pin"} ${box.repo}`} ref={button => { if (button && refocus === name) { refocus = null; button.focus(); } }}
        onClick={event => { refocus = event.detail === 0 && document.activeElement === event.currentTarget ? name : null; void setProjectOnTop(name, !box.pinned); }}><Icon name="pin"/></button>
    </header>
    {chats.length > 0 && <div className="chats">
      {chats.slice(0, CHATS_SHOWN).map(chat => <ProjectChat key={runningKey(chat)} chat={chat} project={name}/>)}
      {more > 0 && <button type="button" className="cc-si more" aria-label={`${more} more in ${box.repo}`} onClick={() => openFromMain({ view: "projects", arg: { project: name, tile: "agents" } }, name)}>{more} more</button>}
    </div>}
    <WebSync project={name} places={box.places}/>
  </article>;
}
