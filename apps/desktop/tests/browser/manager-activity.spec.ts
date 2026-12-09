import { expect, test, type Page } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

const base = { machine_id: "build-box", machine_name: "build-box", cwd: "/srv/project", external: false, question: null, doing: null as string | null, started_at: 1, last_activity: 1 };
const manager = { ...base, kind: "agent", id: "manager-one", agent: "flsh", title: "Manager", status: "idle", assistant: true, started_at: 2 };
const normal = { ...manager, id: "normal-one", title: "Worker", assistant: false, cwd: "/srv/project/.worktrees/x" };
const project = { name: projectName, url: "https://example.test/example/widget", machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true };
const home = { machines: [], projects: [project], running: [], needs_you: [] };

const bash = (command: string, description: string | null, status: string, output: string) => ({
  kind: "tool", text: `Bash: ${command} [${status}]\n${output}`,
  tool: { name: "Bash", input: JSON.stringify({ command, description }), input_truncated: false, result: null, result_truncated: false },
});
const entries = [
  { kind: "user", text: "Look around" },
  { kind: "tool", text: "Read: /srv/project/src/old.rs [completed]" },
  { kind: "agent", text: "Looked." },
  { kind: "user", text: "Fix it, test it and ship it" },
  { kind: "agent", text: "Investigate" },
  { kind: "tool", text: "Read: /srv/project/agents/live/a.rs [completed]" },
  { kind: "tool", text: "Read: /srv/project/agents/live/b.rs [completed]" },
  { kind: "tool", text: "Edit: /srv/project/agents/live/a.rs [completed]\n[diff] /srv/project/agents/live/a.rs +4 -1\n+let x = 1;" },
  bash("cargo test -p node", null, "failed", "exit code: 101\ntest result: FAILED. 3 passed; 2 failed"),
  bash("cargo test -p node", null, "completed", "test result: ok. 5 passed; 0 failed"),
  bash("git commit -am fix", "Commit the fix", "completed", "[main abc1234def] fix"),
  { kind: "tool", text: "Drafter\nDraft the issue [completed]\n[steps] 1\n[agent] codex on build-box\n[child] a1b2c3@build-box working k1\nDrafted." },
  { kind: "agent", text: "Fixed and pushed. The drafter is still writing the issue, which I will merge once it reports back with the full text of the changelog entry." },
  { kind: "user", text: '<beep-child id="a1b2c3@build-box" name="Drafter" state="finished">Issue drafted.</beep-child>' },
  { kind: "agent", text: "Merged." },
];
const view = (row: typeof manager) => ({ session: row, plan: [], entries, earlier: 0, error: null, queued: 0, queued_messages: [], turns: 0 });

async function openSession(page: Page, row: typeof manager) {
  await openDesktop(page, false, { center_home: home, agent_sessions: [row], project_sessions: [row], agent_view: view(row) });
  await page.evaluate(agent => window.__navigation.open({ agent }), row);
}

test("a manager's turns fold to a summary line and open to an activity log with lanes and chips", async ({ page }) => {
  await openSession(page, manager);
  const turns = page.locator(".agturn");
  // Both turns are finished, so both start folded.
  await expect(page.locator(".mrow")).toHaveCount(1);
  const head = page.locator(".dcoderturn .hd").last();
  await expect(head).toContainText("Worked");
  await expect(head).toContainText("1 agent");
  await expect(head).toContainText("+4 -1");
  // The agent is still out, so its lane runs past the folded turn and joins at its report.
  await expect(page.locator(".mgut .rl").first()).toBeVisible();
  await expect(page.locator("#agmsg")).toHaveAttribute("placeholder", "Message the manager");

  await head.click();
  await expect(page.locator(".mphase")).toHaveText("Investigate");
  await expect(page.locator(".mrow").filter({ hasText: "Read 2 files in agents/live" })).toBeVisible();
  const failed = page.locator(".mrow.failed");
  await expect(failed).toContainText("Ran tests");
  await expect(failed).toContainText("2 failed");
  await expect(page.locator(".mrow").filter({ hasText: "fixed" })).toContainText("5 passed");
  await expect(page.locator(".mrow").filter({ hasText: "Commit the fix" }).locator("a.mchip")).toHaveAttribute("href", "https://example.test/example/widget/commit/abc1234def");
  await expect(page.locator(".mrow.lane")).toContainText("Drafter");
  await expect(page.locator(".rl.fork")).toHaveCount(1);
  await expect(page.locator(".rl.join")).toHaveCount(1);
  expect(await turns.nth(-2).ariaSnapshot()).toMatchSnapshot("manager-log-open.txt");

  // A line opens to the raw calls behind it.
  await page.locator(".mrow").filter({ hasText: "Read 2 files" }).locator("[data-run]").click();
  await expect(page.locator(".msteps .dcoderen.tool")).toHaveCount(2);

  // A file chip shows the changes; a child chip opens the child.
  await page.locator("[data-diff]").first().click();
  await page.locator("button[data-kid]").first().click();

  await head.click();
  await expect(page.locator(".mrow")).toHaveCount(1);
  expect(await head.innerText()).toMatchSnapshot("manager-log-folded.txt");
});

test("a normal session keeps its tool rows", async ({ page }) => {
  await openSession(page, normal);
  await expect(page.locator(".mrow, .mphase")).toHaveCount(0);
  const steps = page.locator(".hd[data-turn]").filter({ hasText: "Ran 4 commands" });
  await expect(steps).toContainText("Ran 4 commands (1 failed)");
  await steps.click();
  await expect(page.locator(".dcoderen.tool").filter({ hasText: "cargo test" }).first()).toBeVisible();
});
