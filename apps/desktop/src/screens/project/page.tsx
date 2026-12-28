import { projectName } from "../../stores/project/projects-state.ts";
import { ensureMac, MACHINES } from "../../stores/machines/machine-store.ts";
import { renameProject } from "../../parts/project/rename.tsx";
import { editProjectRemotes } from "../../parts/project/remotes.tsx";
import { isMobile, onPhone } from "../../ui/platform.ts";
// project/: the Projects page and one project's page (pull requests, issues,
// runs, file sync, custom agents, the agent bar). Entry: this file's view.
// The Projects page: drawing it, and the project rows Home lists.
import { filterProjects, whereRows, forgeLinks, projectLine, REMOVE_PROJECT, type Project, type WhereRow } from "../../stores/project/projects-state.ts";
import { overviewGroups, overviewSub } from "../../stores/project/overview-state.ts";
import { openMenu, type MenuItem } from "../../ui/menu.tsx";
import { openProjectMenu } from "./syncthing.ts";
import { openProjectSkills } from "./project-skills.tsx";
import { openProjectHarnesses } from "../../parts/project/project-harnesses.tsx";
import { editorsFor, linkable, type RemoteFolder } from "../../parts/project/editors.ts";
import { ProjectEditors, RemoteEditors } from "../../parts/project/header-view.tsx";
import { type ReactNode } from "react";
import { plural } from "../../ui/format.ts";
import { NEW_WINDOW } from "../../stores/project/projectwindow.ts";
import { localProjectId } from "../../stores/project/localid.ts";
import { type CenterView, state, whereOf, homeDataChanged, projectLoaded, sessionsChanged } from "../../stores/center/state.ts";
import { openUrl, useBuildCapabilities } from "../../ui/tauri.ts";
import { boxOf, currentLocation, drawPage, drawTop, go, windowAlone } from "../../parts/center/nav.ts";
import { setProjectOnTop, openProjectWindow, removeProject } from "../../parts/project/projectops.ts";
import { projectRows, noteRecent } from "../../stores/project/projectrows.ts";
import { addProject } from "../../parts/project/addflow.ts";
import { editGroup } from "./groups.tsx";
import { disposeOverview, overviewSection, projectDetail } from "./projects.tsx";
import { NoProjects, Parts, viewPart, type PagePart } from "./page-view.tsx";
import { splitOn } from "./split.tsx";
import { openTile } from "./tiles.tsx";
import { runs, syncProjectFollow } from "../../parts/project/sections.ts";
import { terms } from "../../parts/project/stores.ts";
import { pa, projectChanged } from "../../stores/project/barstate.ts";
import { projectComp, drawProjectComp } from "../../parts/project/composer.tsx";
import { revalidate, revalidateOverview, markDue, prefetchRecentSoon, whereDue, foundSection, elsewhereSection, disposeSessionPanel } from "./loads.tsx";
import { releaseSessions } from "../../parts/project/sessionsload.ts";
import { ensureHome } from "../../parts/center/refresh.ts";
import { Icon } from "../../ui/icons.tsx";
import { Button, EmptyPanel } from "../../ui/kit.tsx";
import { openTeamJoin } from "./teamjoin.tsx";
import { WebSync } from "./web-sync.tsx";
import { readHomeSessionsIfStale } from "../center/homesessions.ts";

let focusComposer = false;

/// What the page last drew. It stays rendered while another page shows, so
/// coming back keeps its place.
let shown: { project: string; split: boolean; blank: boolean; parts: PagePart[] } | null = null;

/// A new project gets a new view, so nothing of the last one carries over.
export function ProjectsPage() {
  return shown && <Parts key={shown.project} className={`cc-view${shown.split ? " split" : ""}${shown.blank ? " blank" : ""}`} project={shown.project} parts={shown.parts} />;
}

projectChanged.follow(() => { if (currentLocation()?.view === "projects") drawProjects(); });
projectLoaded.follow(() => {
  if (currentLocation()?.view === "projects") { drawProjects(); drawTop(); }
});
// Every project's last use comes with Home's sessions.
homeDataChanged.follow(() => { if (currentLocation()?.view === "projects" && !state.picked) drawProjects(); });
sessionsChanged.follow(project => {
  if (project !== null && currentLocation()?.view === "projects" && state.picked === project) drawProjects();
});

