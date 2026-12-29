// UI baseline: a "no visual or DOM change" check for refactors.
//
// Each test opens one representative state through the browser harness with
// fixed fixture data and a frozen clock, then compares two things against the
// baselines in `ui-baseline.spec.ts-snapshots/`:
//   - a normalized DOM snapshot of the window (tags, sorted classes, ids,
//     roles, aria and other stable attributes, text, focus), committed, and
//   - a screenshot with a small tolerance, recorded locally and never committed.
// Generated ids, `data-sig`, inline style values and other volatile details
// are left out of the DOM snapshot.
//
// Chromium only (the macOS project); WebKit renders fonts differently.
//
// Run from the repository root:
//   flock .artifacts/browser.lock sh -c 'npm --prefix apps/desktop run build && cd apps/desktop && npx playwright test ui-baseline --project=macOS --workers=6 --reporter=line'
//
// When a change to the UI is intentional, rerun with `--update-snapshots`,
// review the changed files under `ui-baseline.spec.ts-snapshots/` with
// `git diff`, and commit them with the change.

import { EMPTY } from "../../src/stores/settings/flsh-state.ts";
import { expect, test, type Page } from "@playwright/test";
import { exampleSession, openDesktop, openStartForm, projectName, seedUiStorage, showSide } from "./harness.ts";
import { audit, auditing } from "./ui-audit.ts";

/// The frozen wall clock every state renders at.
const NOW = Date.UTC(2026, 0, 15, 12, 0, 0);
const PHONE = { width: 375, height: 812 };

test.describe.configure({ mode: "parallel" });
test.use({ timezoneId: "UTC", locale: "en-US", deviceScaleFactor: auditing ? 2 : 1 });
test.beforeEach(async ({ page, browserName }, info) => {
  test.skip(!process.env.WK && (browserName !== "chromium" || info.project.name !== "macOS"), "The baseline is recorded once, on Chromium");
  await page.clock.setFixedTime(NOW);
  await page.emulateMedia({ reducedMotion: "reduce", colorScheme: "light" });
  await seedUiStorage(page, { "beep.starPrompt.dismissed": "1" });
});

// Fixtures

const machineId = "build-box";
const folder = "/srv/project";

const machine = (id: string, name: string, online: boolean, agents: number) => ({ id, name, online, can_host: true, seen_at: NOW - 3_600_000, version: "0.9.0", env: null, apps: [], gpus: [], capabilities: [], agents, stats: null });
const project = (name: string, url = `https://example.test/${name}`, box = machineId) => ({ name, url, machine_id: box, machine_name: box, folder: `/srv/${name}`, cloned: true });
const agentRow = (id: string, title: string, status: string, ago: number, cwd = folder) => ({ kind: "agent", machine_id: machineId, machine_name: machineId, id, agent: "codex", title, cwd, status, doing: status === "working" ? "cargo test -p beep-node --workspace --all-features -- --nocapture --test-threads 8 2>&1 | tail -40" : null, started_at: NOW - 7_200_000, last_activity: NOW - ago, external: false, question: null });

const projects = [project(projectName), project("example/gadget"), project("tools/delta", "https://forge.test/team/delta")];
const running = [agentRow("notice-one", "Fix the login redirect", "working", 30_000, "/srv/example/widget"), agentRow("notice-two", "Update the changelog", "idle", 600_000, "/srv/example/gadget")];
const home = { machines: [machine("build-box", "build-box", true, 2), machine("test-box", "test-box", false, 0)], projects, running, needs_you: [] };

const session = exampleSession({ machine_id: machineId, machine_name: machineId, title: "Fix the login redirect", cwd: folder, started_at: NOW - 7_200_000, last_activity: NOW - 30_000 });
const transcript = [
  { kind: "user", text: "The login page redirects to a blank page after sign in. Find out why and fix it." },
  { kind: "tool", text: "Read: src/login.ts [completed]" },
  { kind: "tool", text: "Bash: npm test [completed]" },
  { kind: "agent", text: "The redirect reads `next` before the session cookie is set.\n\n- Moved the read after the cookie write\n- Added a test for the empty `next` case\n\nAll tests pass." },
  { kind: "other", text: "Switched to thinking medium from the next turn" },
  { kind: "user", text: "Also keep the query string." },
  { kind: "agent", text: "Done. The query string now survives the redirect." },
];
const agentView = { session: { ...session, question: null }, plan: [], entries: transcript, earlier: 0, error: null, queued: 0, queued_messages: [], turns: 2, usage: null };
const sessionUsage = { context: { used: 250_000, size: 1_000_000 }, tokens: 54_200_000, cost_usd: 34.9 };
const listing = { folders: [{ path: "", entries: [{ name: "src", folder: true, size: 0, ignored: false, change: null }, { name: "README.md", folder: false, size: 1200, ignored: false, change: null }, { name: "package.json", folder: false, size: 640, ignored: false, change: "modified" }, { name: "sample.ts", folder: false, size: 300, ignored: false, change: "modified" }], more: 0 }], truncated: false };

