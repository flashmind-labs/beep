import { useLayoutEffect, useMemo, useRef, useState, type ReactNode, type Ref } from "react";
import { projectChanged } from "../../stores/project/barstate.ts";
import { HazeArt } from "../../ui/painted-art.tsx";
import { plural } from "../../ui/format.ts";
import { Dropdown } from "../../ui/dropdown.tsx";
import { FindField, Segmented } from "../../ui/aria-kit.tsx";
import { Icon } from "../../ui/icons.tsx";
import { projectWindowProps, setProjectOnTop } from "../../parts/project/projectops.ts";
import { openFromMain } from "../../parts/center/nav.ts";
import { parseFolded, type Project, type ProjectGroup } from "../../stores/project/projects-state.ts";
import { PROJECT_FILTERS, PROJECT_SORTS, searchOverview, type ProjectFilter, type ProjectSort, type OverviewGroup } from "../../stores/project/overview-state.ts";
import { OverviewCardView, overviewCardModel } from "./overview-card.tsx";
import { editGroup, groupMenu, removeGroup, renameGroup, startRename } from "./groups.tsx";
import { state } from "../../stores/center/state.ts";
import { getItem, onStorageChange, setItem } from "../../ui/storage.ts";
import { Button, IconButton, NO_AUTO, useLazyCount } from "../../ui/kit.tsx";

type Group = OverviewGroup<Project>;
/// What the search field holds, kept while the user is on other pages.
let kept = "";

/// The groups folded on this page, kept between launches.
const FOLDED_KEY = "beep.overviewFolded";
let folded = parseFolded(getItem(FOLDED_KEY));
onStorageChange(key => { if (key === null || key === FOLDED_KEY) folded = parseFolded(getItem(FOLDED_KEY)); });
const groupKey = (group: Group) => group.group ? `group:${group.group.id}` : `org:${group.org ?? ""}`;
const openProjectCard = (name: string) => openFromMain({ view: "projects", arg: { project: name } }, name);

/// The search field's text, kept while the user is on other pages.
export function useProjectSearch() {
  const [query, setQuery] = useState(kept);

  return { query, search: (text: string) => { kept = text; setQuery(text); } };
}

/// The folded groups, and what folds or opens one.
export function useFolds() {
  const [shut, setShut] = useState(folded);
  const fold = (key: string) => {
    const next = new Set(shut);
    if (!next.delete(key)) next.add(key);
    folded = next;
    setShut(next);
    setItem(FOLDED_KEY, JSON.stringify([...next]));
  };

  return { shut, fold };
}

/// A phone's Projects page. `active` is the projects with open sessions and what each session does, over every project's card.
export function ProjectsOverview({ groups: all, active, sync, editing, add, sort, changeSort, filter, changeFilter }: { sort: ProjectSort; changeSort(sort: ProjectSort): void; filter: ProjectFilter; changeFilter(filter: ProjectFilter): void; groups: Group[]; active: ReactNode; sync(name: string): string | null; editing: { id: string; draft: string } | null; add(): void }) {
  const { query, search } = useProjectSearch(), { shut, fold } = useFolds();
  const groups = useMemo(() => searchOverview(all, query), [all, query]);
  const { count, height, end, first } = useLazyCount<HTMLElement>(groups.length, () => typeof IntersectionObserver === "undefined" ? groups.length : 1, 1);
  // A search or Today filter shows every match, folded or not.
  const searching = !!query.trim();
  const filtered = searching || filter === "today";
  const empty = !groups.length && (searching || (filter === "today" && !active));

  return <>
    <HazeArt />
    <div className="pj-toolbar">
      <FindField label="Search projects" value={query} onChange={search}/>
      <div className="pj-tools">
        <Segmented label="Filter projects" options={PROJECT_FILTERS} value={filter} onChange={changeFilter}/>
        <Dropdown label="Sort projects" options={PROJECT_SORTS} value={sort} onChange={changeSort} icon={<Icon name="sort"/>}/>
      </div>
    </div>
    {!searching && active}
    {empty && <div className="cc-panel cc-empty pj-none"><span>{searching ? "No projects match." : "No projects active today."}</span>{filter === "today" && <Button look="quiet" small onClick={() => changeFilter("all")}>Show all</Button>}</div>}
    {groups.slice(0, count).map((group, index) => <GroupSection box={index === 0 ? first : null} key={groupKey(group)} group={group.group} label={group.group?.name ?? (group.org ? `${group.org}/` : "Other folders")} note={plural(group.cards.length, "repo", "repos")} empty={!group.cards.length} editing={group.group && editing?.id === group.group.id ? editing : null} folded={!filtered && shut.has(groupKey(group))} fold={() => fold(groupKey(group))}>
      <div className="pj-grid">{group.cards.map(c => <OverviewCardView key={c.name} model={overviewCardModel(c, sync(c.name))} open={openProjectCard} pin={setProjectOnTop} windowProps={projectWindowProps(c.name)} />)}</div>
    </GroupSection>)}
    {count < groups.length && <div ref={end} style={{ flex: "none", gridColumn: "1 / -1", height: height ? `${(groups.length - count) * height}px` : undefined }}/>}
    <div className="cc-panel cc-row pj-add" style={{ flex: "none" }}><span className="t"><b>Add a project</b><span>A folder or a repository to clone.</span></span><Button onClick={add}>Add</Button></div>
  </>;
}

