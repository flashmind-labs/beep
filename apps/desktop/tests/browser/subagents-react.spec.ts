import { expect, test } from "@playwright/test";
import { exampleSession, openDesktop, openExample } from "./harness.ts";

test("Antigravity shows native and Beep children and opens the native transcript", async ({ page }) => {
  const parent = exampleSession({ agent: "agy", title: "Parent session", status: "idle" as const, question: null });
  const child = { ...parent, id: "subagent:agy:native-child", title: "Review fixtures", status: "working", external: true };
  const view = { plan: [], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null };
  // One that ended and left the list: only the parent's family has it.
  const finished = { ...parent, id: "finished-child", agent: "codex", title: "Write the docs", status: "ended", parent: { machine_id: parent.machine_id, id: parent.id, key: "" }, tokens: 12_400, turns: 1 };
  await openDesktop(page, false, { agent_family: { agents: [finished], more: false, needs_update: [] }, agent_views: {
    [finished.id]: { ...view, session: finished, entries: [{ kind: "agent", text: "The docs are written." }] },
    [parent.id]: { ...view, session: parent, entries: [
      { kind: "user", text: "Check the tests and the docs" },
      { kind: "tool", text: "Review fixtures [in_progress]\n[steps] 1\n[agent] self\n[session] subagent:agy:native-child" },
      { kind: "tool", text: "Check the docs [completed]\n[steps] 0\n[child] linked-child@build-box working key-1" },
    ] },
    [child.id]: { ...view, session: child, entries: [{ kind: "agent", text: "I found the fixture." }] },
  } });

  await page.evaluate(agent => window.__navigation.open({ agent }), parent);
  await expect(page.locator(".dsubgrp").getByRole("button", { name: /Review fixtures/ })).toContainText("working");
  await page.getByRole("tab", { name: /Subagents/ }).click();
  const pane = page.locator(".agpview.subs");
  await expect(pane).toMatchAriaSnapshot(`
    - button /Review fixtures.*working/
    - button /Check the docs.*working/
    - button /Write the docs.*done · 12K tok/
  `);
  await pane.getByRole("button", { name: /Review fixtures/ }).click();
  await expect(page.getByText("I found the fixture.")).toBeVisible();

  // Back goes to the parent, then to the page that opened it.
  const back = page.getByRole("button", { name: "Back", exact: true });
  await back.click();
  await expect(page.getByText("Check the tests and the docs")).toBeVisible();
  await expect(page.getByText("I found the fixture.")).toBeHidden();
  // The finished one opens too.
  await page.getByRole("tab", { name: /Subagents/ }).click();
  await expect(pane).toMatchAriaSnapshot(`
    - button /Review fixtures/
    - button /Check the docs/
    - button /Write the docs/
  `);
  await expect(pane.getByRole("button", { name: /Review fixtures/ })).toHaveCount(1);
  await pane.getByRole("button", { name: /Write the docs/ }).click();
  await expect(page.getByText("The docs are written.")).toBeVisible();
  await back.click();
  await expect(page.locator("#title")).toHaveText("Home");
});