const commits = [
  { id: "c3d4e5f6a7b8", parents: ["b2c3d4e5f6a7"], author: "Example", committed_at: NOW - 3_600_000, subject: "Keep the query string on redirect" },
  { id: "b2c3d4e5f6a7", parents: ["a1b2c3d4e5f6"], author: "Example", committed_at: NOW - 86_400_000, subject: "Read next after the cookie write" },
  { id: "a1b2c3d4e5f6", parents: [], author: "Example", committed_at: NOW - 172_800_000, subject: "Initial commit" },
];
const gitHistory = { machine_id: machineId, machine_name: machineId, root: folder, refs: [{ name: "main", head: "c3d4e5f6a7b8", kind: "local" }], worktrees: [], commits, next: null };
const emptyDiff = { root: folder, base: "", merge_base: "", working_tree: false, additions: 0, deletions: 0, more: 0, files: [] };
const pastSessions = Array.from({ length: 6 }, (_, i) => ({ ...agentRow(`past-${i}`, `Past session ${i + 1}`, "ended", (i + 1) * 3_600_000), external: false }));
const projectPage = { project_git_history: gitHistory, project_git_files: [], project_git_diff: emptyDiff, project_sessions: pastSessions };

// DOM snapshot

/// Serializes `selector` as an indented outline of the stable parts of each
/// element. Runs in the page.
function serializeDom(selector: string): string {
  const generated = /react-aria[\w-]*|«[^»]*»|:r[0-9a-z]+:|_r_[0-9a-z]+_|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;
  const clean = (value: string) => value.replace(generated, "<id>").replace(/\s+/g, " ").trim();
  const volatile = new Set(["class", "id", "style", "data-sig", "data-identity", "data-tauri-drag-region"]);
  const stable = (name: string) => !volatile.has(name) && !name.startsWith("on");
  const skipped = new Set(["script", "style", "link", "meta", "noscript", "template"]);
  const leaves = new Set(["svg", "canvas", "iframe"]);
  const lines: string[] = [];

  const walk = (element: Element, depth: number) => {
    const tag = element.tagName.toLowerCase();
    if (skipped.has(tag) || element.hasAttribute("hidden") || element.hasAttribute("inert")) return;

    let line = tag;
    if (element.id) line += `#${clean(element.id)}`;
    const classes = [...element.classList].sort();
    if (classes.length) line += `.${classes.join(".")}`;
    const attributes = [...element.attributes].filter(attribute => stable(attribute.name))
      .map(attribute => {
        const value = clean(attribute.value);
        const shown = value.startsWith("data:") ? `${value.slice(0, 40)}…` : value;
        return shown === "" ? attribute.name : `${attribute.name}=${JSON.stringify(shown)}`;
      })
      .sort();
    if (attributes.length) line += ` [${attributes.join(" ")}]`;
    if (element instanceof HTMLElement && element.style.length) {
      const names = [...element.style].sort();
      line += ` style(${names.join(",")}${element.style.display === "none" ? ";display:none" : ""})`;
    }
    if (element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement || element instanceof HTMLSelectElement) line += ` value=${JSON.stringify(element.value)}`;
    if (element instanceof HTMLInputElement && (element.type === "checkbox" || element.type === "radio")) line += element.checked ? " checked" : " unchecked";
    if (document.activeElement === element && element !== document.body) line += " (focused)";
    const text = [...element.childNodes].filter(node => node.nodeType === Node.TEXT_NODE).map(node => node.textContent ?? "").join(" ");
    const cleanText = clean(text);
    if (cleanText) line += ` "${cleanText}"`;
    lines.push(`${"  ".repeat(depth)}${line}`);

    if (leaves.has(tag)) return;
    const closedDetails = tag === "details" && !element.hasAttribute("open");
    for (const child of element.children) {
      if (closedDetails && child.tagName.toLowerCase() !== "summary") continue;
      walk(child, depth + 1);
    }
  };

  const root = document.querySelector(selector);
  if (!root) return `missing ${selector}`;
  walk(root, 0);
  return `${lines.join("\n")}\n`;
}