function drawProjects() {
  const el = boxOf("projects");
  if (!el) return;
  const rows = projectRows();
  if (!state.picked) disposeSessionPanel();
  const parts: PagePart[] = [];
  let one: Project | null = null;
  pa.blank = false;

  if (!state.home) {
    parts.push(viewPart("loading", <EmptyPanel title="Loading projects…" />));
  } else if (!rows || !rows.length) {
    parts.push(viewPart("none", <NoProjects add={addProject} />));
  } else {
    const shownRows = filterProjects(rows, state.picked);
    one = state.picked && shownRows.length === 1 ? shownRows[0] : null;
    parts.push(...(one ? projectDetail(one) : overviewSection(shownRows.length ? shownRows : rows)));

    const found = foundSection(!one);
    if (found) parts.push(viewPart("found", found));
    const elsewhere = elsewhereSection(rows, !state.picked);
    if (elsewhere) parts.push(viewPart("elsewhere", elsewhere));
  }

  syncProjectFollow();

  const project = state.picked ?? "";
  watchScroll(el, project);
  shown = { project, split: !!one && splitOn(one), blank: pa.blank, parts };
  drawPage("projects");
  restoreScroll(el);

  // The bar starts coding agents in the project's checkout. A phone keeps the
  // room for the page and starts them from the + in its top bar.
  if (one && !isMobile()) {
    drawProjectComp(one.name);
    if (el.lastElementChild !== projectComp().form) el.append(projectComp().form);
    if (focusComposer && !el.hidden) {
      focusComposer = false;
      projectComp().input.focus({ preventScroll: true });
    }
  } else if (projectComp().form.parentNode === el) {
    projectComp().form.remove();
  }
}

/// Where the page's scrollers stand, by selector within the page view ("" for
/// the view itself), kept as they scroll rather than read around a draw,
/// which would lay the page out on every open. A node the draw moves scrolls
/// to 0, so one at 0 is put back; one that scrolled since, as a list keeping
/// its rows in place does, stays. Another project starts with none.
const scrolled = new Map<string, number>();
let scrolledProject: string | null = null;
const watchedBoxes = new WeakSet<HTMLElement>();
const COLUMNS = [".pj-list", ".pj-det", ".pj-scroll"];

function watchScroll(el: HTMLElement, project: string) {
  if (scrolledProject !== project) {
    scrolled.clear();
    scrolledProject = project;
  }

  if (watchedBoxes.has(el)) return;
  watchedBoxes.add(el);
  el.addEventListener("scroll", event => {
    const box = event.target, view = el.querySelector<HTMLElement>(":scope > .cc-view");
    if (!(box instanceof HTMLElement) || !view) return;
    if (box === view) scrolled.set("", box.scrollTop);
    for (const column of COLUMNS) if (box.matches(column) && view.querySelector(column) === box) scrolled.set(column, box.scrollTop);
    const id = box.matches(".pv-scroll") ? box.closest("[id]")?.id : null;
    if (id) scrolled.set(`#${CSS.escape(id)} .pv-scroll`, box.scrollTop);
  }, { capture: true, passive: true });
}

function restoreScroll(el: HTMLElement) {
  const view = el.querySelector<HTMLElement>(":scope > .cc-view");
  if (!view) return;

  for (const [selector, at] of scrolled) {
    const box = selector ? view.querySelector(selector) : view;
    if (at && box && box.scrollTop === 0) box.scrollTop = at;
  }
}

/// The folders of `where` an editor on the user's own computer can open from a browser: those
/// of machines other than the server, which runs no SSH.
function remoteFolders(where: readonly WhereRow[]): RemoteFolder[] {
  if (useBuildCapabilities.getState().app_window || isMobile()) return [];
  // Which of them is the server comes first.
  if (!MACHINES.mac) {
    void ensureMac().then(() => projectLoaded.notify(), (error: unknown) => console.warn("this computer's state:", error));
    return [];
  }

  return where.flatMap(r => !r.mac && r.folder && linkable(r.folder) ? [{ machine: r.id, name: r.name, folder: r.folder }] : []);
}

