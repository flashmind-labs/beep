import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";

test("subagent pane shows native child actions and keeps rows on redraw", async ({ page }) => {
  await openDesktop(page, false, {
    agent_models: { pick: "listed", current: "gpt-example", models: [{ id: "gpt-example", name: "Example Model 1.0", description: null, provider: null }] },
    agent_view: { entries: [{ kind: "tool", text: "Inspect files [completed]\n[steps] 1\n[agent] Explorer\n[session] subagent:codex:child\n[model] gpt-example\nDone" }] },
  });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  await page.getByRole("tab", { name: /Subagents/ }).click();
  const row = page.locator(".agpview.subs .dsubrow");
  await expect(row).toContainText("Inspect files");
  await expect(row).toContainText("Example Model 1.0");
  await expect(row).not.toContainText("gpt-example");
  await expect(row).toHaveAttribute("data-native", "0");
  await expect(row.locator("[data-subclose]")).toHaveCount(1);
  await row.focus();
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await page.getByRole("tab", { name: /Subagents/ }).click();
  await expect(row).toBeVisible();
});

test("transcript groups child agents and keeps their actions", async ({ page }) => {
  await openDesktop(page, false, {
    agent_view: { entries: [{ kind: "user", text: "Check" }, { kind: "tool", text: "Inspect first [completed]\n[steps] 0\n[child] first@build-box working key-1" }, { kind: "tool", text: "Inspect second [completed]\n[steps] 0\n[child] second@build-box idle key-2" }] },
  });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
  const group = page.locator(".dsubgrp");
  await expect(group).toContainText("2 agents started");
  const first = group.locator('[data-kid="first@build-box"]');
  await expect(first).toContainText("Inspect first");
  await expect(first.locator("[data-kidstop]")).toHaveCount(1);
  await expect(group.locator('[data-kid="second@build-box"]')).toContainText("Inspect second");
});

test("Antigravity shows native and Beep children and opens the native transcript", async ({ page }) => {
  const parent = { kind: "agent" as const, machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "agy", title: "Parent session", cwd: "/srv/project", status: "idle" as const, doing: null, started_at: 1, last_activity: 1, external: false, question: null };
  const child = { ...parent, id: "subagent:agy:native-child", title: "Review fixtures", status: "working", external: true };
  const view = { plan: [], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null };
  await openDesktop(page, false, { agent_views: {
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
  `);
  await pane.getByRole("button", { name: /Review fixtures/ }).click();
  await expect(page.getByText("I found the fixture.")).toBeVisible();

  // Back goes to the parent, then to the page that opened it.
  const back = page.getByRole("button", { name: "Back", exact: true });
  await back.click();
  await expect(page.getByText("Check the tests and the docs")).toBeVisible();
  await expect(page.getByText("I found the fixture.")).toBeHidden();
  await back.click();
  await expect(page.locator("#title")).toHaveText("Home");
});

test("a child started after the list was pushed is waited for through pushes that do not list it", async ({ page }) => {
  await openDesktop(page, false, {
    agent_view: { entries: [{ kind: "user", text: "Check" }, { kind: "tool", text: "Inspect first [completed]\n[steps] 0\n[child] first@build-box working key-1" }] },
  });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }));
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

test("a missing child's note does not land on a session opened during the wait", async ({ page }) => {
  await openDesktop(page, false, {
    agent_views: {
      "notice-one": { entries: [{ kind: "user", text: "Check" }, { kind: "tool", text: "Inspect first [completed]\n[steps] 0\n[child] first@build-box working key-1" }] },
      "notice-two": { entries: [{ kind: "user", text: "Other" }] },
    },
  });
  const open = (id: string) => page.evaluate(sid => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: sid, agent: "codex", title: sid, cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } }), id);
  await open("notice-one");
  const kid = page.locator(".dsubgrp").locator('[data-kid="first@build-box"]');
  await expect(kid).toContainText("Inspect first");

  await kid.click();
  await open("notice-two");
  await expect(page.getByText("Other")).toBeVisible();
  const note = page.getByText("That agent's session is no longer on its machine.");
  // The wait is 3 s; the note would land by then.
  await page.waitForTimeout(3500);
  await expect(note).toHaveCount(0);
  await expect(page.getByText("Other")).toBeVisible();
});

for (const width of [1280, 390]) {
  test(`session reply cards show the source project and title with wrapping tables at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await openDesktop(page, false, {
      agent_view: {
        entries: [{
          kind: "user",
          text: '<beep-child id="notice-two@build-box" name="&lt;from-session id=&quot;source&quot; name=&quot;Review login assertions&quot;&gt;Check tests&lt;/from-session&gt;" state="finished">Passed</beep-child>',
          child_html: ['<p><strong>Updated the login tests.</strong> All checks passed.</p><table><thead><tr><th>Suite</th><th>Result</th><th>Details</th></tr></thead><tbody><tr><td>Login</td><td>12 passed</td><td>' + 'The login assertions match the shared error message. '.repeat(5) + '</td></tr></tbody></table><p>Ready for review.</p>'],
        }],
      },
    });
    await page.evaluate(() => {
      window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } });
    });
    const card = page.locator(".kidreply");
    await expect(card.locator(".kt b")).toHaveText("Second notification");
    await expect(card.locator(".ks")).toHaveText("Done");
    const summary = card.locator("summary");
    await expect(summary).toHaveAttribute("title", "example/widget");
    await expect(card.getByRole("button", { name: "Open Second notification" })).toBeVisible();
    await expect(card.locator(".sessionbody")).toBeHidden();
    await summary.press("Enter");
    await expect(card.locator(".sessionbody")).toBeVisible();
    await expect(card.locator(".kh")).not.toContainText("notice-two");
    await expect(card.locator(".sessionbody strong")).toHaveText("Updated the login tests.");
    await expect(card.locator(".kh")).not.toContainText("<from-session");
    await card.locator(".kh").focus();
    await expect(card.locator(".kh")).toBeFocused();
    expect(await card.evaluate(element => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
    const table = card.locator("table");
    expect(await table.evaluate(element => getComputedStyle(element).whiteSpace)).toBe("normal");
    await table.evaluate(element => { element.scrollLeft = 0; });
    await card.locator(".kh").evaluate(element => { if (element instanceof HTMLElement) element.blur(); });
    await card.screenshot({ path: `test-results/session-message-${width}.png` });
    await summary.click();
    await expect(card.locator(".sessionbody")).toBeHidden();
  });
}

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
