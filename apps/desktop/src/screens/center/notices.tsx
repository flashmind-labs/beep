import { useRef, type KeyboardEvent, type MouseEventHandler } from "react";
import { projectWindowProps } from "../../parts/project/projectops.ts";
import { placeWindowParts } from "../../parts/center/window-root.tsx";
import { windowHost } from "../../parts/center/window-shell.tsx";
import { state, type ProjectsArg } from "../../stores/center/state.ts";
import { mainTarget, useOpensInOtherWindow, type CenterTarget, type ProjectWindowProps } from "../../stores/project/projectwindow.ts";
import { formatAgo, reason } from "../../ui/format.ts";
import { HarnessIcon, Icon } from "../../ui/icons.tsx";
import { Button, WindowMark, onRowKey } from "../../ui/kit.tsx";
import { invoke, listen } from "../../ui/tauri.ts";
import { commandKey, WINDOWS } from "../../ui/platform.ts";
import { asks, badge, bellLabel, conflictProject, copies, copyLine, doneLabel, find, fromNote, markRead, noteAgent, noteProject, opens, skillName, subLine, unreadCount, unreadIds, without, type Held, type Note } from "../../stores/center/notices-state.ts";
import { go, openScreen } from "../../parts/center/nav.ts";
import { placeOf } from "../../stores/agents/place.ts";
import { sessions } from "../../stores/agents/sessions.ts";
import { chatOf } from "../../stores/agents/threads-state.ts";

interface NoticesProps {
  windowProps?(project: string): ProjectWindowProps;
  chatOf(item: Note): string | null;
  items: Note[]; open: boolean; shown: Note | null; answering: ReadonlySet<string>; failed: ReadonlyMap<string, string>; keeping: ReadonlyMap<string, { hash: string; was: string }>;
  toggle(): void; back(): void; dismiss(ids: string[]): void; openItem(item: Note): void; answer(item: Note, allow: boolean): void; keep(item: Note, held: Held): void;
}
const BELL = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 15V10a6 6 0 0 1 12 0v5l2 2H4zM10 20h4"/></svg>';

function NoticesView(p: NoticesProps) {
  const count = badge(p.items), shown = p.shown;
  return <><button type="button" className="nt-bell" title="Notifications (⌘B)" aria-label={bellLabel(p.items)} aria-expanded={p.open} onClick={p.toggle}><span style={{ display: "contents" }} dangerouslySetInnerHTML={{ __html: BELL }} />{count && <span className="nt-n">{count}</span>}</button>{p.open && (shown ? <Skill key={shown.id} item={shown} p={p} /> : <List p={p} />)}</>;
}
function List({ p }: { p: NoticesProps }) {
  const unread = unreadCount(p.items), list = useRef<HTMLDivElement>(null);
  const keys = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey) return;
    const id = e.target instanceof HTMLElement ? e.target.closest<HTMLElement>(".nt-row")?.dataset.id : null;
    if (id && !e.shiftKey && e.key.toLowerCase() === "x") { e.preventDefault(); p.dismiss([id]); return; }
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const rows = [...list.current?.children ?? []].filter(row => row instanceof HTMLElement && row.classList.contains("nt-row"));
    if (!rows.length || !(e.target instanceof Element)) return;
    e.preventDefault(); e.stopPropagation();
    const at = e.target.closest(".nt-row"), index = at ? rows.indexOf(at) : -1;
    const next = index < 0 ? (e.key === "ArrowDown" ? 0 : rows.length - 1) : (index + (e.key === "ArrowDown" ? 1 : -1) + rows.length) % rows.length;
    const row = rows[next];
    if (row instanceof HTMLElement) row.focus();
  };
  return <div className="nt-pop" tabIndex={-1} onKeyDown={keys}><div className="nt-h"><b>Notifications</b>{!!unread && <span>{unread} unread</span>}{!!p.items.length && <Button look="quiet" small onClick={() => p.dismiss(p.items.map(i => i.id))}>Clear</Button>}</div><div className="nt-list" ref={list}>{p.items.length ? p.items.map(i => <Row key={i.id} item={i} p={p} />) : <div className="nt-empty">No notifications</div>}</div></div>;
}
function handoffProject(i: Note): string | null {
  const to = opens(i);
  if (to === "conflict") return conflictProject(i);
  if (i.target && typeof i.target === "object" && "projects" in i.target) return i.target.projects.project ?? null;
  if (to === "session" && i.target && typeof i.target === "object" && "agent" in i.target) {
    return noteProject(i, sessions, state.home?.projects ?? [], r => placeOf(r)?.main);
  }
  return null;
}