/// Waits until fonts are in and the DOM stops changing, then compares the DOM
/// snapshot and a screenshot against the baselines named `name`.
async function baseline(page: Page, name: string, root = "body") {
  await page.evaluate(() => document.fonts.ready);
  await expect(page.locator(".scene-floor:empty")).toHaveCount(0);
  let previous = "";
  await expect.poll(async () => {
    await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
    const current = await page.evaluate(serializeDom, root);
    const same = current === previous;
    previous = current;
    return same;
  }, { intervals: [100, 150, 200, 250], timeout: 10_000 }).toBe(true);

  if (auditing) return audit(page, name);

  expect(previous).toMatchSnapshot(`${name}.txt`);
  await expect(page).toHaveScreenshot(`${name}.png`, { maxDiffPixelRatio: 0.002, animations: "disabled", caret: "hide" });
}

async function openAgent(page: Page, responses: Record<string, unknown> = {}) {
  await openDesktop(page, false, { agent_view: { ...agentView, usage: sessionUsage }, agent_tree: listing, ...responses });
  await page.evaluate(target => window.__navigation.open({ agent: target }), session);
  await expect(page.getByText("The query string now survives the redirect.")).toBeVisible();
}

async function openProject(page: Page, responses: Record<string, unknown> = {}) {
  await openDesktop(page, false, { center_home: home, ...projectPage, ...responses });
  await page.evaluate(name => window.__navigation.open({ projects: { project: name } }), projectName);
  await expect(page.locator(".pj-strip")).toBeVisible();
}

const gitItem = (repo: string, number: number, kind: string, title: string, hours: number, extra = {}) => ({ host: "example.test", repo, number, kind, title, url: `https://example.test/${repo}/${number}`, updated_at: NOW - hours * 3_600_000, authored: true, assigned: false, review_requested: false, draft: false, review: "none", checks_failing: false, labels: [], ...extra });
const gitItems = [
  gitItem("agent/plugins", 412, "pull_request", "feat: add background and foreground task switch", 3, { labels: ["plugins"] }),
  gitItem("agent/plugins", 398, "pull_request", "fix: keep a session's model when it resumes", 24, { checks_failing: true }),
  gitItem("agent/plugins", 377, "issue", "Tool calls should be shown in one place", 96),
  gitItem("docs/handbook", 88, "pull_request", "docs: a shorter README and a manual", 30),
  gitItem("docs/handbook", 85, "pull_request", "docs: sync, explained in one page", 50),
  gitItem("cli/runner", 31, "pull_request", "fix: timeouts other than the default are honoured", 48),
  gitItem("cli/runner", 14, "issue", "Exit code is lost in a pipe", 60),
  gitItem("lib/parser", 12, "issue", "Tables break on nested pipes", 168),
];

// Desktop window

test("home overview", async ({ page }) => {
  await openDesktop(page, false, { center_home: home });
  await expect(page.locator("#sec-running .bd-card").first()).toBeVisible();
  await expect(page.locator("#view .floor-scene")).toBeVisible();
  await baseline(page, "home-overview");
});

test("search palette", async ({ page }) => {
  const hit = (kind: string, id: string, title: string, detail: string) => ({ kind, id, title, detail, keys: [title.toLowerCase()] });
  const index = {
    actions: [hit("action", "new", "New example session", "")], settings: [hit("setting", "look", "Example look", "Settings")], code: [],
    projects: [hit("project", "one", "Example one", "Project"), hit("project", "two", "Example two", "Project")],
    sessions: [hit("session", "s1", "Fix the example redirect", "example/widget @ build-box")], machines: [hit("machine", "m1", "example-box", "online")],
  };
  const session = { machine_id: "m1", machine_name: "build-box", id: "s2", agent: "claude", cwd: "/srv/widget", status: "idle", external: false };
  const prompt = { ...hit("agent_session", "s2", "Tidy the example docs", "example/widget"), keys: [], session, snippet: "…rewrite the example in the README so it matches the new widget options and drop the old flags…" };
  await openDesktop(page, false, { center_home: home, center_palette_index: index, center_find_prompts: [prompt] });
  await page.getByRole("button", { name: /^Search/ }).click();
  await page.getByRole("dialog", { name: "Search" }).getByRole("combobox").fill("example");
  await page.locator(".cc-pal .it", { hasText: "Tidy the example docs" }).scrollIntoViewIfNeeded();
  await baseline(page, "palette");
});

