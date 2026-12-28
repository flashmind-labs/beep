import { build } from "esbuild";
import { readFile } from "node:fs/promises";
import { extname, isAbsolute, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import type { Tree } from "../../src/stores/agentpane/worktree-state.ts";
import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import type { HomeView } from "../../src/stores/center/home-state.ts";
import type { AgentUsage } from "../../src/stores/agents/agents-state.ts";
import type { RunningAgent } from "../../src/stores/agents/running-state.ts";
import type { ProjectRow } from "../../src/stores/project/projects-state.ts";
import type { RunningContainer, RunningProcess } from "../../src/stores/agentpane/running-state.ts";
import type { MeshEvent } from "../../src/ui/mesh-events.ts";
import type { CenterTarget } from "../../src/stores/project/projectwindow.ts";

/// The start composer's one button, which holds everything a start can change but its project and task.
export const startButton = 'button[title="Agent, machine and checkout"]';

/// A two page PDF, as base64: the first page is red, the second blue.
export function pdfFixture() {
  const page = (content: number) => `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents ${content} 0 R >>`;
  const fill = (color: string) => {
    const stream = `${color} rg\n0 0 100 100 re f\n`;
    return `<< /Length ${stream.length} >>\nstream\n${stream}endstream`;
  };
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Count 2 /Kids [3 0 R 4 0 R] >>",
    page(5), page(6), fill("1 0 0"), fill("0 0 1"),
  ];
  let pdf = "%PDF-1.4\n";
  const offsets = objects.map((object, index) => {
    const offset = pdf.length;
    pdf += `${index + 1} 0 obj\n${object}\nendobj\n`;
    return String(offset).padStart(10, "0") + " 00000 n \n";
  });
  return Buffer.from(pdf + `xref\n0 7\n0000000000 65535 f \n${offsets.join("")}trailer\n<< /Size 7 /Root 1 0 R >>\nstartxref\n${pdf.length}\n%%EOF\n`).toString("base64");
}

const running = {
  kind: "agent" as const, machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session",
  cwd: "/srv/project", status: "working" as const, doing: null, started_at: 1, last_activity: 1, external: false,
};

/// A running session as the window opens it, with `over` for what a test cares about.
export function exampleSession(): typeof running;
export function exampleSession<const T extends object>(over: T): Omit<typeof running, keyof T> & T;
export function exampleSession(over: object = {}) {
  return { ...running, ...over };
}

/// Opens the session `exampleSession` makes.
export const openExample = (page: Page, over: object = {}) => page.evaluate(agent => window.__navigation.open({ agent }), exampleSession(over));

/// Opens the page as the phone app does.
export const asPhone = (page: Page) => page.addInitScript(() => { Reflect.set(window, "__BEEP_PHONE__", true); });

/// Opens the start composer's model picker from its button's menu.
export async function openStartPicker(page: Page) {
  await page.locator(".cc-pjc:visible").locator(startButton).click();
  await page.getByRole("menuitem", { name: "Agent and model" }).click();
}

/// Waits for `count` painted frames: what a page does about an input without a timer is done by then.
/// Under `page.clock` frames are the clock's, so run it forward instead.
export async function frames(page: Page, count = 2): Promise<void> {
  await page.evaluate(async count => { for (let i = 0; i < count; i++) await new Promise(drawn => requestAnimationFrame(drawn)); }, count);
}

/// Waits until the page follows `topic`: `publish` reaches only what is followed by
/// then, and a subscription reaches native code a moment after what wants it is drawn.
export async function followsTopic(page: Page, topic: string): Promise<void> {
  await expect.poll(() => page.evaluate(topic => window.__navigation.calls().some(call => (call.command === "mesh_watch" || call.command === "mesh_topics")
    && Array.isArray(call.args.topics) && call.args.topics.some((each: { topic?: unknown }) => each.topic === topic)), topic)).toBe(true);
}

const bundles = new Map<string, Promise<string>>();

/// Bundles isolated component fixtures with the app's asset loaders, once per worker.
export function bundleFixture(entry: string, production = false): Promise<string> {
  const key = `${entry}:${production}`;
  const bundle = bundles.get(key) ?? buildFixture(entry, production);
  bundles.set(key, bundle);
  return bundle;
}

async function buildFixture(entry: string, production: boolean): Promise<string> {
  const bundle = await build({
    entryPoints: [entry], bundle: true, write: false, platform: "browser", format: "iife",
    loader: { ".svg": "text" },
    define: production ? { "process.env.NODE_ENV": '"production"' } : {},
  });
  const script = bundle.outputFiles?.[0];
  if (!script) throw new Error("Fixture bundle produced no script");
  return script.text;
}

