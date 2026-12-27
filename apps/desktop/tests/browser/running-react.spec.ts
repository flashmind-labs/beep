import { expect, test } from "@playwright/test";
import { allowSelection, openDesktop } from "./harness.ts";

test("running process rows retain focus through updates and stop safely", async ({ page }) => {
  await openDesktop(page, true);
  const process = (pid: number, command: string) => ({ pid, command, started_at: 1, ports: [], left_group: false, parent: 0, pages: [] });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.evaluate(rows => window.__navigation.processes(rows), [process(41, "first process"), process(42, "second process")]);
  await page.getByRole("tab", { name: /Running/ }).click();
  const first = page.locator(".agrunningrow").filter({ hasText: "first process" });
  const stop = first.getByRole("button", { name: "Stop", exact: true });
  await expect(stop).toBeVisible();
  await stop.focus();
  await stop.evaluate(element => { element.dataset.identity = "kept"; });
  await page.evaluate(rows => window.__navigation.processes(rows), [process(41, "first process"), process(42, "updated process")]);
  await expect(page.locator(".agrunningrow").filter({ hasText: "updated process" })).toBeVisible();
  await expect(stop).toHaveAttribute("data-identity", "kept");
  await expect(stop).toBeFocused();
  await first.locator("[data-whole]").click();
  await expect(first).toHaveClass(/whole/);
  await allowSelection(page);
  await first.locator("b").evaluate(element => { const range = document.createRange(); range.selectNodeContents(element); const selection = document.getSelection(); selection?.removeAllRanges(); selection?.addRange(range); });
  await expect.poll(() => page.evaluate(() => document.getSelection()?.toString())).toBe("first process");
  await page.evaluate(rows => window.__navigation.processes(rows), [process(41, "first process"), process(42, "newer process")]);
  await expect(page.locator(".agrunningrow").filter({ hasText: "newer process" })).toBeVisible();
  await expect.poll(() => page.evaluate(() => document.getSelection()?.toString())).toBe("first process");
  await page.evaluate(() => document.getSelection()?.removeAllRanges());
  await page.evaluate(() => window.__navigation.hold("agent_stop_process"));
  await stop.click();
  await expect(first.getByRole("button", { name: "Stopping…" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Stop all" })).toBeDisabled();
  await page.evaluate(() => window.__navigation.release("agent_stop_process"));
  await expect(first).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().find(call => call.command === "agent_stop_process")?.args)).toEqual({ machineId: "build-box", session: "notice-one", pid: 41 });
  await page.evaluate(() => window.__navigation.open("home"));
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.getByRole("tab", { name: /Running/ }).click();
  await expect(page.locator(".agrunningrow").filter({ hasText: "newer process" })).toBeVisible();
});

test("the last process list shows at once when a session opens again, with no read", async ({ page }) => {
  await openDesktop(page, true);
  const agent = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false };
  await page.evaluate(value => window.__navigation.open({ agent: value }), agent);
  await page.evaluate(() => window.__navigation.processes([{ pid: 41, command: "first process", started_at: 1, ports: [], left_group: false, parent: 0, pages: [] }]));
  await page.getByRole("tab", { name: /Running/ }).click();
  await expect(page.getByText("first process")).toBeVisible();
  // Another conversation takes the pane and the topic is dropped; the node sends nothing when this one returns.
  await page.evaluate(() => { window.__navigation.quietNode(true); });
  await page.evaluate(value => window.__navigation.open({ agent: value }), { ...agent, id: "notice-two" });
  await expect(page.getByText("first process")).toHaveCount(0);
  await page.evaluate(value => window.__navigation.open({ agent: value }), agent);
  await page.getByRole("tab", { name: /Running/ }).click();
  await expect(page.getByText("first process")).toBeVisible();
  await page.evaluate(() => window.__navigation.processes([{ pid: 42, command: "second process", started_at: 1, ports: [], left_group: false, parent: 0, pages: [] }]));
  await expect(page.getByText("second process")).toBeVisible();
  await expect(page.getByText("first process")).toHaveCount(0);
});