test("start screen", async ({ page }) => {
  await openDesktop(page, false, { center_home: home });
  // The headline is drawn by lot when the screen opens; the screenshot needs the same one each run.
  await page.evaluate(() => { Math.random = () => 0; });
  await openStartForm(page);
  await expect(page.locator(".cc-pjc.centered .agc-intro h3")).toBeVisible();
  await expect(page.locator("#pane-box .floor-scene")).toBeVisible();
  await baseline(page, "start");
});

test("home PRs and issues sorted", async ({ page }) => {
  const items = gitItems.map(item => ({ ...item, opened_at: NOW - item.number * 3_600_000 }));
  const sortBy = async (kind: RegExp, label: string) => {
    await page.getByRole("button", { name: kind }).click();
    await page.getByRole("menuitemradio", { name: label }).click();
  };
  const numbers = (list: string) => page.locator(`#sec-${list} .it .num`).allTextContents();
  await openDesktop(page, false, { center_home: home, git_items: { items, hosts: [] } });
  await page.getByRole("tab", { name: /^PRs\s+5$/ }).click();
  // One list across the repositories, by latest activity until another order is picked.
  await expect.poll(() => numbers("prs")).toEqual(["#412", "#398", "#88", "#31", "#85"]);
  await baseline(page, "home-git-activity");
  await sortBy(/Sort PRs/, "Newest");
  await expect.poll(() => numbers("prs")).toEqual(["#31", "#85", "#88", "#398", "#412"]);

  await page.getByRole("tab", { name: /^Issues\s+3$/ }).click();
  await expect.poll(() => numbers("issues")).toEqual(["#12", "#14", "#377"]);
  await sortBy(/Sort issues/, "Recent activity");
  await expect.poll(() => numbers("issues")).toEqual(["#14", "#377", "#12"]);
  await sortBy(/Sort issues/, "By repository");
  await expect(page.locator("#sec-issues .pj-active")).toHaveCount(3);
});

const groups = [{ id: "g", name: "Client work", paths: ["srv/example"] }];

test("projects overview grouped", async ({ page }) => {
  await openDesktop(page, false, { center_home: home, project_groups: groups });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await expect(page.locator(".pj-box")).toHaveCount(3);
  await expect(page.locator(".pj-scene")).toHaveCount(3);
  await baseline(page, "projects-grouped");
});

test("project page", async ({ page }) => {
  await openProject(page);
  await baseline(page, "project-page");
});

/// A team of three on the project: one teammate's agent works on an issue, another's waits in review, and one asks the user.
const team = {
  team_record: { repo: "example.test/example/widget", me: "dana", pickup: true, pickup_limit: 2, asks: true, removed: [], members: [
    { login: "dana", mesh: "mesh-a", joined_at: NOW - 86_400_000 }, { login: "kim", mesh: "mesh-b", joined_at: NOW - 3_600_000 }, { login: "lee", mesh: "mesh-c", joined_at: NOW - 1_800_000 }] },
  team_cards: {
    needs_you: [{ id: "ask:a1", title: "Can someone take #52, the fee model? I'm blocked on it for #48.", lane: "needs_you", login: "kim", machine: "kim-laptop", issue: 52, pr: null, updated_at: NOW - 600_000 }],
    teammates: [
      { id: "k1", title: "Backtest the crossover", lane: "working", login: "kim", machine: "kim-laptop", issue: 47, pr: null, updated_at: NOW - 300_000 },
      { id: "l1", title: "Signal schema v2", lane: "ready_to_review", login: "lee", machine: "gpu-box", issue: null, pr: 60, updated_at: NOW - 10_800_000 },
      { id: "queued:51", title: "Funding rate cache", lane: "queued", login: "lee", machine: "gpu-box", issue: 51, pr: null, updated_at: NOW - 900_000 },
    ],
    own_queued: [{ id: "queued:53", title: "Plot export to PDF", lane: "queued", login: "dana", machine: "build-box", issue: 53, pr: null, updated_at: NOW - 600_000 }],
    online: ["kim", "lee"],
  },
  contacts: [{ mesh: "mesh-d", logins: [{ repo: "example.test/example/gadget", login: "ana" }] }],
};

test("project team", async ({ page }) => {
  await openProject(page, team);
  await page.locator(".pj-strip button").filter({ hasText: "Team" }).click();
  await expect(page.locator(".tm-members .cc-line")).toHaveCount(3);
  await baseline(page, "project-team");
});