interface BrowserSession extends RunningAgent { question: null }
interface Fixture { project: ProjectRow; sessions: [BrowserSession, BrowserSession]; home: HomeView; streaming: boolean }
interface NativeCall { command: string; args: Record<string, unknown> }
/// A project opened on one row of its list. The project page reads `tile` as the
/// window's own navigation passes it; no native target carries it.
type ProjectTileTarget = { projects: { project: string; tile: string } };

interface NavigationHarness {
  open(target: CenterTarget | ProjectTileTarget): void;
  ready(): boolean;
  /// The node pushes a session's whole process list; a view that subscribes later is sent the last one, as native code does.
  processes(rows: RunningProcess[], session?: string, containers?: RunningContainer[]): void;
  /// While quiet, the node sends no snapshot to a topic taken anew: only what native code still retains arrives.
  quietNode(on: boolean): void;
  worktrees(rows: Tree[]): void;
  sessionUsage(id: string, usage: AgentUsage): void;
  calls(): NativeCall[];
  respond(command: string, value: unknown): void;
  /// An update on `topic`, carrying `views` the way a topic push carries its values.
  notify(topic: string, views?: { command: string; args?: Record<string, unknown>; value: unknown }[]): void;
  /// One event on exactly `topic`, at `revision` or the next one, carrying `data` from `machine` when given.
  publish(topic: string, revision: number | null, data?: unknown, machine?: string): void;
  emit(name: string, payload: unknown): void;
  hold(command: string): void;
  holdNext(command: string): void;
  release(command: string): void;
  /// Fails the next `command` with `error`, a plain test failure when none is given.
  rejectOnce(command: string, error?: string): void;
  /// Every later call of `command` fails.
  rejectAll(command: string): void;
  /// Ends `rejectAll`: the next call of `command` answers again.
  allow(command: string): void;
  /// Current simulated disk UI storage entries.
  storage(): Record<string, string>;
  /// Sets or removes a simulated disk UI storage entry and broadcasts `ui-storage-changed`.
  setStorage(key: string, value: string | null): void;
}
type NativeHandler = (event: { payload: unknown }) => void;
interface NativeBoundary {
  core: { invoke(command: string, args?: Record<string, unknown>): Promise<unknown>; Channel: new <T>() => { id: number; onmessage(message: T): void } };
  event: { listen(name: string, handler: NativeHandler): Promise<() => void> };
  webviewWindow: { getCurrentWebviewWindow(): { label: string; listen(name: string, handler: NativeHandler): Promise<() => void>; startDragging(): Promise<void> } };
}

export interface OutboxTestRow {
  id: number;
  how: string;
  text: string;
  images: string[];
  state: string;
  reason: string | null;
  keys: string[];
}

export interface OutboxHarness {
  asked: { command: string; args: Record<string, unknown>; seen: unknown }[];
  order: string[];
  attached: unknown[];
  set(update: (rows: OutboxTestRow[]) => OutboxTestRow[]): void;
  slow(): void;
  reconnect(): void;
  listed(): void;
}

declare global { interface Window { __navigation: NavigationHarness; __outbox: OutboxHarness; __voiceChannel: { onmessage(message: unknown): void } } }

export const projectName = "example/widget";
const machine = "build-box";
const folder = "/srv/project";
const session = (id: string, title: string): BrowserSession => ({
  kind: "agent", machine_id: machine, machine_name: machine, id, agent: "codex", title, cwd: folder,
  status: "working", doing: null, started_at: 1, last_activity: 1, external: false, question: null,
});
const sessions: Fixture["sessions"] = [session("notice-one", "First notification"), session("notice-two", "Second notification")];
const project: ProjectRow = { display_name: null, name: projectName, url: "https://example.test/example/widget", machine_id: machine, machine_name: machine, folder, cloned: true };
const fixture: Fixture = {
  project, sessions, streaming: false,
  home: { machines: [], projects: [project], running: sessions, needs_you: [] },
};

/// WebKit reports viewport keys it does not know as console errors; the
/// window keeps `interactive-widget` for Android keyboards.
const knownWarnings = [/^Viewport argument key "interactive-widget" not recognized/];

/// Opens the start form from the project's checkout on build-box, as its
/// "Start an agent here" does.
export async function openStartForm(page: Page): Promise<void> {
  await page.evaluate(name => window.__navigation.open({ projects: { project: name, tile: "machines" } }), projectName);
  await page.getByRole("article", { name: machine, exact: true }).locator(".pm-head").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Start an agent here" }).click();
  await expect(page.locator("#agprompt")).toBeVisible();
}

/// Brings back the left column, which a conversation hides: its project's sessions, or the sidebar outside a project.
export async function showSide(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Show sidebar", exact: true }).click();
  await expect(page.locator("#side, #rail").filter({ visible: true })).toHaveCount(1);
}

/// Opens the window with `responses`, then a new conversation from the sidebar.
export async function openNewConversation(page: Page, responses: Record<string, unknown> = {}): Promise<void> {
  await openDesktop(page, false, responses);
  await page.locator("#side").getByRole("button", { name: "New conversation", exact: true }).click();
  await expect(page.locator("#agdraft textarea")).toBeFocused();
}