function Row({ item: i, p }: { item: Note; p: NoticesProps }) {
  const over = p.keeping.has(i.id) && !i.done ? "Keeping" : doneLabel(i), why = p.failed.get(i.id), agent = noteAgent(i);
  const project = opens(i) === "conflict" ? conflictProject(i) : opens(i) === "project" && i.target && typeof i.target === "object" && "projects" in i.target ? i.target.projects.project ?? null : null;
  const otherWindow = useOpensInOtherWindow(handoffProject(i));
  const props = project ? p.windowProps?.(project) ?? null : null;
  const openWindow: MouseEventHandler = event => {
    if (event.target instanceof Element && event.target.closest("button")) return;
    props?.clicks.onClickCapture(event);
  };
  return <div {...props?.clicks} {...props?.menu} onClickCapture={openWindow} onAuxClick={openWindow} className={`nt-row${i.read ? "" : " unread"}${i.done ? " done" : ""}`} tabIndex={0} data-id={i.id} role="button" onClick={() => p.openItem(i)} onKeyDown={onRowKey(() => p.openItem(i))}><span className="nt-dot" />{agent ? <HarnessIcon agent={agent} className="dmag-ic" /> : <span />}<span className="nt-t">{otherWindow ? <em className="cc-win-t"><b>{i.title}</b><WindowMark /></em> : <b>{i.title}</b>}{i.html ? <span className="nt-md" dangerouslySetInnerHTML={{ __html: i.html }} /> : i.text && <span>{i.text.split("\n").join(", ")}</span>}<span>{subLine(i, formatAgo(i.at, "since"), p.chatOf(i))}{over && <i className="nt-done">{over}</i>}</span>{asks(i) && <span className="nt-acts"><Button look="primary" small disabled={p.answering.has(i.id)} onClick={e => { e.stopPropagation(); p.answer(i, true); }}>Allow</Button><Button small disabled={p.answering.has(i.id)} onClick={e => { e.stopPropagation(); p.answer(i, false); }}>Deny</Button>{why && <span className="nt-err">{why}</span>}</span>}</span><Button look="quiet" aria-label="Dismiss" title="Dismiss (X)" onClick={e => { e.stopPropagation(); p.dismiss([i.id]); }}><Icon name="close" /></Button></div>;
}
function Skill({ item: i, p }: { item: Note; p: NoticesProps }) {
  const pending = p.keeping.get(i.id), why = p.failed.get(i.id);
  return <div className="nt-pop"><div className="nt-h"><Button look="quiet" small onClick={p.back}>Notifications</Button><span>{subLine(i, formatAgo(i.at, "since"), p.chatOf(i))}</span><Button small onClick={() => p.dismiss([i.id])}>Dismiss</Button></div><div className="nt-list nt-note"><b>{i.title}</b>{copies(i).map((c, index) => <div className="nt-copy" key={index}><span><span>{c.machine}{c.folder && <i>{c.folder}</i>}</span>{c.held && <small>{copyLine(c)}</small>}</span><span className="nt-acts">{c.here && <Button look="quiet" small onClick={() => void invoke("skill_reveal", { folder: c.folder, name: skillName(i) }).catch(e => console.warn("showing a skill:", e))}>Show in Finder</Button>}{c.held && !i.done && <Button look={c.newest ? "primary" : "secondary"} small disabled={!!pending} onClick={() => { if (c.held) p.keep(i, c.held); }}>{pending?.hash === c.held.hash ? "Keeping" : "Keep this one"}</Button>}</span></div>)}{why && <span className="nt-err">{why}</span>}<p className="nt-hint">{i.held?.length ? "Keep one copy and it replaces the others on every machine and in every agent's folder." : "Beep changes neither copy. Make them the same, or delete one, and this row settles."}</p></div></div>;
}

/// Opens the pane. Set by `mountNotices`.
let show: () => void = () => {};

/// A notification's click: the pane opened.
export function showNotices() {
  show();
}