test("terminals", async ({ page }) => {
  const terminal = (id: string, name: string, state: string) => ({ id, project: "", machine_id: machineId, machine_name: machineId, name, command: "shell", cwd: folder, state, code: state === "exited" ? 0 : null, started_at: NOW - 600_000 });
  await openDesktop(page, false, { terminals_all: [terminal("t1", "dev server", "running"), terminal("t2", "tests", "running"), terminal("t3", "build", "exited")] });
  await page.evaluate(() => window.__navigation.open("terminals"));
  await expect(page.locator(".tl-list").getByRole("button", { name: /dev server/ })).toBeVisible();
  await baseline(page, "terminals");
});

test("timeline", async ({ page }) => {
  const nowSec = Math.floor(NOW / 1000);
  const turns = [
    {
      machine_id: machineId, machine_name: machineId, session: session.id, agent: "claude",
      cwd: folder, title: session.title, at: nowSec - 180, from: "user",
      text: "Check the redirect middleware and keep the query string",
      ended_at: null, stop: null, tools: [15, 45, 90],
      questions: [{ asked: 60, answered: null }],
      steers: [{ at: 30, text: "Keep existing cookie behavior" }],
      reply: "",
    },
    {
      machine_id: "gpu-box", machine_name: "gpu-box", session: "session-2", agent: "codex",
      cwd: "/srv/example/web", title: "Fix flaky test", at: nowSec - 660, from: "user",
      text: "Stabilize the login retry test",
      ended_at: nowSec - 540, stop: "end_turn", tools: [12, 48],
      questions: [], steers: [], reply: "Fixed the retry timing and verified.",
    },
    {
      machine_id: machineId, machine_name: machineId, session: session.id, agent: "claude",
      cwd: folder, title: session.title, at: nowSec - 3 * 3600, from: "user",
      text: "Audit session cookie parsing",
      ended_at: nowSec - 3 * 3600 + 95, stop: "end_turn", tools: [20],
      questions: [], steers: [], reply: "Cookie header parsing is clean.",
    },
  ];
  await openDesktop(page, false, {
    center_home: home,
    agent_sessions: running.map(r => ({ ...r, assistant: false, persona: null })),
    agent_timeline: { turns, more: false, needs_update: [] },
    agent_view: {
      ...agentView,
      session: { ...session, question: null },
      entries: [
        { kind: "user", text: "Check the redirect middleware and keep the query string", html: "<p>Check the redirect middleware and keep the query string</p>", sent_at: nowSec - 180 },
        { kind: "agent", text: "Inspecting the redirect handler and test coverage.", html: "<p>Inspecting the redirect handler and test coverage.</p>", sent_at: nowSec - 120 },
      ],
    },
  });
  await page.evaluate(() => window.__navigation.open("timeline"));
  await expect(page.locator("#timeline").getByText("Check the redirect middleware and keep the query string")).toBeVisible();
  await expect(page.locator("#pane-box").getByText("Inspecting the redirect handler and test coverage.")).toBeVisible();
  await baseline(page, "timeline");
});

const settingsResponses = { settings: { name: machineId, version: "0.9.0", autostart: false, agent_notices: false, forge_notices: false, developer: false }, list_machines: [], list_credentials: [], list_github_accounts: [], skill_sync_get: true, project_sync_get: true, docker_containers_get: true, tool_updates_get: true, dictation_settings_get: { enabled: true, model: null } };
test("per-model routing cards reorder by drag and by arrow keys", async ({ page }) => {
  const rule = (model: string) => ({ model, inherits_compaction: true, enabled: true, tokens: null, quantizations: [], only: null });
  const models = ["openrouter:v/a", "openrouter:v/b", "openrouter:v/c"].map(rule);
  await openDesktop(page, false, { ...settingsResponses, flsh_settings_get: { ...EMPTY, models } });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("navigation", { name: "Settings pages" }).getByRole("button", { name: "Agents", exact: true }).click();
  await settings.getByRole("tab", { name: "Configuration", exact: true }).click();
  const names = settings.locator("#set-agent-overview .fl-model-val");
  await expect(names).toHaveText(["openrouter:v/a", "openrouter:v/b", "openrouter:v/c"]);

  const first = settings.getByRole("button", { name: "Move model 1" });
  await first.scrollIntoViewIfNeeded();
  const from = await first.boundingBox(), to = await settings.getByRole("button", { name: "Move model 3" }).boundingBox();
  if (!from || !to) throw new Error("no grip");
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2, to.y + 40, { steps: 8 });
  await page.mouse.up();
  await expect(names).toHaveText(["openrouter:v/b", "openrouter:v/c", "openrouter:v/a"]);

  await settings.getByRole("button", { name: "Move model 3" }).press("ArrowUp");
  await expect(names).toHaveText(["openrouter:v/b", "openrouter:v/a", "openrouter:v/c"]);
  await expect(settings.getByRole("button", { name: "Move model 2" })).toBeFocused();
  await expect(settings.getByRole("button", { name: "Save", exact: true })).toBeEnabled();
});

