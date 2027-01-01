import { expect, test } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

const responses = {
  settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false },
  list_machines: [],
  project_harnesses: null,
  agent_hosts: [{ machine_id: "build-box", machine_name: "build-box", agents: ["claude", "codex", "pi"], workspace: "/srv/project", home: "/path/to/work", capabilities: [] }],
  agent_models: { pick: "listed", current: "alpha", named: false, models: [{ id: "alpha", name: "Alpha", provider: null, description: null }] },
};
const calls = (page: import("@playwright/test").Page, command: string) => page.evaluate(name => window.__navigation.calls().filter(call => call.command === name).map(call => call.args), command);

test("a project's Harnesses sheet limits it to the harnesses picked", async ({ page }) => {
  await openDesktop(page, false, responses);
  await page.evaluate(name => window.__navigation.open({ projects: { project: name } }), projectName);
  await page.getByRole("button", { name: "More", exact: true }).click();
  await page.getByRole("menuitem", { name: "Harnesses" }).click();
  const sheet = page.getByRole("dialog", { name: `Harnesses in ${projectName}` });
  const chips = sheet.getByRole("group", { name: "Harnesses" });
  await expect(sheet).toContainText("Every harness may run in this project.");

  for (const name of ["Claude Code", "Codex", "Antigravity", "OpenCode"]) await chips.getByRole("button", { name, exact: true }).click();
  await expect(chips.getByRole("button", { name: "flsh", exact: true })).toHaveAttribute("aria-pressed", "true");
  await expect(chips.getByRole("button", { name: "Codex", exact: true })).toHaveAttribute("aria-pressed", "false");
  await page.evaluate(() => window.__navigation.respond("project_harnesses", ["pi", "omp", "grok", "flsh"]));
  await sheet.getByRole("button", { name: "Save" }).click();
  await expect(sheet).toHaveCount(0);
  expect(await calls(page, "project_harnesses_save")).toEqual([{ project: projectName, harnesses: ["pi", "omp", "grok", "flsh"] }]);

  const composer = page.locator(".cc-pjc:visible").getByRole("textbox", { name: "Task for a coding agent" });
  await composer.fill("@alpha");
  await expect(page.locator('.cm-menu .cm-row[data-kind="model"] .cm-badge.harness')).toHaveText(["pi"]);
});