/// Pushes Home (the fixture's when none is given) with one more project, and waits until the sidebar
/// draws it. Home follows a push once a second at most, so what a spec checks after this has seen that refresh.
export async function pushHome(page: Page, home: { projects: unknown[] } = { ...fixture.home, projects: [project] }, sentinel = "team/sentinel"): Promise<void> {
  const next = { ...home, projects: [...home.projects, { ...project, name: sentinel, folder: "/srv/sentinel" }] };
  await page.evaluate(value => { window.__navigation.respond("center_home", value); window.__navigation.notify("home"); }, next);
  await expect(page.locator("#side .cc-grp.projects").getByRole("button", { name: sentinel, exact: true })).toBeVisible();
}

/// Collects the page's uncaught errors and console errors, without known browser warnings.
export function pageErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.stack ?? error.message));
  page.on("console", message => {
    const text = message.text();
    if (message.type() === "error" && !knownWarnings.some(known => known.test(text))) errors.push(text);
  });
  return errors;
}

/// Waits until an open session has its final layout. The session shows before the window has laid its
/// tools over the title row, and before the side pane has the size for the shell, so a box read
/// earlier is a box of a layout that is about to change.
export async function sessionSettled(page: Page): Promise<void> {
  await expect.poll(() => page.evaluate(() => {
    const main = document.querySelector<HTMLElement>(".cc-main");
    const top = main?.querySelector<HTMLElement>(":scope > .cc-top");
    const head = main?.querySelector<HTMLElement>(".ag-head");
    const agent = main?.querySelector(':scope > #pane-box:not([hidden]) > .dbar[data-view="agent"]');
    const toolsKept = Boolean(head && top && head.getBoundingClientRect().right <= top.getBoundingClientRect().left + 0.5);

    const pane = document.querySelector<HTMLElement>("#agpane-right");
    const right = document.querySelector<HTMLElement>("#agright") ?? pane;
    const sized = !pane || pane.hidden || right?.style.flexBasis === "var(--drag-size, 340px)";

    return Boolean(agent && toolsKept && sized);
  }), { message: "the session's layout settles" }).toBe(true);
  // The sidebar may still be sliding away beside it.
  await page.evaluate(() => Promise.allSettled((document.getElementById("main")?.getAnimations() ?? []).map(slide => slide.finished)).then(() => undefined));
}

/// Files of `dist/` as this worker read them: every page asks for about a hundred.
const distFiles = new Map<string, Promise<Buffer>>();

async function serveDist(page: Page): Promise<void> {
  const dist = fileURLToPath(new URL("../../dist/", import.meta.url));
  const contentTypes = new Map([[".html", "text/html"], [".js", "text/javascript"], [".css", "text/css"], [".svg", "image/svg+xml"], [".woff2", "font/woff2"]]);
  await page.route("https://app.test/**", async route => {
    const path = resolve(dist, decodeURIComponent(new URL(route.request().url()).pathname).replace(/^\/+/, ""));
    const within = relative(dist, path);
    if (within.startsWith("..") || isAbsolute(within)) return route.fulfill({ status: 403 });

    const file = distFiles.get(path) ?? readFile(path);
    distFiles.set(path, file);
    try { await route.fulfill({ body: await file, contentType: contentTypes.get(extname(path)) ?? "application/octet-stream" }); }
    catch { await route.fulfill({ status: 404 }); }
  });
}

/// Seeds simulated disk UI storage entries before `openDesktop` runs (applied on initial load).
export async function seedUiStorage(page: Page, entries: Record<string, string | null>): Promise<void> {
  await page.addInitScript(patch => {
    const key = "__BEEP_UI_STORAGE_OVERRIDES__";
    const list = (Reflect.get(window, key) as Record<string, string | null>[] | undefined) ?? [];
    list.push(patch);
    Reflect.set(window, key, list);
  }, entries);
}

export async function openDesktop(page: Page, streaming = false, responses: Record<string, unknown> = {}, windowLabel = "center", url = "https://app.test/center.html"): Promise<void> {
  await serveDist(page);
  await page.addInitScript(installNativeBoundary, { ...fixture, streaming, responses, windowLabel });
  await page.goto(url);
  await page.waitForFunction(() => window.__navigation.ready());
}