/// Draws the header's bell and keeps it current.
export function mountNotices() {
  const host = windowHost("bell");
  let notes: Note[] = [];
  let open = false;
  let opened: string | null = null;
  let returnFocus: HTMLElement | null = null;
  /// Asks being answered, and why an answer failed, by id.
  const answering = new Set<string>();
  const failed = new Map<string, string>();
  /// Skill conflicts with a copy being kept, by id: the copy's hash and the note as it was.
  const keeping = new Map<string, { hash: string; was: string }>();
  /// What a note says, read or not.
  const told = (i: Note | null) => JSON.stringify(i && { ...i, read: true });

  const setNotes = (next: Note[]) => {
    notes = next.map(fromNote).sort((a, b) => b.at - a.at);
    // A conflict being kept waits until the node tells it again.
    for (const [id, k] of keeping) if (told(find(notes, id)) !== k.was) keeping.delete(id);
    // A skill conflict that is gone shows the list.
    if (opened && !find(notes, opened)) opened = null;
    draw();
  };

  const focusList = (id?: string | null) => {
    const rows = [...host.querySelectorAll<HTMLElement>(".nt-row")];
    (rows.find(r => r.dataset.id === id) ?? rows[0] ?? host.querySelector<HTMLElement>(".nt-pop"))?.focus();
  };

  const backToList = () => {
    const id = opened;
    opened = null;
    draw();
    focusList(id);
  };

  const toggle = (to: boolean, keyboard = false) => {
    if (to && !open) returnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    open = to;
    if (!to) opened = null;
    draw();
    // Opening the pane reads what it shows; the rows keep their dots until it closes.
    if (to) read(unreadIds(notes), false);

    if (keyboard) {
      if (to) focusList();
      else (returnFocus?.isConnected ? returnFocus : host.querySelector<HTMLElement>(".nt-bell"))?.focus();
    }
  };

  const draw = () => {
    const active = document.activeElement;
    const inPop = active instanceof HTMLElement && host.contains(active) && !!active.closest(".nt-pop");
    const focused = inPop ? active.closest<HTMLElement>(".nt-row") : null;
    const index = focused ? [...host.querySelectorAll(".nt-row")].indexOf(focused) : -1;
    const action = focused ? [...focused.querySelectorAll("button")].indexOf(active as HTMLButtonElement) : -1;
    const shown = opened ? find(notes, opened) : null;
    placeWindowParts({ notices: <NoticesView
      windowProps={projectWindowProps} chatOf={threadChat} items={notes} open={open} shown={shown} answering={answering} failed={failed} keeping={keeping} toggle={() => toggle(!open)} back={backToList}
      dismiss={dismiss} openItem={openItem} answer={answer} keep={keepCopy}
    /> });
    if (focused && !focused.isConnected && open) {
      const rows = [...host.querySelectorAll<HTMLElement>(".nt-row")];
      const row = rows.find(r => r.dataset.id === focused.dataset.id) ?? rows[Math.min(index, rows.length - 1)];
      const control = row?.querySelectorAll("button")[action];
      (control && !control.disabled ? control : row ?? host.querySelector<HTMLElement>(".nt-pop button") ?? host.querySelector<HTMLElement>(".nt-pop"))?.focus();
    } else if (inPop && open && !shown && active === host.querySelector(".nt-pop")) focusList();
  };

  /// Marks `list` read, here and where it is kept.
  const read = (list: string[], redraw = true) => {
    const fresh = list.filter(id => find(notes, id)?.read === false);
    if (!fresh.length) return;
    notes = markRead(notes, fresh);
    if (redraw) draw();
    invoke("notes_read", { ids: fresh }).catch(e => console.warn("reading notifications:", e));
  };

  const dismiss = (list: string[]) => {
    if (!list.length) return;
    notes = without(notes, list);
    if (opened && list.includes(opened)) opened = null;
    draw();
    invoke("notes_dismiss", { ids: list }).catch(e => {
      console.warn("dismissing notifications:", e);
      void loadNotes();
    });
  };

  /// Hands `target` to `project`'s window when one is open; otherwise opens it here.
  const openInProjectOrHere = (project: string | null, target: CenterTarget, here: () => void) => {
    void invoke<boolean>("center_open_other", { project, target })
      .catch(() => false)
      .then(opened => { if (!opened) here(); });
  };

  /// A row's click: a skill conflict opens in the pane, the rest open what they are about.
  const openItem = (i: Note) => {
    const to = opens(i);
    read([i.id], false);

    if (to === "skill") {
      opened = i.id;
      draw();
      return;
    }

    if (!to) return;
    if (i.kind === "run") dismiss([i.id]);
    toggle(false);
    if (i.target && typeof i.target === "object" && "link" in i.target) {
      invoke("open_url", { url: i.target.link }).catch(e => console.warn("opening a link:", e));
    } else if (i.target && typeof i.target === "object" && "projects" in i.target) {
      const { projects } = i.target;
      if (projects.project) openInProjectOrHere(projects.project, { projects }, () => { go("projects", projects); });
      else go("projects", projects);
    } else if (to === "session") {
      const paneTarget = i.target && typeof i.target === "object" && ("link" in i.target || "projects" in i.target) ? null : i.target;
      if (paneTarget && typeof paneTarget === "object" && "agent" in paneTarget) {
        const row = sessions.find(s => s.machine_id === paneTarget.agent.machine_id && s.id === paneTarget.agent.id);
        const place = row?.place ?? paneTarget.agent.place ?? placeOf(paneTarget.agent);
        const agent = { ...(row ?? paneTarget.agent), ...(place ? { place } : {}), ...(paneTarget.agent.reviewer ? { reviewer: true } : {}) };
        const project = noteProject(i, sessions, state.home?.projects ?? [], r => placeOf(r)?.main);
        openInProjectOrHere(project, mainTarget({ view: "pane", arg: { agent } }), () => { go("pane", paneTarget); });
      } else {
        go("pane", paneTarget);
      }
    } else if (to === "conflict") openConflict(conflictProject(i));
    else openScreen({ screen: "settings", section: "machines" });
  };

  /// A sync conflict opens its project's Machines section, or the projects when the note names none.
  const openConflict = (project: string | null) => {
    const projects: ProjectsArg = { project, tile: project ? "machines" : null };
    if (project) openInProjectOrHere(project, { projects }, () => { go("projects", projects); });
    else go("projects", projects);
  };

  const answer = (i: Note, allow: boolean) => {
    answering.add(i.id);
    failed.delete(i.id);
    draw();
    invoke("notes_answer", { id: i.id, allow })
      .catch(e => failed.set(i.id, String(e)))
      .finally(() => { answering.delete(i.id); draw(); });
  };

  /// Asks the machine holding `held` to keep it; the row waits until the conflict is told again.
  const keepCopy = (i: Note, held: Held) => {
    keeping.set(i.id, { hash: held.hash, was: told(i) });
    failed.delete(i.id);
    draw();
    invoke("skill_keep", { machine: held.machine, name: skillName(i), hash: held.hash }).catch(e => {
      keeping.delete(i.id);
      failed.set(i.id, reason(e));
      draw();
    });
  };

  show = () => {
    const already = open;
    open = true;
    opened = null;
    draw();
    if (!already) read(unreadIds(notes), false);
  };

  const loadNotes = async () => {
    try {
      setNotes(await invoke<Note[]>("notes_list"));
    } catch (e) {
      console.warn("reading notifications:", e);
    }
  };

  document.addEventListener("click", e => { if (open && !e.composedPath().includes(host)) toggle(false); });
  document.addEventListener("keydown", e => {
    if (!e.defaultPrevented && commandKey(e) && !(WINDOWS ? e.metaKey : e.ctrlKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "b" &&
        !(e.target instanceof Element && e.target.closest("[contenteditable]:not([contenteditable=false]), .tm-term"))) {
      e.preventDefault();
      toggle(!open, true);
      return;
    }

    if (!open || e.key !== "Escape") return;
    e.preventDefault();
    // Esc goes back to the list first, then closes the pane.
    if (opened) backToList(); else toggle(false, true);
  });
  listen<Note[]>("notes", e => setNotes(e.payload));
  draw();
  void loadNotes();
}

/// The title of the chat whose thread `note` is about, null for a chat's own note or any other.
function threadChat(note: Note): string | null {
  const target = note.target && typeof note.target === "object" && "agent" in note.target ? note.target.agent : null;
  const row = target && sessions.find(one => one.machine_id === target.machine_id && one.id === target.id);
  const chat = row ? chatOf(sessions, row) : null;
  return chat && chat !== row ? chat.title || "Assistant" : null;
}
