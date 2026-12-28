// What a browser tab has that the app's window has not: its title, and its history, which
// Back, Forward and a swipe move through.

import { AG } from "../../stores/agents/agents-state.ts";
import { windowHistory } from "../../stores/center/window-router.ts";
import { homeDataChanged, state } from "../../stores/center/state.ts";
import { aloneProject, currentLocation, goHistory, headWanted, windowAlone } from "../../parts/center/nav.ts";
import { mainTarget } from "../../stores/project/projectwindow.ts";
import { keepPlace } from "../../web/window.ts";
import { followNotices } from "../../web/notices.ts";
import type { CenterTarget } from "../../stores/project/projectwindow.ts";
import { listen } from "../../ui/tauri.ts";
import { closeTop } from "./mobile.tsx";
import { projectRows } from "../../stores/project/projectrows.ts";
import { projectName } from "../../stores/project/projects-state.ts";

/// What shows: the session or the project, else nothing in particular.
function shown() {
  const location = currentLocation();
  if (location?.view === "pane") {
    const session = AG.draft ? null : AG.page?.session;
    if (session) return session.title || session.cwd.split(/[\\/]/).filter(Boolean).at(-1) || "";
  }

  const name = aloneProject() ?? (location?.view === "projects" && location.arg && "project" in location.arg ? location.arg.project : null);
  const row = name === null ? undefined : projectRows()?.find(row => row.name === name);
  return row ? projectName(row) : name ?? "";
}

/// How many questions wait, as the server last told: it tells a hidden page too, which
/// reads no Home.
let told: number | null = null;

/// The count on the installed app's icon.
let badged: number | null = null;

function badge(waiting: number) {
  // Only a secure context has a badge, and not every browser.
  if (waiting === badged || !("setAppBadge" in navigator)) return;
  badged = waiting;
  void (waiting ? navigator.setAppBadge(waiting) : navigator.clearAppBadge()).catch((error: unknown) => console.warn("badge:", error));
}

function title() {
  const waiting = told ?? state.home?.needs_you.length ?? 0;
  badge(waiting);
  document.title = [waiting ? `(${waiting}) ` : "", shown(), shown() ? " - " : "", "Beep"].join("");
}

/// What an entry of the browser's history says of itself: the load of the page that made it,
/// the app's entry it stands for, its place from the tab's first, and whether it only guards
/// the entry under it.
interface Mark { load: string; id: number; place: number; guard: boolean }

function markOf(value: unknown): Mark | null {
  const mark: unknown = typeof value === "object" && value !== null ? Reflect.get(value, "beep") : null;
  if (typeof mark !== "object" || mark === null) return null;
  const { load, id, place, guard } = mark as Record<string, unknown>;
  if (typeof load !== "string" || typeof id !== "number" || typeof place !== "number" || typeof guard !== "boolean") return null;
  return { load, id, place, guard };
}

/// How long the browser has to report a move the app asked of it.
const MOVE_MS = 1000;