/// Opens the voice window's page. `voice.events` are what `voice_start` sends on the session's channel
/// (kept as `window.__voiceChannel`), then it answers, or fails with `voice.failure`. A microphone that
/// plays a tone replaces the device. The stand-in patches `invoke` before the page starts its session.
export async function openVoice(page: Page, voice: { events: unknown[]; failure: string | null }, responses: Record<string, unknown> = {}): Promise<void> {
  await serveDist(page);
  await page.addInitScript(installNativeBoundary, { ...fixture, streaming: false, responses, windowLabel: "voice" });
  await page.addInitScript(({ events, failure }) => {
    navigator.mediaDevices.getUserMedia = async () => {
      const context = new AudioContext(), tone = context.createOscillator(), out = context.createMediaStreamDestination();
      tone.connect(out);
      tone.start();
      return out.stream;
    };
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args?: Record<string, unknown>) => {
      if (command !== "voice_start") return invoke<T>(command, args);
      const channel = args?.onEvent;
      if (typeof channel !== "object" || channel === null || !("onmessage" in channel)) throw new Error("no channel");
      Object.defineProperty(window, "__voiceChannel", { value: channel, configurable: true });
      await invoke(command, args);
      for (const event of events) if (typeof channel.onmessage === "function") channel.onmessage(event);
      if (failure) throw new Error(failure);
      return { id: "6f1d3b7e-6c55-4c1a-9a0e-3d2f1b0c9a11", inputRate: 24000, outputRate: 24000 } as T;
    };
  }, voice);
  await page.goto("https://app.test/voice.html");
  await expect(page.getByRole("dialog", { name: "Voice" })).toBeVisible();
}