test("a child started after the list was pushed is waited for through pushes that do not list it", async ({ page }) => {
  await openDesktop(page, false, {
    agent_view: { entries: [{ kind: "user", text: "Check" }, { kind: "tool", text: "Inspect first [completed]\n[steps] 0\n[child] first@build-box working key-1" }] },
  });
  await openExample(page);
  const kid = page.locator(".dsubgrp").locator('[data-kid="first@build-box"]');
  await expect(kid).toContainText("Inspect first");
  const row = (id: string, title: string) => ({ kind: "agent", machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title, cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false, question: null });
  const push = (rows: unknown[]) => page.evaluate(value => window.__navigation.notify("home", [{ command: "agent_sessions", args: {}, value }]), rows);

  await kid.locator("[data-kidstop]").click();
  // A push that retitles another session does not list the child: the wait goes on.
  await push([row("notice-one", "Renamed")]);
  await expect(page.getByText("That agent's session is no longer on its machine.")).toHaveCount(0);
  await push([row("notice-one", "Renamed"), row("first", "Child")]);
  await expect.poll(async () => (await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_steer").length))).toBe(1);
  await expect(page.getByText("That agent's session is no longer on its machine.")).toHaveCount(0);
});

test("subagent inline summary renders formatted Markdown and keeps empty fallback", async ({ page }) => {
  await openDesktop(page, false, {
    agent_view: {
      entries: [
        { kind: "user", text: "Investigate" },
        {
          kind: "tool",
          text: "Read-only investigation [completed]\n[steps] 4\n[agent] explorer\n## Cause\n\nFound **OOM** in `src/main.rs:42`.\n\n```sh\ncargo test\n```",
          html: "<h2>Cause</h2>\n<p>Found <strong>OOM</strong> in <code>src/main.rs:42</code>.</p>\n<pre><code class=\"language-sh\">cargo test\n</code></pre>\n",
        },
        {
          kind: "tool",
          text: "Silent worker [completed]\n[steps] 1\n[agent] explorer",
        },
      ],
    },
  });
  await page.evaluate(() => {
    window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "idle", doing: null, started_at: 1, last_activity: 1, external: false } });
  });

  const group = page.locator(".dsubgrp");
  await group.getByRole("button", { name: /Read-only investigation/ }).click();
  const res = group.locator(".res.md");
  await expect(res.locator("h2")).toHaveText("Cause");
  await expect(res.locator("strong")).toHaveText("OOM");
  await expect(res.locator('code.fref[data-file="src/main.rs:42"]')).toBeVisible();
  await expect(res.locator("pre.dcode .dcopy")).toBeAttached();
  const styles = await res.evaluate(el => ({
    display: getComputedStyle(el).display,
    whiteSpace: getComputedStyle(el).whiteSpace,
    fits: el.scrollWidth <= el.clientWidth + 1,
  }));
  expect(styles).toEqual({ display: "block", whiteSpace: "normal", fits: true });

  await group.getByRole("button", { name: /Silent worker/ }).click();
  await expect(group.locator(".res:not(.md)")).toHaveText("The agent has not provided a readable conversation yet.");

  await page.getByRole("tab", { name: /Subagents/ }).click();
  const paneRes = page.locator(".agpview.subs .res.md");
  await expect(paneRes.locator("h2")).toHaveText("Cause");
  await expect(paneRes.locator("strong")).toHaveText("OOM");
});

test("running native subagent opens with brief and grouped steps, and stays at bottom of parent turn", async ({ page }) => {
  const parent = exampleSession({ agent: "agy", title: "Parent session", status: "working" as const, question: null, subagents: 1 });
  const child = { ...parent, id: "subagent:agy:native-brief", title: "Inspect protocol", status: "working", external: true, subagents: 0 };
  const view = { plan: [], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null };
  await openDesktop(page, false, { agent_views: {
    [parent.id]: { ...view, session: parent, entries: [
      { kind: "user", text: "Check the protocol" },
      {
        kind: "tool",
        text: "Inspect protocol [in_progress]\n[steps] 3\n[agent] research\n[session] subagent:agy:native-brief",
        tool: { name: "invoke_subagent", input: '{"Prompt":"Audit wire fields in crates/proto and report gaps."}', input_truncated: false, result: null, result_truncated: false, omitted: false, call: 1 },
      },
      { kind: "tool", text: "read_file: /srv/project/src/lib.rs [completed]" },
      { kind: "tool", text: "run_command: cargo check [in_progress]" },
    ] },
    [child.id]: { ...view, session: child, entries: [
      { kind: "tool", text: "read_file: /srv/project/crates/proto/src/lib.rs [completed]" },
      { kind: "tool", text: "read_file: /srv/project/crates/proto/src/wire.rs [completed]" },
      { kind: "tool", text: "grep_search: MessagePack [in_progress]" },
    ] },
  } });

  await page.evaluate(agent => window.__navigation.open({ agent }), parent);
  // Active subagent renders after the parent's later tool rows while the turn runs.
  const bodyText = await page.locator("#agbody").innerText();
  expect(bodyText.indexOf("cargo check")).toBeLessThan(bodyText.indexOf("Inspect protocol"));

  await page.locator(".dsubgrp [data-native]").click();
  await expect(page.locator(".dbrief")).toContainText("Audit wire fields in crates/proto and report gaps.");
  await expect(page.locator('button[data-run="0"]')).toContainText("Read 2 files");
  await expect(page.locator(".dprogress-collapse[data-collapse]")).toHaveText("Hide steps");
  await expect(page.locator(".dcoderen.tool.running")).toContainText("MessagePack");
});