/// Keeps one entry of the browser's history for each page of the app's, so that going back in
/// either is going back in both. Where the browser lands says which page to show: nothing is
/// counted, as a browser may report several steps as one.
function followHistory() {
  const load = crypto.randomUUID();
  /// The place of the entry the browser stands on.
  let at = markOf(window.history.state)?.place ?? 0;
  /// The place of each entry of the app's.
  const places = new Map([[windowHistory.id, at]]);
  /// Set while the app follows the browser, which then has nothing to be told.
  let following = false;
  /// The place the browser is on its way to, at the app's asking.
  let heading: number | null = null;
  let unmade: ReturnType<typeof setTimeout> | undefined;
  const settle = () => {
    heading = null;
    clearTimeout(unmade);
  };

  const mark = (guard = false) => ({ beep: { load, id: windowHistory.id, place: at, guard } });
  const push = (guard = false) => {
    // On the way back the browser is taken as there already. On the way forward the push cuts
    // off what it was heading for, from where it stands.
    if (heading !== null && heading < at) at = heading;
    settle();
    // What lies ahead goes with a push.
    for (const [id, place] of places) if (place > at) places.delete(id);
    places.set(windowHistory.id, ++at);
    window.history.pushState(mark(guard), "");
  };
  /// Asks the browser for `heading`. It says nothing of a move it cannot make: past the
  /// entries it keeps, or one a frame's own entry takes.
  const step = () => {
    if (heading !== null) window.history.go(heading - at);
  };
  const limit = () => {
    clearTimeout(unmade);
    unmade = setTimeout(settle, MOVE_MS);
  };
  /// Takes the browser to `place`. One move at a time, as WebKit drops a second.
  const moveTo = (place: number) => {
    const moving = heading !== null;
    if (!moving && place === at) return;
    heading = place;
    if (moving) return;
    limit();
    step();
  };
  window.history.replaceState(mark(), "");

  // A first page with a sheet over it has nothing under it for Back to land on. The browser
  // only honours an entry made as the user does something.
  document.addEventListener("pointerdown", () => {
    if (!windowHistory.has(false) && !markOf(window.history.state)?.guard) push(true);
  }, true);

  windowHistory.history.subscribe(({ action }) => {
    if (following) return;
    if (action.type === "PUSH") push();
    if (action.type !== "BACK" && action.type !== "FORWARD") return;
    const place = places.get(windowHistory.id);
    // A page whose entry the browser dropped gets one again.
    if (place === undefined) push();
    else moveTo(place);
  });

  /// Landings are answered one after another, as closing what is on top takes frames.
  let turn = Promise.resolve();
  /// The landings not yet answered, and the Backs among them that closed something: each of
  /// those is one page less to go.
  let unanswered = 0, spent = 0;

  function landedOn(landed: Mark) {
    if (heading !== null) {
      if (landed.load !== load) return;
      // Only a landing nearer the goal gives the move more time: a swing back and forth ends.
      if (Math.abs(heading - landed.place) < Math.abs(heading - at)) limit();
      at = landed.place;
      if (at === heading) settle();
      else step();
      return;
    }

    // The entry of the page that shows: a move of the app's that landed after its time was up.
    if (!unanswered && landed.load === load && landed.place === places.get(windowHistory.id)) {
      at = landed.place;
      return;
    }

    const from = at;
    at = landed.place;
    // From before a reload, whose pages the app no longer holds: past it, out of the tab.
    if (landed.load !== load) {
      if (landed.place < from) window.history.back();
      else moveTo(from);
      return;
    }

    unanswered++;
    turn = turn.then(() => answer(landed, from)).catch(e => console.warn("history:", e));
  }

  async function answer(landed: Mark, from: number) {
    const back = landed.place < from;
    const closed = back && windowHistory.offset(landed.id) !== null && await closeTop();
    unanswered--;
    if (closed) spent++;
    else follow(landed.id, from, back);

    // What closed took a Back: the browser returns to where the app then stands.
    if (unanswered || !spent) return;
    spent = 0;
    moveTo(places.get(windowHistory.id) ?? from);
  }

  /// Shows the app's entry `id`, which the browser landed on.
  function follow(id: number, from: number, back: boolean) {
    const offset = windowHistory.offset(id);
    // From a page the app dropped, as when a sent draft takes the draft's place, the browser
    // returns.
    if (offset === null) return moveTo(from);
    // Under the guard there is nothing of the app's left.
    if (offset === 0) return void (back && window.history.back());
    const steps = offset + spent;
    following = true;

    try {
      for (let left = Math.abs(steps); left && goHistory(steps > 0); left--);
    } finally {
      following = false;
    }
  }

  window.addEventListener("popstate", event => {
    const landed = markOf(event.state);
    if (landed) landedOn(landed);
  });
}

export function followTab(openNotified: (target: CenterTarget) => unknown) {
  // The styles of what only a browser tab shows go by this.
  document.documentElement.toggleAttribute("data-tab", true);
  followHistory();
  window.addEventListener("pagehide", () => {
    const page = currentLocation();
    if (!page) return;

    const target = mainTarget(page);
    // A tab of one project has no Home: asked for it, it would open another tab.
    keepPlace(windowAlone, windowAlone && target === "home" ? null : target);
  });
  headWanted.follow(title);
  homeDataChanged.follow(title);
  void listen<number>("web-waiting", ({ payload }) => {
    told = payload;
    title();
  });
  followNotices(openNotified);
}
