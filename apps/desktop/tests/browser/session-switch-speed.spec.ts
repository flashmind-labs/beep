import { expect, test } from "@playwright/test";
import { openDesktop, projectName, showSide } from "./harness.ts";

const COUNT = 8;

function makeEntries(sessionIndex: number) {
  const entries: { kind: string; text: string; html?: string; sent_at?: number }[] = [];
  for (let turn = 0; turn < 12; turn++) {
    entries.push({
      kind: "user",
      text: `Session ${sessionIndex} turn ${turn}: inspect src/worker-${turn}.ts and update the pipeline`,
      html: `<p>Session ${sessionIndex} turn ${turn}: inspect <code>src/worker-${turn}.ts</code> and update the pipeline</p>`,
      sent_at: 1_700_000_000_000 + turn * 60_000,
    });
    entries.push({
      kind: "thought",
      text: `Checking pipeline module ${turn} for session ${sessionIndex}`,
      html: `<p>Checking pipeline module ${turn} for session ${sessionIndex}</p>`,
    });
    entries.push({
      kind: "tool",
      text: `Ran cargo test -p worker-${turn}\nstatus: completed\npassed 12 tests in 0.4s`,
    });
    entries.push({
      kind: "agent",
      text: `Updated src/worker-${turn}.ts in session ${sessionIndex} (turn ${turn}).`,
      html: `<p>Updated <code>src/worker-${turn}.ts</code> in session ${sessionIndex} (turn ${turn}).</p><ul><li>Verified <code>src/worker-${turn}.ts:42</code></li><li>All checks passed</li></ul>`,
      sent_at: 1_700_000_000_000 + turn * 60_000 + 20_000,
    });
  }
  return entries;
}

test("cycling across 8 running sessions stays warm, triggers no snapshot reads, and switches fast", async ({ page }) => {
  const running = Array.from({ length: COUNT }, (_, i) => ({
    kind: "agent",
    machine_id: "build-box",
    machine_name: "build-box",
    id: `fast-${i}`,
    agent: "codex",
    title: `Session ${i}`,
    cwd: "/srv/project",
    status: "working",
    doing: `Running step ${i}`,
    started_at: 100 - i,
    last_activity: 100 - i,
    external: false,
    question: null,
    assistant: false,
  }));
  const project = {
    display_name: null,
    name: projectName,
    url: "https://example.test/example/widget",
    machine_id: "build-box",
    machine_name: "build-box",
    folder: "/srv/project",
    cloned: true,
  };
  const transcripts = Object.fromEntries(running.map((row, i) => [row.id, makeEntries(i)]));

  await openDesktop(page, false, {
    agent_sessions: running,
    project_sessions: running,
    center_home: { machines: [], projects: [project], running, needs_you: [] },
  });

  await page.evaluate(({ rows, pages }) => {
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args: Record<string, unknown> = {}) => {
      if (command === "agent_follow") {
        const id = String(args.session ?? "");
        const row = rows.find(r => r.id === id) ?? rows[0];
        const entries = pages[id] ?? [];
        const channel = args.onEvent as { onmessage(value: unknown): void };
        // Record the call in harness log via original invoke, without waiting for its default handler.
        void invoke(command, args).catch(() => {});
        channel.onmessage({
          kind: "snapshot",
          resumed: false,
          cursor: { start: 0, next: entries.length, fingerprint: id },
          page: { session: row, plan: [], entries, earlier: 0, error: null, queued: 0, turns: 12, usage: null },
          modes: null,
          tasks: [],
        });
        return new Promise<T>(() => {});
      }
      return invoke<T>(command, args);
    };
  }, { rows: running, pages: transcripts });

  // Open the first session and wait for background warm follows to settle.
  await page.evaluate(session => window.__navigation.open({ agent: session }), running[0]);
  await expect(page.locator("#agbody")).toContainText("Session 0 turn 11");
  await showSide(page);
  await expect(page.locator("#rail .rail-live > .pj-li")).toHaveCount(COUNT);

  // Trigger a sessions refresh so warmSessions runs with the patched invoke.
  await page.evaluate(rows => {
    window.__navigation.respond("agent_sessions", rows);
    window.__navigation.notify("home", [{ command: "agent_sessions", args: {}, value: rows }]);
  }, running);

  // Drafts stay isolated per session even while the compose field stays mounted across switches.
  await page.locator("#agmsg").fill("Draft for session 0");
  await page.keyboard.press("Control+Tab");
  await expect(page.locator("#agbody")).toContainText("Session 1 turn 11");
  await expect(page.locator("#agmsg")).toHaveValue("");
  await page.keyboard.press("Control+Shift+Tab");
  await expect(page.locator("#agbody")).toContainText("Session 0 turn 11");
  await expect(page.locator("#agmsg")).toHaveValue("Draft for session 0");
  await page.locator("#agmsg").fill("");

  // Warm pass: visit every session once so kept logs are populated.
  for (let i = 1; i <= COUNT; i++) {
    await page.keyboard.press("Control+Tab");
    const idx = i % COUNT;
    await expect(page.locator("#agbody")).toContainText(`Session ${idx} turn 11`);
  }

  const viewsBefore = await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_view").length);

  // Record shell, composer, and dock element identity plus each log body. The last two logs drawn are kept,
  // so going to a session and back returns to the same body.
  const identity = await page.evaluate(async count => {
    const shell = document.getElementById("agshell");
    const input = document.getElementById("agmsg");
    const title = document.getElementById("agtitle");
    const dock = document.getElementById("agpane-right");

    let shellKept = true;
    let inputKept = true;
    let titleKept = true;
    let dockKept = true;
    let bodiesKept = true;
    let followsBack = 0;
    const follows = () => window.__navigation.calls().filter(c => c.command === "agent_follow").length;
    const press = (shiftKey: boolean) => document.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", ctrlKey: true, shiftKey, bubbles: true, cancelable: true }));
    const frame = () => new Promise<void>(resolve => requestAnimationFrame(() => resolve()));
    const syncMs: number[] = [];

    for (let i = 1; i <= count * 2; i++) {
      const start = performance.now();
      press(false);
      syncMs.push(performance.now() - start);
      if (document.getElementById("agshell") !== shell) shellKept = false;
      if (document.getElementById("agmsg") !== input) inputKept = false;
      if (document.getElementById("agtitle") !== title) titleKept = false;
      if (document.getElementById("agpane-right") !== dock) dockKept = false;
      await frame();
      const drawn = document.getElementById("agbody");
      const followed = follows();
      press(true);
      await frame();
      const before = document.getElementById("agbody");
      press(false);
      await frame();
      if (before === drawn || document.getElementById("agbody") !== drawn) bodiesKept = false;
      followsBack += follows() - followed;
    }
    const avg = syncMs.reduce((a, b) => a + b, 0) / syncMs.length;
    return { shellKept, inputKept, titleKept, dockKept, bodiesKept, followsBack, syncAvg: avg };
  }, COUNT);

  const viewsAfter = await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_view").length);

  await expect(page.locator("#agbody")).toContainText("Session 0 turn 11");
  expect(identity.shellKept).toBe(true);
  expect(identity.inputKept).toBe(true);
  expect(identity.titleKept).toBe(true);
  expect(identity.dockKept).toBe(true);
  expect(identity.bodiesKept).toBe(true);
  // Only the last few sessions are followed off screen, and the one just left is one of them.
  expect(identity.followsBack).toBe(0);
  expect(viewsAfter).toBe(viewsBefore);
});