const agentAccountResponses = {
  ...settingsResponses,
  agent_accounts: { claude: null, codex_key: null, machines: [
    { id: "build-box", name: "build-box", online: true, claude: true, codex: false, claude_sessions: 0, codex_signed_in: null },
    { id: "test-box", name: "test-box", online: true, claude: true, codex: false, claude_sessions: 0, codex_signed_in: null },
    { id: "offline-box", name: "offline-box", online: false, claude: true, codex: false, claude_sessions: 0, codex_signed_in: null },
  ], named: [
    { agent: "claude", name: "Work", token: { last4: "4a2f", created_at: 0, unreadable: false } },
  ] },
  list_machines: [
    { ...machine("build-box", "build-box", true, 0), env: { logins: [{ tool: "claude", signed_in: true, account: "you@example.com" }, { tool: "agy", signed_in: true, account: null }] } },
    { ...machine("test-box", "test-box", true, 0), env: { logins: [{ tool: "claude", signed_in: false, account: null }, { tool: "agy", signed_in: false, account: null }] } },
  ],
};
test("settings codex", async ({ page }) => {
  const codex = {
    agent: "codex", installed: true, runnable: true, version: "0.169.0", latest: null, program: "codex-acp", home_var: "CODEX_HOME", home_default: "~/.codex",
    sign_in: { state: "signed_in", account: null, plan: null, last4: null }, install: null,
    settings: { enabled: true, program: "", home: "", args: [], env: [] },
  };
  await openDesktop(page, false, {
    ...settingsResponses,
    list_machines: [machine("build-box", "build-box", true, 0)],
    agent_harnesses: { machine_id: "build-box", machine_name: "build-box", checked_at: null, harnesses: [codex] },
    harness_settings_all: [], harness_compact: null, harness_model_compacts: [], harness_default_model: null, harness_driver: "direct", agent_models: null,
  });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  const nav = settings.getByRole("navigation", { name: "Settings pages" });
  await nav.getByRole("button", { name: "Agents", exact: true }).click();
  await settings.getByRole("tab", { name: "Configuration", exact: true }).click();
  await settings.locator('#set-agent-overview [data-sub="agent:codex"]').click();
  await expect(settings.getByRole("button", { name: "Direct", exact: true })).toHaveAttribute("aria-pressed", "true");
  await expect(settings.getByText("Direct runs the codex CLI without the npm adapter. New sessions use it.")).toBeVisible();
  await expect(settings.locator(".hv-pick .dropdown-trigger")).toBeAttached();
  await baseline(page, "settings-codex");
});

test("settings-first", async ({ page }) => {
  await openDesktop(page, false, settingsResponses);
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Settings" }).getByRole("navigation", { name: "Settings pages" })).toBeVisible();

  await baseline(page, "settings-first");
});

// Agent session

test("agent session transcript", async ({ page }) => {
  const summary = "The redirect now preserves the query string.";
  const entries = [{ kind: "other", text: `[conversation compacted]\n${summary}` }, ...transcript];
  await openAgent(page, { agent_view: { ...agentView, usage: sessionUsage, entries } });
  const marker = page.getByText("Context summarized", { exact: true });
  await expect(marker).toBeVisible();
  await expect(page.getByText(summary, { exact: true })).toBeHidden();
  await expect(page.locator("#agconv .floor-scene")).toBeVisible();
  await baseline(page, "agent-transcript");
  await marker.click();
  await expect(page.getByText(summary, { exact: true })).toBeVisible();
});

test("agent files", async ({ page }) => {
  await openAgent(page);
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await expect(page.locator('[data-fpath="README.md"]')).toBeVisible();
  await baseline(page, "agent-files");
});

test("agent changes", async ({ page }) => {
  await openAgent(page);
  await page.getByRole("tab", { name: "Changes", exact: true }).click();
  await expect(page.locator('.dv-file[data-path="sample.ts"]')).toBeVisible();
  await baseline(page, "agent-changes");
});

