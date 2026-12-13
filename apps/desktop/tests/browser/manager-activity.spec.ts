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
const beep = (name: string, input: Record<string, unknown>, label: string) => ({
  kind: "tool", text: `Beep: ${label} [completed]\nok`,
  tool: { name: `mcp__beep__${name}`, input: JSON.stringify(input), input_truncated: false, result: null, result_truncated: false },
});
const sessionA = "43a97835-a0c6-4a47-be23-29b9f98c1d20", sessionB = "01a26baf-a216-7253-a5d1-0c3e8f4b9a77";
const validator = { ...base, kind: "agent", id: sessionA, agent: "codex", title: "Validator", status: "idle", started_at: 3 };
const entries = [
  { kind: "user", text: "Look around" },
  { kind: "tool", text: "Read: /srv/project/src/old.rs [completed]" },
  { kind: "agent", text: "Looked." },
  { kind: "user", text: "Fix it, test it and ship it" },
  { kind: "agent", text: "Investigate" },
  { kind: "tool", text: "ToolSearch [completed]", tool: { name: "ToolSearch", input: JSON.stringify({ query: "beep" }), input_truncated: false, result: null, result_truncated: false } },
  beep("list_agents", {}, "Listed agents in widget"),
  beep("read_session_transcript", { session: sessionA }, `Read transcript on a machine: ${sessionA}`),
  beep("read_session_transcript", { session: sessionB }, `Read transcript on a machine: ${sessionB}`),
  bash("df -h; free -m", "Check disk, memory, running builds and replays", "completed", "ok"),
  beep("send_to_agent", { id: sessionA, text: "Just a healthy validator.\nLast check showed state hash matching on every replay we ran overnight, so keep going." }, `Message agent ${sessionA} Just a healthy validator. Last check showed state hash`),
  beep("send_to_agent", { id: sessionB, text: "Please rerun the replays from block 100 and report back." }, `Message agent ${sessionB} Please rerun the replays`),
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
  await openDesktop(page, false, { center_home: home, agent_sessions: [row, validator], project_sessions: [row], agent_view: view(row) });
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
  // Beep's own tools sum up: no ids, no message bodies, one line each, and no Step button.
  const checked = page.locator(".mrow").filter({ hasText: "Checked on 2 agents" });
  await expect(checked.locator(".mchip")).toHaveText(["Validator", "agent 01a2"]);
  await expect(page.locator(".mrow").filter({ hasText: "Messaged" })).toHaveCount(2);
  await expect(page.locator(".mrow").filter({ hasText: "Check disk, memory, running builds and replays" })).toBeVisible();
  await expect(page.locator(".mrow", { hasText: /ToolSearch|43a97835|Just a healthy/ })).toHaveCount(0);
  await expect(page.locator(".mrow button.mn")).toHaveCount(0);
  for (const row of await page.locator(".mrow:not(.msay):not(.lane)").all()) {
    const box = await row.locator(".ml").boundingBox();
    expect(box?.height ?? 0).toBeLessThan(30);
  }
  await checked.locator(".mm").click();
  await expect(checked.locator(".msteps .dcoderen.tool")).toHaveCount(4);
  await checked.locator(".mm").click();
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
  await page.locator(".mrow").filter({ hasText: "Read 2 files" }).locator(".ml").click();
  await expect(page.locator(".msteps .dcoderen.tool")).toHaveCount(2);

  // A file chip shows the changes; unzooming returns to the log where a child chip opens the child.
  await page.locator("[data-diff]").first().click();
  await expect(page.locator("#agright")).toBeVisible();
  await page.keyboard.press("Shift+Escape");
  await page.locator("button[data-kid]").filter({ hasText: "Drafter" }).first().click();

  await head.click();
  await expect(page.locator(".mrow")).toHaveCount(1);
  expect(await head.innerText()).toMatchSnapshot("manager-log-folded.txt");
});

test("a normal session keeps its tool rows", async ({ page }) => {
  await openSession(page, normal);
  await expect(page.locator(".mrow, .mphase")).toHaveCount(0);
  const steps = page.locator(".hd[data-turn]").filter({ hasText: "Ran 6 commands" });
  await expect(steps).toContainText("Ran 6 commands (1 failed)");
  await steps.click();
  await expect(page.locator(".dcoderen.tool").filter({ hasText: "cargo test" }).first()).toBeVisible();
});