export const projectsView: CenterView<"projects"> = {
  title() {
    if (!state.picked) {
      const rows = projectRows();
      const phone = isMobile() || onPhone();
      const sub = rows?.length ? phone ? overviewSub(overviewGroups(rows, state.top, state.groups)) : plural(rows.length, "project", "projects") : "Repositories on your machines";
      // Group controls follow mesh support.
      const tools = [state.groups ? <Button key="group" look={phone ? "secondary" : "quiet"} small className="pj-tool" aria-label="New group" onClick={() => editGroup()}><span style={{ display: "contents" }}><Icon name="folder" /></span> New group</Button> : null,
        !phone ? <Button key="join" look="quiet" small className="pj-tool" aria-label="Join team" onClick={() => openTeamJoin(null)}><span style={{ display: "contents" }}><Icon name="group" /></span> Join team</Button> : null,
        <Button key="add" look={phone ? "secondary" : "primary"} small className="pj-tool fab" aria-label="Add a project" onClick={addProject}><span style={{ display: "contents" }}><Icon name="plus" /></span> Add a project</Button>];
      return { title: "Projects", sub, reactTools: tools };
    }

    const p = filterProjects(projectRows() || [], state.picked)[0];
    const tools: ReactNode[] = [];

    if (p) {
      // A phone starts agents from here; its page has no bar.
      if (isMobile()) tools.push(<Button key="new" small className="pj-tool fab" aria-label="New agent" onClick={() => go("pane", { draft: { project: p.name, machine: null } })}><span style={{ display: "contents" }}><Icon name="plus" /></span> New agent</Button>);

      // A phone's top bar has no room for them: they go in the menu.
      const forges = forgeLinks(p.url, runs.hosts(localProjectId(p.name)));
      tools.push(<WebSync key="websync" project={p.name} places={p.imported ? p.machines.map(machine => machine.id).join(" ") : null} />);

      for (const f of isMobile() ? [] : forges) {
        tools.push(<Button key={`forge:${f.url}`} small title={f.url} onClick={() => openUrl(f.url)}>{f.label}</Button>);
      }
      if (!isMobile() && p.imported && !p.url && forges.length === 0) {
        tools.push(<Button key="connect-git" small onClick={() => editProjectRemotes(p, () => { whereDue.add(p.name); revalidate(p.name); })}>Add remote</Button>);
      }

      const where = whereRows(p, whereOf(p.name) || null, MACHINES.mac?.id || null);
      const here = where.find(r => r.mac && r.folder);
      const editors = editorsFor(here?.folder, () => projectLoaded.notify());
      if (here?.folder && editors.length) tools.push(<ProjectEditors key="editors" editors={editors} folder={here.folder} />);
      const remote = remoteFolders(where);
      if (remote.length) tools.push(<RemoteEditors key="remote" folders={remote} />);
      // The rest goes in one menu, so the header keeps to a line.
      tools.push(<Button key="more" look="quiet" small title="More" aria-label="More" onClick={(event: React.MouseEvent) => {
        const project = (projectRows() || []).find(row => row.name === p.name) ?? p;
        const on = state.top.includes(project.name);
        const items: MenuItem[] = [{ label: on ? "Unpin" : "Pin", icon: "pin", on: () => setProjectOnTop(project.name, !on) }];
        if (isMobile()) items.push(...forges.map(f => ({ label: `Open on ${f.label}`, icon: "openWindow" as const, on: () => openUrl(f.url) })));
        if (!windowAlone && !onPhone()) items.push({ label: NEW_WINDOW, icon: "openWindow", on: () => openProjectWindow(project.name) });
        if (project.imported) {
          items.push({ label: "Rename", icon: "edit", on: () => renameProject(project) });
          items.push({ label: "Git remotes", icon: "branch", on: () => editProjectRemotes(project, () => { whereDue.add(project.name); revalidate(project.name); }) });
        }
        items.push(
          { kind: "separator" },
          { kind: "section", label: "Agents", items: [
            { label: "Skills", icon: "skill", chevron: true, on: () => openProjectSkills(project.name) },
            { label: "Harnesses", icon: "sliders", chevron: true, on: () => openProjectHarnesses(project.name) },
          ] },
        );
        if (project.imported) openProjectMenu(event.nativeEvent, project, items, { label: REMOVE_PROJECT, icon: "remove", warn: true, on: () => removeProject(project.name) }, () => { whereDue.add(project.name); revalidate(project.name); });
        else openMenu(event.nativeEvent, project.name, items);
      }}>⋯</Button>);
    }

    return { title: p ? projectName(p) : state.picked, sub: projectLine(p), reactTools: tools };
  },
  mount(_el, arg) {
    state.picked = arg?.project || null;
    focusComposer = !!state.picked;
    // A build's notification opens its run on the Actions tile.
    const run = arg?.run;
    pa.run = run && state.picked ? { project: state.picked, ...run } : null;

    // What the project last showed draws at once; what changed since its
    // read reads again behind it.
    if (state.picked) {
      markDue(state.picked);
      noteRecent(state.picked);
    }

    openTile(pa.run ? "actions" : arg?.tile ?? null, false);
    drawProjects();

    if (state.picked) revalidate(state.picked);
    else {
      revalidateOverview();
      if (!isMobile() && !onPhone()) readHomeSessionsIfStale();
    }

    releaseSessions(state.picked);
    ensureHome();
    prefetchRecentSoon();
  },
  unmount: () => { focusComposer = false; releaseSessions(null); disposeSessionPanel(); disposeOverview(); openTile(null, false); terms.stop(); },
};