function installNativeBoundary(data: Fixture & { responses: Record<string, unknown>; windowLabel: string }): void {
  const UI_STORAGE_KEY = "__beep_test_ui_storage";
  const readDiskUiStorage = (): Record<string, string> => {
    try {
      const raw = sessionStorage.getItem(UI_STORAGE_KEY);
      if (raw !== null) {
        const parsed: unknown = JSON.parse(raw);
        if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
          return Object.fromEntries(Object.entries(parsed as Record<string, unknown>).filter((e): e is [string, string] => typeof e[1] === "string"));
        }
      }
    } catch { /* blank page */ }
    // The first-run screen was answered, the pane beside a session is open, and most flows look at Home's lanes.
    const initial: Record<string, string> = { "beep.firstRunDone": "1", "beep.home.grouping": "lanes", "beep.mediaPane.window": JSON.stringify({ folded: { right: false } }) };
    const overrides = Reflect.get(window, "__BEEP_UI_STORAGE_OVERRIDES__") as Record<string, string | null>[] | undefined;
    if (Array.isArray(overrides)) {
      for (const patch of overrides) {
        for (const [k, v] of Object.entries(patch)) {
          if (v === null) delete initial[k];
          else initial[k] = v;
        }
      }
    }
    try { sessionStorage.setItem(UI_STORAGE_KEY, JSON.stringify(initial)); } catch { /* ignore */ }
    return initial;
  };
  const writeDiskUiStorage = (next: Record<string, string>) => {
    try { sessionStorage.setItem(UI_STORAGE_KEY, JSON.stringify(next)); } catch { /* ignore */ }
  };
  Reflect.set(window, "__BEEP_UI_STORAGE__", readDiskUiStorage());
  interface EventChannel { onmessage(event: unknown): void }
  const channel = (value: unknown): value is EventChannel => value !== null && typeof value === "object" && "onmessage" in value && typeof value.onmessage === "function";
  const rejected = new Map<string, string>();
  const failing = new Set<string>();
  const held = new Set<string>();
  const heldOnce = new Set<string>();
  const releases = new Map<string, (() => void)[]>();
  const readers = new Map<string, { channel: EventChannel; topics: { machine: string | null; topic: string }[] }>();
  const follows = new Map<string, EventChannel>();
  /// The node's current list per session topic, and the part of it native code retains for its windows.
  const pushed = new Map<string, MeshEvent>();
  const retained = new Map<string, MeshEvent>();
  let quiet = false;
  let revision = 0;
  const agentPage = (id: unknown) => ({ session: data.sessions.find(row => row.id === id) ?? data.sessions[0], plan: [], entries: [], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 0, usage: null });
  const empty = { start: 0, next: 0, fingerprint: "empty" };
  const interests = (value: unknown): { machine: string | null; topic: string }[] => Array.isArray(value) ? value.filter((v: unknown): v is { machine: string | null; topic: string } => v !== null && typeof v === "object" && "machine" in v && (v.machine === null || typeof v.machine === "string") && "topic" in v && typeof v.topic === "string") : [];
  const calls: NativeCall[] = [];
  const covers = (topics: { topic: string }[], event: MeshEvent) => topics.some(interest => interest.topic === event.topic || interest.topic === "processes.*");
  /// Native code drops a retained update once no window wants its topic; the node sends a fresh one later.
  const forget = () => {
    for (const [topic, event] of retained) if (![...readers.values()].some(reader => covers(reader.topics, event))) retained.delete(topic);
  };
  /// What a window newly interested in a topic is sent from what native code retained.
  const prime = (reader: { channel: EventChannel; topics: { machine: string | null; topic: string }[] }, before: { topic: string }[]) => {
    for (const event of pushed.values()) {
      if (!covers(reader.topics, event) || covers(before, event) || (quiet && !retained.has(event.topic))) continue;
      retained.set(event.topic, event);
      reader.channel.onmessage(structuredClone(event));
    }
  };
  /// The views each topic's push carries (fleet/event_views.rs).
  const pushedViews: Record<string, string[]> = {
    home: ["center_home", "agent_sessions"],
    machines: ["list_machines", "mac_control", "updatable_machines", "agent_hosts", "device_hosts", "machine_clocks"],
    tools: ["tool_updates"], terminals: ["terminals_all"],
    projects: ["projects_on_top", "project_groups"],
    sync: ["project_sync"], usage: ["usage_get"], accounts: ["agent_accounts"], forge: ["git_items"],
  };
  const handlers = new Map<string, Set<NativeHandler>>();
  let pending: CenterTarget | ProjectTileTarget | null = (data.responses.center_pending as CenterTarget | ProjectTileTarget | undefined) ?? null;
  let pendingReads = 0;
  const answers: Record<string, unknown> = {
    build_capabilities: { local_host: true, metrics_recording: true, autostart: true, image_clipboard: true, desktop_control: true, option_taps: true, native_files: true, syncthing: true, plugins: true, forwards: true, app_window: true, own_window: false, notices: false, voice: true, reports: true, login_sessions: false, assistants: false, auto_projects: false },
    mac_control: { id: data.project.machine_id, name: data.project.machine_name, enabled: true, status: "connected", error: null, permissions: {} },
    agent_tree_text: { size: 10000, text: Array.from({ length: 500 }, (_, i) => `const value${i} = ${i};`).join("\n"), cut: false, binary: false },
    center_home: data.home,
    project_rename_repositories: [{ url: data.project.url, host: "GitHub", name: "widget" }],
    rename_project: [],
    project_remotes: {
      url: data.project.url,
      remotes: [{ name: "origin", url: `${data.project.url}.git`, conflicts: [], machines: [data.project.machine_name] }],
      offline: [],
    },
    save_project_remote: {
      name: "origin",
      url: `${data.project.url}.git`,
      web_url: data.project.url,
      pushed: null,
      machines: [{ machine: data.project.machine_name, status: "updated", message: null }],
    },
    remove_project_remote: {
      name: "origin",
      url: null,
      web_url: null,
      pushed: null,
      machines: [{ machine: data.project.machine_name, status: "updated", message: null }],
    },
    project_forges: [{ host: "github.com", github: true, owners: ["example"], error: null }],
    project_git_state: [{ machine_id: data.project.machine_id, machine_name: data.project.machine_name, branch: "main", upstream: null, ahead: 0, behind: 0, error: null }],
    project_git_history: { machine_id: data.project.machine_id, machine_name: data.project.machine_name, root: data.project.folder, refs: [], worktrees: [], commits: [], next: null },
    project_machines: [{ id: data.project.machine_id, name: data.project.machine_name, online: true, folder: data.project.folder, checking: false, checked_at: 1 }],
    agent_sessions: data.sessions, project_sessions: data.sessions, projects_sessions: data.sessions,
    center_project_runs: { runs: [], checks: [], synced_at: null, error: null, rate_limited_until: null, hosts: [] },
    dictation_mic_enter: "00000000-0000-0000-0000-000000000099",
    dictation_mic_leave: true,
  };
  const emptyLists = ["list_machines", "agent_hosts", "agent_reviews", "agent_tasks", "agent_artifacts", "agent_running", "agent_editors", "editors", "project_groups", "projects_on_top", "project_sync", "found_projects", "project_syncthing", "notes_list", "terminal_list", "terminals_list", "terminals_all", "terminals_for_session", "dictation_local_models", "center_open_windows"];
  for (const command of emptyLists) answers[command] = [];
  Object.assign(answers, data.responses);
  const VIEW_MEMORY_KEY = "__beep_test_view_memory";
  const readDiskMemory = (): Record<string, unknown> => {
    try {
      const parsed: unknown = JSON.parse(sessionStorage.getItem(VIEW_MEMORY_KEY) ?? "{}");
      return parsed && typeof parsed === "object" && !Array.isArray(parsed) ? parsed as Record<string, unknown> : {};
    } catch { return {}; }
  };
  const writeDiskMemory = (next: Record<string, unknown>) => {
    try { sessionStorage.setItem(VIEW_MEMORY_KEY, JSON.stringify(next)); } catch { /* ignore */ }
  };
  // `failing` in the responses names commands that fail from the first call, until `allow`.
  if (Array.isArray(answers.failing)) for (const command of answers.failing) if (typeof command === "string") failing.add(command);
  const boundary: NativeBoundary = {
    core: {
      async invoke(command, args = {}) {
        calls.push({ command, args });
        if (held.has(command) || heldOnce.delete(command)) {
          await new Promise<void>(resolve => {
            const list = releases.get(command) ?? [];
            list.push(resolve);
            releases.set(command, list);
          });
        }
        const failure = rejected.get(command);
        if (rejected.delete(command)) throw new Error(failure);
        if (failing.has(command)) throw new Error("Requested test failure");
        if (command === "center_pending") { pendingReads++; const target = pending; pending = null; return target; }

        if (command === "mesh_watch") {
          if (typeof args.id === "string" && channel(args.onEvent)) {
            const reader = { channel: args.onEvent, topics: interests(args.topics) };
            readers.set(args.id, reader);
            prime(reader, []);
            forget();
          }
          return new Promise<never>(() => {});
        }

        if (command === "mesh_topics" && typeof args.id === "string") {
          const reader = readers.get(args.id);
          if (reader) {
            const before = reader.topics;
            reader.topics = interests(args.topics);
            prime(reader, before);
            forget();
          }
          return null;
        }

        if (command === "agent_follow" && data.streaming && typeof args.session === "string" && channel(args.onEvent)) {
          follows.set(args.session, args.onEvent);
          args.onEvent.onmessage({ kind: "snapshot", resumed: false, cursor: empty, page: agentPage(args.session), modes: null, tasks: [] });
          return new Promise<never>(() => {});
        }

        if (command === "project_sync_pause") {
          const detail = answers.project_sync_detail;
          if (detail && typeof detail === "object" && "paused" in detail && typeof args.paused === "boolean") {
            answers.project_sync_detail = { ...detail, paused: args.paused };
            return structuredClone(answers.project_sync_detail);
          }
        }

        if (command === "plugins_asset") {
          // The bytes of a plugin image, as the desktop sends them: `plugins_assets` maps a hash to base64.
          const table = answers.plugins_assets;
          const text = table !== null && typeof table === "object" && typeof args.hash === "string" ? Reflect.get(table, args.hash) : null;
          if (typeof text !== "string") throw new Error("no plugin image");
          return Uint8Array.from(atob(text), char => char.charCodeAt(0)).buffer;
        }

        if (command === "list_machine_folder" || command === "list_machine_tree") {
          // A folder by the path asked for, as `machine_folders` maps them; any other gets `list_machine_folder`.
          // A tree is that folder alone.
          const table = answers.machine_folders;
          const listing = (table !== null && typeof table === "object" && typeof args.path === "string" ? Reflect.get(table, args.path) : null) ?? answers.list_machine_folder ?? null;
          return structuredClone(command === "list_machine_tree" ? (listing ? [listing] : []) : listing);
        }

        if (command === "machine_forward_port" && !("machine_forward_port" in answers)) { return args.port; }

        if (command === "work_diff" && !("work_diff" in answers)) {
          const context = typeof args.context === "number" ? args.context : 3;
          const start = Math.max(1, 20 - context), end = Math.min(100, 20 + context);
          return { root: data.project.folder, base: "main", merge_base: "abc1234", working_tree: true, additions: 1, deletions: 0, more: 0, files: [{ path: "sample.ts", old_path: null, status: "modified", additions: 1, deletions: 0, left_out: null, hunks: [{ old_start: start, new_start: start, old_lines: end - start + 1, new_lines: end - start + 1, section: "", lines: Array.from({ length: end - start + 1 }, (_, i) => ({ k: " ", t: `const value${start + i} = ${start + i};` })) }] }] };
        }

        if (command === "outbox_list") {
          const bySession = answers.outbox_lists && typeof answers.outbox_lists === "object" && typeof args.session === "string"
            ? Reflect.get(answers.outbox_lists, args.session) : undefined;
          return structuredClone(bySession ?? answers.outbox_list ?? { revision: 0, session: args.session, rows: [] });
        }

        if (command === "agent_view") {
          const base = agentPage(args.session);
          const bySession = answers.agent_views && typeof answers.agent_views === "object" && typeof args.session === "string"
            ? Reflect.get(answers.agent_views, args.session) : undefined;
          const over = bySession ?? answers.agent_view;
          if (!over || typeof over !== "object") return structuredClone(base);
          const session = "session" in over && over.session && typeof over.session === "object" ? { ...base.session, ...over.session } : base.session;
          return structuredClone({ ...base, ...over, session });
        }

        if (command === "agent_csv_query" && answers.agent_csv_query && typeof answers.agent_csv_query === "object" && args.op && typeof args.op === "object") {
          const opObj = args.op as Record<string, unknown>;
          const opKey = Object.keys(opObj)[0];
          const table = answers.agent_csv_query as Record<string, unknown>;
          if (opKey === "Rows" && table.pages && typeof table.pages === "object") {
            const req = opObj.Rows as { start?: number } | undefined;
            const page = req?.start !== undefined ? Reflect.get(table.pages, String(req.start)) : undefined;
            if (page !== undefined) return structuredClone({ Rows: page });
          }
          if (opKey && opKey in table) return structuredClone({ [opKey]: table[opKey] });
        }

        if (command === "ui_storage_all") {
          return structuredClone(readDiskUiStorage());
        }

        if (command === "ui_storage_set" && typeof args.key === "string" && typeof args.value === "string") {
          const next = readDiskUiStorage();
          next[args.key] = args.value;
          writeDiskUiStorage(next);
          return null;
        }

        if (command === "ui_storage_remove" && typeof args.key === "string") {
          const next = readDiskUiStorage();
          delete next[args.key];
          writeDiskUiStorage(next);
          return null;
        }

        if (command === "ui_storage_import" && args.entries && typeof args.entries === "object" && !Array.isArray(args.entries)) {
          const next = readDiskUiStorage();
          for (const [k, v] of Object.entries(args.entries as Record<string, unknown>)) {
            if (!(k in next) && typeof v === "string") next[k] = v;
          }
          writeDiskUiStorage(next);
          return null;
        }

        if (command === "view_memory_all") {
          return structuredClone(readDiskMemory());
        }

        if (command === "view_memory_set" && typeof args.key === "string") {
          const next = readDiskMemory();
          next[args.key] = structuredClone(args.value);
          writeDiskMemory(next);
          return null;
        }

        if (command === "view_memory_import" && args.entries && typeof args.entries === "object" && !Array.isArray(args.entries)) {
          const next = readDiskMemory();
          for (const [k, v] of Object.entries(args.entries as Record<string, unknown>)) {
            if (!(k in next)) next[k] = structuredClone(v);
          }
          writeDiskMemory(next);
          return null;
        }

        if (command === "view_memory_forget" && typeof args.prefix === "string") {
          const next = readDiskMemory();
          const prefix = args.prefix;
          for (const k of Object.keys(next)) {
            if (k === prefix || k.startsWith(prefix + ":")) delete next[k];
          }
          writeDiskMemory(next);
          return null;
        }

        if (command === "terminals_for_session" && typeof args.sessionId === "string") {
          const list = Array.isArray(answers.terminals_for_session) ? answers.terminals_for_session : [];
          return structuredClone(list.filter(row => row && typeof row === "object" && (!("session_id" in row) || row.session_id === args.sessionId)));
        }

        return structuredClone(answers[command] ?? null);
      },
      Channel: class<T> { id = 0; onmessage(_message: T): void {} },
    },
    event: { async listen(name, handler) {
      let registered = handlers.get(name);
      if (!registered) { registered = new Set(); handlers.set(name, registered); }
      registered.add(handler);
      return () => { registered.delete(handler); };
    } },
    webviewWindow: { getCurrentWebviewWindow: () => ({ label: data.windowLabel, listen: (name, handler) => boundary.event.listen(name, handler), startDragging: async () => { calls.push({ command: "startDragging", args: {} }); } }) },
  };
  Object.defineProperty(window, "__TAURI__", { value: boundary });
  // The callbacks Rust's channel messages call; nothing here sends any.
  let nextCallback = 1;
  Object.defineProperty(window, "__TAURI_INTERNALS__", { value: { transformCallback: () => nextCallback++, unregisterCallback() {} } });
  const harness: NavigationHarness = {
    open(target) { pending = target; for (const handler of handlers.get("center-open") ?? []) handler({ payload: target }); },
    processes(rows, session = "notice-one", containers = []) {
      const event: MeshEvent = { machine_id: data.project.machine_id, topic: `processes.${session}`, revision: ++revision, initial: false, data: { Sessions: { Processes: { processes: rows, containers } } } };
      pushed.set(event.topic, event);
      const wanted = [...readers.values()].filter(reader => covers(reader.topics, event));
      if (wanted.length) retained.set(event.topic, event);
      for (const reader of wanted) reader.channel.onmessage(structuredClone(event));
    },
    quietNode(on) { quiet = on; },
    worktrees(rows) { answers.agent_worktrees = rows; },
    sessionUsage(id, usage) {
      follows.get(id)?.onmessage({ kind: "delta", resumed: false, cursor: empty, page: { ...agentPage(id), usage }, modes: null, tasks: [] });
    },
    emit(name, payload) { for (const handler of handlers.get(name) ?? []) handler({ payload }); },
    rejectOnce(command, error = "Requested test failure") { rejected.set(command, error); },
    rejectAll(command) { failing.add(command); },
    allow(command) { failing.delete(command); },
    hold(command) { held.add(command); },
    holdNext(command) { heldOnce.add(command); },
    release(command) {
      held.delete(command);
      for (const fn of releases.get(command) ?? []) fn();
      releases.delete(command);
    },
    calls: () => calls,
    respond(command, value) { answers[command] = value; },
    notify(topic, views) {
      // Native code always sends the views of a topic, as the commands answer now.
      const sent = views ?? (pushedViews[topic] ?? []).filter(command => command in answers).map(command => ({ command, args: {}, value: structuredClone(answers[command]) }));
      const event: MeshEvent = { machine_id: data.project.machine_id, topic: `${topic}.*`, revision: ++revision, initial: false, ...(sent.length ? { data: { views: sent } } : {}) };
      for (const reader of readers.values()) if (reader.topics.some(interest => interest.topic === event.topic)) reader.channel.onmessage(event);
    },
    publish(topic, at, payload, machine) {
      const event: MeshEvent = { machine_id: machine ?? data.project.machine_id, topic, revision: at ?? ++revision, initial: false, ...(payload === undefined ? {} : { data: payload }) };
      for (const reader of readers.values()) if (reader.topics.some(interest => interest.topic === topic)) reader.channel.onmessage(event);
    },
    storage: () => readDiskUiStorage(),
    setStorage(key, value) {
      const next = readDiskUiStorage();
      if (value === null) delete next[key];
      else next[key] = value;
      writeDiskUiStorage(next);
      for (const handler of handlers.get("ui-storage-changed") ?? []) handler({ payload: { key, value } });
    },
    ready: () => (pendingReads > 0 || (typeof answers.center_window_alone === "object" && answers.center_window_alone !== null)) && handlers.has("center-open"),
  };
  Object.defineProperty(window, "__navigation", { value: harness });
}

