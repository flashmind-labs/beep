// The app's window and timing commands, as a browser tab answers them. A project or a chat opened in a
// window of its own is a tab of its own, which its address after `#` names. A reload keeps the page
// the tab showed, told the same way.

import type { Alone, CenterTarget } from "../stores/project/projectwindow.ts";
import { placeHeld, holdPlace } from "./kept.ts";

const OPEN = "#open=";

/// What an address says after `#` to open `args`.
const addressed = (args: unknown) => `${OPEN}${encodeURIComponent(JSON.stringify(args))}`;

/// Keeps what shows, as the tab's page is left.
export function keepPlace(alone: Alone | null, target: CenterTarget | null) {
  holdPlace(addressed({ alone, target }));
}

/// What the tab opens on: the page it showed before a reload, else what its address names.
export function tabHash(): string {
  const [load] = performance.getEntriesByType("navigation");

  return (load && "type" in load && load.type === "reload" ? placeHeld() : null) ?? location.hash;
}

/// The views with nothing to say about them.
const VIEWS = ["home", "settings", "instructions", "providers", "terminals", "timeline", "machines"] as const;

const field = (value: unknown, key: string): unknown => typeof value === "object" && value !== null ? Reflect.get(value, key) : undefined;

/// A name of at most `most` characters, on one line.
function text(value: unknown, most: number): string | null {
  return typeof value === "string" && value.length > 0 && value.length <= most && !/\p{Cc}/u.test(value) ? value : null;
}

/// A short word, as an agent or a tile is named.
const word = (value: unknown) => typeof value === "string" && /^[a-z0-9_-]{1,32}$/i.test(value) ? value : null;

/// A tile of the project page: a word, or a word and the item it shows, such as `pr:12`.
function tileName(value: unknown) {
  const name = text(value, 1024);
  return name !== null && /^[a-z]{1,32}(:.+)?$/.test(name) ? name : null;
}

function aloneFrom(value: unknown): Alone | null {
  const project = field(value, "kind") === "project" ? text(field(value, "project"), 512) : null;
  return project === null ? null : { kind: "project", project };
}

/// Which session, and nothing about it: its title, folder and status are what the app knows of
/// it, never what an address says.
function agentFrom(value: unknown): CenterTarget | null {
  const machine_id = text(field(value, "machine_id"), 256), id = text(field(value, "id"), 256), agent = word(field(value, "agent"));
  if (machine_id === null || id === null || agent === null) return null;
  return { agent: {
    kind: "agent", machine_id, machine_name: "", id, agent, title: null, cwd: "", status: "idle", doing: null,
    started_at: 0, last_activity: 0, external: false, ...(field(value, "reviewer") === true ? { reviewer: true } : {}),
  } };
}

function projectsFrom(value: unknown): CenterTarget | null {
  if (typeof value !== "object" || value === null) return null;
  const named = field(value, "project") ?? null, tiled = field(value, "tile") ?? null, ran = field(value, "run") ?? null;
  const project = text(named, 512), tile = tileName(tiled);
  const id = field(ran, "id"), host = text(field(ran, "host"), 253);
  const run = typeof id === "number" && Number.isSafeInteger(id) && id >= 0 && host !== null ? { id, host } : null;
  if (named !== null && project === null || tiled !== null && tile === null || ran !== null && run === null) return null;
  return { projects: { project, tile, run } };
}

/// The view an address names, built anew from what the app allows of it: anyone can write a
/// link, so nothing else of it reaches the app.
export function targetFrom(value: unknown): CenterTarget | null {
  const view = VIEWS.find(view => view === value);
  if (view) return view;
  if (typeof value !== "object" || value === null || Object.keys(value).length !== 1) return null;
  if ("agent" in value) return agentFrom(value.agent);
  return "projects" in value ? projectsFrom(value.projects) : null;
}

/// What a tab was opened on, from its address: the project it shows alone, and where in it.
function opened(hash: string) {
  let value: unknown = null;

  try {
    if (hash.startsWith(OPEN)) value = JSON.parse(decodeURIComponent(hash.slice(OPEN.length)));
  } catch { /* not an address the app made */ }

  return { alone: aloneFrom(field(value, "alone")), target: targetFrom(field(value, "target")) };
}

/// Answers the window commands of the page at `hash`, opening tabs with `open`; undefined for
/// any other command.
export function windowCommands(hash: string, open: (url: string) => void) {
  const { alone, target } = opened(hash);
  let pending = target;
  const tab = (args: unknown) => open(`/${addressed(args)}`);

  return (name: string, args: Record<string, unknown> = {}): Promise<unknown> | undefined => {
    switch (name) {
      case "center_window_alone": return Promise.resolve(alone);
      case "center_open_windows": return Promise.resolve([]);
      case "center_open_other": return Promise.resolve(false);
      // The browser closes and dresses its own tabs, and keeps no frame for the next load.
      case "center_close_window": return Promise.reject("The browser closes its tabs.");
      case "center_window_material":
      case "keep_home_frame":
      // Nothing of a tab's launch or drawing is timed, or traced.
      case "startup_stages":
      case "desktop_ui_metrics": return Promise.resolve(null);
      case "desktop_trace_enabled": return Promise.resolve(false);
      case "center_pending": {
        const now = pending;
        pending = null;
        return Promise.resolve(now);
      }
      case "center_open_window":
        tab({ alone: args.alone, target: args.target });
        return Promise.resolve(null);
      case "center_open":
        tab({ target: args.target });
        return Promise.resolve(null);
      default: return undefined;
    }
  };
}