test("a container the session started shows as a row with its page and stops", async ({ page }) => {
  await openDesktop(page, true);
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  const container = { id: "c0ffee", name: "web-1", image: "nginx:latest", started_at: 1, ports: [5432, 8080], pages: [8080] };
  await page.evaluate(value => window.__navigation.processes([], "notice-one", value), [container]);
  await page.getByRole("tab", { name: /Running/ }).click();
  const row = page.locator(".agrunningrow").filter({ hasText: "web-1" });
  await expect(row).toContainText("Docker · nginx:latest");
  await expect(row.locator("[data-port]").first()).toHaveText(":8080");
  await expect(page.getByRole("button", { name: "Open :8080" })).toBeVisible();
  await page.evaluate(() => window.__navigation.hold("agent_stop_container"));
  await row.getByRole("button", { name: "Stop", exact: true }).click();
  await expect(row.getByRole("button", { name: "Stopping…" })).toBeDisabled();
  await page.evaluate(() => window.__navigation.release("agent_stop_container"));
  await expect(row).toHaveCount(0);
});

test("idle session drops its process subscription after an empty snapshot and resumes when working", async ({ page }) => {
  const idle = { kind: "agent" as const, machine_id: "build-box", machine_name: "build-box", id: "idle-one", agent: "codex", title: "Idle session", cwd: "/srv/project", status: "idle" as const, doing: null, started_at: 1, last_activity: 1, external: false, question: null, assistant: false };
  await openDesktop(page, false, {
    agent_sessions: [idle],
    agent_view: { session: idle, plan: [], entries: [], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 0, usage: null },
  });
  const watchedTopics = () => page.evaluate(() => {
    const calls = window.__navigation.calls().filter(c => c.command === "mesh_watch" || c.command === "mesh_topics");
    const last = calls.at(-1)?.args.topics;
    return Array.isArray(last) ? last.map((t: { topic?: string }) => t.topic) : [];
  });

  await page.evaluate(value => window.__navigation.open({ agent: value }), idle);
  await expect.poll(watchedTopics).toContain("processes.idle-one");

  await page.evaluate(() => window.__navigation.processes([], "idle-one"));
  await expect.poll(watchedTopics).not.toContain("processes.idle-one");

  await page.evaluate(row => {
    window.__navigation.respond("agent_sessions", [row]);
    window.__navigation.notify("home", [{ command: "agent_sessions", value: [row] }]);
  }, { ...idle, status: "working" });
  await expect.poll(watchedTopics).toContain("processes.idle-one");
});

test("loopback links in a session reply forward their port before opening", async ({ page }) => {
  const session = { kind: "agent" as const, machine_id: "build-box", machine_name: "build-box", id: "link-one", agent: "codex", title: "Link test", cwd: "/srv/project", status: "working" as const, doing: null, started_at: 1, last_activity: 1, external: false, question: null, assistant: false };
  const view = {
    session,
    plan: [],
    entries: [
      {
        kind: "agent",
        text: "Running at http://127.0.0.1:8130/api/health and docs at https://example.com/docs.",
        html: '<p>Running at <a href="http://127.0.0.1:8130/api/health" rel="noopener noreferrer">http://127.0.0.1:8130/api/health</a> and docs at <a href="https://example.com/docs" rel="noopener noreferrer">https://example.com/docs</a>.</p>',
      },
    ],
    earlier: 0,
    error: null,
    queued: 0,
    queued_messages: [],
    turns: 1,
    usage: null,
  };
  await openDesktop(page, false, {
    agent_sessions: [session],
    agent_view: view,
    agent_views: { "link-one": view },
    machine_forward_port: 49152,
  });

  await page.evaluate(value => window.__navigation.open({ agent: value }), session);
  await page.getByRole("link", { name: "http://127.0.0.1:8130/api/health" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "machine_forward_port").map(c => c.args))).toEqual([{ machineId: "build-box", port: 8130 }]);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "open_url").map(c => c.args))).toEqual([{ url: "http://127.0.0.1:49152/api/health" }]);

  await page.getByRole("link", { name: "https://example.com/docs" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "open_url").map(c => c.args))).toEqual([
    { url: "http://127.0.0.1:49152/api/health" },
    { url: "https://example.com/docs" },
  ]);
  expect(await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "machine_forward_port").length)).toBe(1);
});