/// The app limits text selection to chat. A test that checks a selection surviving a
/// re-render opts the page in, so it protects the render and not the selection policy.
export async function allowSelection(page: Page): Promise<void> {
  await page.addStyleTag({ content: ":root:root:root * { -webkit-user-select: text !important; user-select: text !important }" });
}

/// Stands in for the app's outbox on `where`, holding unreachable, slow, file-attached, or resuming steers.
export async function installMockOutbox(
  page: Page,
  where: { machine_id: string; agent: string; session: string },
  options: { online?: boolean; files?: { name: string; mime: string; data: string }[] } = {},
): Promise<void> {
  await page.evaluate(({ where, online: startOnline = false, files = [] }) => {
    const invoke = window.__TAURI__.core.invoke;
    let rows: OutboxTestRow[] = [], next = 0, online = startOnline, slow = false, revision = 0;
    const asked: OutboxHarness["asked"] = [], order: string[] = [], attached: unknown[] = [];
    const changed = (sent: OutboxTestRow[] = []) => window.__navigation.emit("outbox-changed", { ...where, revision: ++revision, rows, sent });
    window.__TAURI__.core.invoke = async <T>(command: string, args: Record<string, unknown> = {}) => {
      const steer = args.steer as { steer?: { text: string } } | undefined;
      if (command.startsWith("outbox_") || command === "agent_steer") asked.push({ command, args, seen: args.seen ?? null });
      if (command === "agent_steer" && steer?.steer) order.push(steer.steer.text);

      if (command === "agent_steer" && steer?.steer && (args.attach || args.resume || slow || !online || (!online && rows.length))) {
        const reading = Boolean((args.attach as { reading?: string } | undefined)?.reading);
        const state = args.resume ? "resuming" : reading ? "reading" : args.attach ? "uploading" : slow ? "sending" : "waiting";
        rows = [...rows, { id: next++, how: "steer", text: steer.steer.text, images: [], state, reason: null, keys: [] }];
        changed();
        if (slow) throw "no answer in 40 s. Try again.";
        throw { kind: "waiting", message: "Waiting for the connection" };
      }

      if (command === "outbox_attach") {
        attached.push(args);
        rows = rows.map(row => row.state === "reading" ? { ...row, state: "uploading" } : row);
        changed();
        return true as T;
      }

      if (command === "outbox_drain") {
        const taken = rows.filter(row => row.state !== "sending");
        rows = rows.filter(row => row.state === "sending");
        changed();
        return taken.map(row => ({ text: row.text, images: [], files: [], mentions: [] })) as T;
      }

      if (command === "outbox_list") return { revision, session: where.session, rows } as T;

      if (command === "outbox_take") {
        const taken = rows.find(row => row.id === args.id);
        rows = rows.filter(row => row !== taken);
        changed();
        return { text: taken?.text ?? "", images: [], files, mentions: [] } as T;
      }

      return invoke<T>(command, args);
    };
    window.__outbox = {
      asked, order, attached,
      set(update) { rows = update(rows); changed(); },
      slow() { slow = true; online = true; },
      reconnect() {
        online = true;
        const sent = rows.map(row => ({ ...row, state: "sent" }));
        rows = sent;
        changed(sent);
      },
      listed() {
        const sent = rows;
        rows = [];
        window.__navigation.respond("agent_view", { queued: sent.length, queued_messages: sent.map(row => row.text) });
        changed();
      },
    };
  }, { where, ...options });
}