test("a choice question reads left to right, cancels, and holds its call as waiting", async ({ page }) => {
  const long = "Move every inline test module to its own tests file next to its module, with no tests directory at all";
  const question = { id: 2, text: "Where should the tests go?", detail: null, options: [{ id: "a", name: long, allow: false }, { id: "b", name: "Leave them", allow: false }] };
  const entries = [...transcript, { kind: "tool", text: "AskUserQuestion: Where should the tests go? [in_progress]" }];
  await openAgent(page, { agent_view: { ...agentView, entries, session: { ...session, status: "asking", question } }, agent_steer: [] });

  const answers = page.locator(".dcoder .q .dups .dbtn");
  await expect(answers).toHaveCount(3);
  await expect(page.locator(".dcoder .q .dbtn.warn")).toHaveCount(0);
  await expect(answers.first()).toHaveCSS("text-align", "start");
  const held = page.locator(".dcoderen.tool").filter({ hasText: "AskUserQuestion" });
  await expect(held.locator(".mk [title='Waiting for you']")).toBeVisible();
  await expect(held.locator(".rm")).toBeEmpty();

  await page.getByRole("button", { name: "Cancel ⌘." }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_steer").map(c => c.args))).toContainEqual(expect.objectContaining({ session: "notice-one", steer: "cancel" }));
});

// Popovers

test("notices popover", async ({ page }) => {
  const session = (id: string, agent: string) => ({ agent: { machine_id: "m1", machine_name: machineId, id, agent, cwd: "/srv/widget", status: "idle", external: false } });
  const note = (id: string, kind: string, title: string, text: string, ago: number, target: object | null, html = "") => ({ id, at: NOW - ago, kind, title, text, html, source: machineId, read: false, done: false, target, allow_deny: true });
  await openDesktop(page, false, { notes_list: [
    note("first", "finished", "example/widget: Tidy the docs", "Rewrote the **README** example for `--compact`.", 60_000, session("s1", "codex"), "Rewrote the <strong>README</strong> example for <code>--compact</code>."),
    note("second", "asks", "example/widget: Fix the login", "Run cargo test -p widget?", 120_000, session("s2", "claude")),
    note("third", "offline", `${machineId} is offline`, "", 3_600_000, null),
  ] });
  await page.getByRole("button", { name: /Notifications/ }).click();
  await expect(page.locator('.nt-row[data-id="third"]')).toBeVisible();
  await baseline(page, "notices");
});

// Tray bar

const barRows = [
  { ...agentRow("asks", "Asks a question", "asking", 600_000), agent: "claude", question: { id: 1, text: "Run cargo test?", detail: "cargo test", options: [{ id: "allow", name: "Allow", allow: true }] } },
  agentRow("done", "Finished turn", "idle", 300_000),
  agentRow("runs", "Still running", "working", 30_000),
  agentRow("old", "Old idle work", "idle", 60_000),
];

async function openBar(page: Page) {
  const done = { id: "n1", kind: "finished", title: "Codex finished", text: "Done", source: machineId, at: NOW, read: false, done: false, target: { agent: barRows[1] } };
  await openDesktop(page, false, { agent_sessions: barRows, notes_list: [done], session_moves: [], agent_tree: listing, agent_view: { ...agentView, session: barRows[0], usage: sessionUsage } });
  await page.goto("https://app.test/index.html");
  await expect(page.locator("#bar")).toBeAttached();
  await page.evaluate(() => window.__navigation.emit("bar-shown", null));
  await expect(page.locator("#wtlist [role=option]")).toHaveCount(4);
}

test("bar session", async ({ page }) => {
  await openBar(page);
  await page.keyboard.press("Enter");
  await expect(page.locator("#agmsg")).toBeFocused();
  await expect(page.getByText("The query string now survives the redirect.")).toBeVisible();
  await baseline(page, "bar-session");
});

// Phone layout

test("phone home", async ({ page }) => {
  await page.setViewportSize(PHONE);
  await openDesktop(page, false, { center_home: home });
  await expect(page.locator("body")).toHaveClass(/mobile/);
  await expect(page.locator("#sec-running .bd-card").first()).toBeVisible();
  await baseline(page, "phone-home");
});

test("phone settings", async ({ page }) => {
  await page.addInitScript(() => { Reflect.set(window, "__BEEP_PHONE__", true); });
  await page.setViewportSize(PHONE);
  await openDesktop(page, false, { ...agentAccountResponses, center_home: home, mobile_paired: true });
  await page.locator("#main").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await expect(settings.getByRole("button", { name: "Report…" })).toBeVisible();
  await baseline(page, "phone-settings");
  await settings.getByRole("button", { name: "Agents", exact: true }).click();
  await expect(settings.getByRole("button", { name: "Agents", exact: true })).toHaveAttribute("aria-current", "true");
  await baseline(page, "phone-settings-agent-accounts");
  // A phone has no Esc: the sheet closes with its own button.
  await settings.getByRole("button", { name: "Close", exact: true }).click();
  await expect(settings).toBeHidden();
});

test("phone projects", async ({ page }) => {
  await page.setViewportSize(PHONE);
  await openDesktop(page, false, { center_home: home });
  await page.getByRole("navigation", { name: "Sections" }).getByRole("button", { name: "Projects", exact: true }).click();
  await expect(page.locator(".pj-card")).toHaveCount(3);
  await baseline(page, "phone-projects");
});

test("phone agents", async ({ page }) => {
  const agentSessions = [
    { ...barRows[0], place: { folder: "/srv/example/widget/.worktrees/login-redirect", main: "/srv/example/widget", linked: true, branch: "login-redirect", origin: "https://example.test/example/widget.git" } },
    ...barRows.slice(1),
  ];
  await page.setViewportSize(PHONE);
  await openDesktop(page, false, { center_home: home, agent_sessions: agentSessions });
  await page.getByRole("navigation", { name: "Sections" }).getByRole("button", { name: "Agents", exact: true }).click();
  await expect(page.locator("[data-agi]")).toHaveCount(agentSessions.length);
  await baseline(page, "phone-agents");
});

/// The first launch on a computer that is alone in its mesh.
async function openFirstRun(page: Page) {
  const env = { os: "macos", os_version: "macOS 26", arch: "aarch64", hostname: "build-box", cpus: 8, memory_mb: 16384, home: "/Users/me", avds: [], gpus: [], tools: [{ name: "git", version: "2.50.1" }, { name: "node", version: "25.9.0" }, { name: "claude", version: "2.1.0" }], logins: [] };
  await openDesktop(page, false, { center_home: home, list_machines: [{ ...machine(machineId, machineId, true, 0), env }] });
  await page.evaluate(() => window.__navigation.setStorage("beep.firstRunDone", null));
  await page.reload();
  await page.waitForFunction(() => window.__navigation.ready());
  await expect(page.getByRole("dialog", { name: "First run" })).toBeVisible();
}

test("first run", async ({ page }) => {
  await openFirstRun(page);
  await baseline(page, "first-run");
});

test("new project repository settings", async ({ page }) => {
  const forge = { host: "github", github: true, owners: ["example"], error: null };
  await openDesktop(page, false, { center_home: home, project_forges: [forge] });
  await page.locator("#side").getByRole("button", { name: "Add a project", exact: true }).click();
  await page.getByRole("dialog").getByRole("button", { name: "New project", exact: true }).click();
  const sheet = page.getByRole("dialog", { name: "New project" });
  const owner = sheet.getByRole("group", { name: "Account or organization" });
  const visibility = sheet.getByRole("group", { name: "Visibility" });
  await expect(owner.getByRole("button", { name: "example" })).toBeVisible();
  await expect(visibility.getByRole("button", { name: "Private" })).toHaveAttribute("aria-pressed", "true");
  const left = await owner.boundingBox();
  const right = await visibility.boundingBox();
  expect(left && right && left.x + left.width < right.x && left.y === right.y).toBe(true);
  await baseline(page, "new-project", ".np-sheet");
});

test("agent split session", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const widgetFolder = `/srv/${projectName}`;
  const first = { ...session, cwd: widgetFolder };
  const other = { ...agentRow("notice-two", "Update the changelog", "idle", 600_000, widgetFolder), agent: "claude", assistant: false, persona: null };
  const firstView = { ...agentView, session: { ...first, question: null }, usage: sessionUsage };
  const otherView = { ...agentView, session: { ...other, question: null }, entries: [{ kind: "agent", text: "Changelog updated for 0.9.0." }] };
  await openDesktop(page, false, {
    center_home: { ...home, running: [first, other] },
    agent_sessions: [first, other],
    project_sessions: [first, other],
    agent_views: { "notice-one": firstView, "notice-two": otherView },
    agent_tree: listing,
  });
  await page.evaluate(target => window.__navigation.open({ agent: target }), first);
  await expect(page.getByText("The query string now survives the redirect.")).toBeVisible();
  await showSide(page);
  await page.locator("#rail .pj-li").filter({ hasText: "Update the changelog" }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Open beside" }).click();
  await expect(page.locator("#agpane-right .agsplit")).toContainText("Changelog updated for 0.9.0.");
  await baseline(page, "agent-split-session");
});