/// A heading that folds the projects under it. One of the user's groups also takes its actions and,
/// while `editing`, its new name.
export function GroupSection({ box, group: g, label, note, empty, editing, folded, fold, children }: { box: Ref<HTMLElement>; group: ProjectGroup | null; label: string; note: string; empty: boolean; editing: { id: string; draft: string } | null; folded: boolean; fold(): void; children: ReactNode }) {
  const input = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    if (!editing || !input.current || document.activeElement === input.current) return;
    const field = input.current;
    const frame = requestAnimationFrame(() => { if (field.isConnected && document.activeElement !== field) { field.focus(); field.setSelectionRange(field.value.length, field.value.length); } });
    return () => cancelAnimationFrame(frame);
  }, [editing]);
  const finish = (save: boolean) => {
    if (!g || !editing || state.renaming !== editing) return;
    if (save) void renameGroup(g, input.current?.value ?? editing.draft);
    else { state.renaming = null; projectChanged.notify(); }
  };
  const icon = g ? <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round"><path d="M3 6.5A1.5 1.5 0 014.5 5H10l2 2.5h7.5A1.5 1.5 0 0121 9v9.5a1.5 1.5 0 01-1.5 1.5h-15A1.5 1.5 0 013 18.5z" /></svg> : null;
  const name = <button type="button" className="pj-fold" aria-expanded={!folded} onClick={fold}><span className={`twist${folded ? "" : " open"}`}><Icon name="twist" /></span>{icon}<span className="nm" title={label}>{label}</span><small>{note}</small></button>;
  return <section className="pj-org" style={{ flex: "none" }} ref={box}><h3 className={g ? "gp" : undefined} onContextMenu={g && !editing ? e => groupMenu(e.nativeEvent, g) : undefined}>
    {g && editing ? <>{icon}<input ref={input} defaultValue={editing.draft} {...NO_AUTO} aria-label="Group name" onChange={e => { editing.draft = e.currentTarget.value; }} onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); finish(true); } else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); finish(false); } }} /><span className="gp-acts"><Button look="primary" onClick={() => finish(true)}>Save</Button><Button look="quiet" onClick={() => finish(false)}>Cancel</Button></span></>
      : g ? <>{name}<span className="gp-paths" title="Matched on every machine">{g.paths.map(p => p.startsWith("/") ? p : `~/${p}`).join(", ")}</span><span className="gp-acts"><IconButton icon="edit" label="Rename" look="quiet" onClick={() => startRename(g)} /><IconButton icon="folder" label="Folders…" look="quiet" onClick={() => editGroup(g)} /><Button look="quiet" danger onClick={() => removeGroup(g)}>Remove</Button></span></>
      : name}
  </h3>{folded ? null : !empty || !g ? children : <span className="gp-none">No projects in these folders yet.</span>}</section>;
}
