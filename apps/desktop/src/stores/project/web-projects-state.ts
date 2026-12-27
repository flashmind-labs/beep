// The web version adds the projects other devices sync on its own: what it added, what waits
// and why, as it pushes it. Only a build with `auto_projects` is asked.
import { createStore } from "zustand/vanilla";
import { buildCapabilities, invoke, listen } from "../../ui/tauri.ts";

const WAITING = ["needs_folder", "low_space", "sync_off", "failed", "no_device", "not_syncing"] as const;

/// Why a project is not on this device, or its files are not.
export interface WebWaiting {
  state: typeof WAITING[number];
  /// The machines that hold it back, or why the add did not finish.
  detail: string;
}

export interface WebProjects {
  automatic: boolean;
  adding: string | null;
  waiting: ReadonlyMap<string, WebWaiting>;
}

interface WebProjectsState {
  /// Null until the backend answered, and on a build without it.
  projects: WebProjects | null;
  /// Why the backend did not answer.
  error: string;
  /// Why the last Sync here of a project failed.
  failures: ReadonlyMap<string, string>;
  /// A change of the switch is under way.
  busy: boolean;
}

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);
const isWaiting = (value: unknown): value is WebWaiting["state"] => WAITING.some(state => state === value);

export function parseWebProjects(value: unknown): WebProjects | null {
  if (!isRecord(value) || typeof value.automatic !== "boolean" || !isRecord(value.waiting)) return null;
  if (value.adding !== null && typeof value.adding !== "string") return null;
  const waiting = new Map<string, WebWaiting>();

  for (const [project, why] of Object.entries(value.waiting)) {
    if (!isRecord(why) || !isWaiting(why.state)) continue;
    waiting.set(project, { state: why.state, detail: typeof why.detail === "string" ? why.detail : "" });
  }

  return { automatic: value.automatic, adding: value.adding, waiting };
}

export const webProjects = createStore<WebProjectsState>()(() => ({ projects: null, error: "", failures: new Map(), busy: false }));

let reads = 0;
async function read() {
  const at = ++reads;

  try {
    const projects = parseWebProjects(await invoke("web_projects"));
    if (at === reads) webProjects.setState({ projects, error: "" });
  } catch (error) {
    if (at === reads) webProjects.setState({ projects: null, error: String(error) });
  }
}

let started: Promise<void> | null = null;

/// Reads the state and follows its changes, once, on a build that adds on its own.
export function followWebProjects() {
  started ??= (async () => {
    if (!(await buildCapabilities()).auto_projects) return;

    await listen("web-projects-changed", () => { void read(); });
    await read();
  })().catch(error => { console.warn("following the added projects:", error); });

  return started;
}

export async function setAutomatic(automatic: boolean) {
  webProjects.setState({ busy: true });

  try {
    await invoke("web_projects_set", { automatic });
    await read();
  } catch (error) {
    webProjects.setState({ error: String(error) });
  } finally {
    webProjects.setState({ busy: false });
  }
}

function failed(project: string, why: string | null) {
  const failures = new Map(webProjects.getState().failures);
  if (why === null) failures.delete(project);
  else failures.set(project, why);
  webProjects.setState({ failures });
}

/// Brings `project` to this device, into `folder` or its default one.
export async function syncHere(project: string, folder: string | null) {
  failed(project, null);

  try { await invoke("web_sync_here", { project, folder }); }
  catch (error) { failed(project, String(error)); }

  await read();
}
