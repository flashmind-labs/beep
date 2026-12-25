import { memo, type CSSProperties, type ReactNode } from "react";
import { shallow } from "zustand/shallow";
import { projectWindowProps, setProjectOnTop } from "../../parts/project/projectops.ts";
import { openFromMain } from "../../parts/center/nav.ts";
import { useOpensInOtherWindow } from "../../stores/project/projectwindow.ts";
import { searchOverview, type OpenWork, type OverviewCardRow, type UseSection } from "../../stores/project/overview-state.ts";
import type { Project } from "../../stores/project/projects-state.ts";
import { FindField } from "../../ui/aria-kit.tsx";
import { Icon, PROJECT_COLORS } from "../../ui/icons.tsx";
import { EmptyPanel, LineRow } from "../../ui/kit.tsx";
import { HazeArt } from "../../ui/painted-art.tsx";
import { overviewCardModel } from "./overview-card.tsx";
import { GroupSection, useFolds, useProjectSearch } from "./overview-view.tsx";

/// The desktop's Projects page: every project on a line of its own, by use. Their conversations are
/// in the sidebar and on the board.
export function ProjectsList({ sections: all, work, sync, editing }: { sections: UseSection<Project>[]; work: ReadonlyMap<string, OpenWork>; sync(name: string): string | null; editing: { id: string; draft: string } | null }) {
  const { query, search } = useProjectSearch(), { shut, fold } = useFolds();
  const searching = !!query.trim(), sections = searchOverview(all, query);

  return <>
    <HazeArt />
    <div className="pj-toolbar"><FindField label="Search projects" value={query} onChange={search}/></div>
    {searching && !sections.length && <EmptyPanel text="No projects match."/>}
    {sections.map(({ key, label, group, cards }) => <GroupSection key={key} box={null} group={group} label={label} note={String(cards.length)} empty={!cards.length} editing={group && editing?.id === group.id ? editing : null}
      folded={!searching && shut.has(key)} fold={() => fold(key)}>
      <div className="pj-lines">{cards.map(card => <ProjectRow key={card.name} model={rowModel(card, work.get(card.name), sync(card.name))}/>)}</div>
    </GroupSection>)}
  </>;
}

function rowModel(card: OverviewCardRow<Project>, work: OpenWork | undefined, sync: string | null) {
  return { ...overviewCardModel(card, sync), asks: work?.asks ?? 0, working: work?.working ?? 0, open: work?.open ?? 0 };
}

/// The project pinned or unpinned from the keyboard: its row moves to another section, which draws
/// it anew, and its button takes the focus there.
let refocus: string | null = null;

const ProjectRow = memo(function ProjectRow({ model: row }: { model: ReturnType<typeof rowModel> }) {
  const otherWindow = useOpensInOtherWindow(row.name), links = projectWindowProps(row.name);

  return <LineRow lead={<span className="pj-swatch" style={{ "--c": PROJECT_COLORS[row.index % PROJECT_COLORS.length] } as CSSProperties}/>}
    title={row.repo} textTitle={row.name} sub={null} otherWindow={otherWindow} events={{ ...links.clicks, ...links.menu }}
    onOpen={() => openFromMain({ view: "projects", arg: { project: row.name } }, row.name)}
    right={<>
      <span className="now">{nowText(row)}</span>
      <span className="at" title={[row.everywhere, row.sync].filter(Boolean).join("\n")}>{row.where}</span>
      <span className="ago">{row.ago}</span>
      <button type="button" className={`pa${row.pinned ? " on" : ""}`} title={row.pinned ? "Unpin" : "Pin to top"} aria-label={`${row.pinned ? "Unpin" : "Pin"} ${row.repo}`} ref={button => { if (button && refocus === row.name) { refocus = null; button.focus(); } }}
        onClick={event => { event.stopPropagation(); refocus = event.detail === 0 && document.activeElement === event.currentTarget ? row.name : null; void setProjectOnTop(row.name, !row.pinned); }}><Icon name="pin"/></button>
    </>}/>;
}, (before, after) => shallow(before.model, after.model));

/// The one thing to know of a project's conversations: that one waits on you, else that they work,
/// else how many are open.
function nowText({ asks, working, open }: OpenWork): ReactNode {
  if (asks) return <b className="asks">{asks === 1 ? "Asks you" : `${asks} ask you`}</b>;
  if (working) return <b className="works">{working} working</b>;

  return open ? `${open} open` : null;
}
