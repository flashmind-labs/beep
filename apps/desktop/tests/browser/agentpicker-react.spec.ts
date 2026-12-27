import { expect, test } from "@playwright/test";
import { openDesktop, openStartForm, openStartPicker, projectName, seedUiStorage, startButton } from "./harness.ts";

const hosts = [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex", "claude"], workspace: "/srv/project", home: "/path/to/work", capabilities: [] }];
const models = { pick: "listed", current: "alpha", models: [
  { id: "alpha", name: "Alpha", description: null }, { id: "beta", name: "Beta", description: null },
] };

async function selectBeta(page: import("@playwright/test").Page) {
  const picker = page.getByRole("dialog", { name: "Harness, model and thinking" });
  await expect(picker).toBeVisible();
  const input = picker.locator(".agc-search");
  // Both harnesses list Beta: naming one keeps the search on it.
  await input.fill("codex beta");
  await expect(picker.locator('[data-agmo="beta"]')).toBeVisible();
  await input.press("ArrowDown");
  await expect(picker.locator('[data-agmo="beta"]')).toHaveClass(/hi/);
  await input.press("Enter");
  await expect(picker).toHaveCount(0);
}

test("session model picker filters and closes after selection", async ({ page }) => {
  await openDesktop(page, true, { agent_hosts: hosts, agent_models: models });
  await page.evaluate(() => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session",
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }));
  const pill = page.locator("#agmodelb");
  await pill.evaluate(el => { el.dataset.identity = "kept"; });
  await pill.click();
  await expect(pill).toHaveAttribute("aria-expanded", "true");
  await expect(page.locator(".agc-pick .agc-foot")).toContainText("choose");
  await selectBeta(page);
  await expect(pill).toHaveAttribute("data-identity", "kept");
  await expect(pill).toHaveAttribute("aria-expanded", "false");
});

test("new-agent picker changes harness, effort and model", async ({ page }) => {
  await openDesktop(page, false, { agent_hosts: hosts, agent_models: models });
  await openStartForm(page);
  const pill = page.locator("#agpillb");
  const choices = page.locator(".cc-pjc.centered > .choices");
  await expect(choices).toHaveCSS("display", "flex");
  await expect(pill).toBeEnabled();
  await pill.click();
  const picker = page.getByRole("dialog", { name: "Harness, model and thinking" });
  await expect(picker).toBeVisible();
  await picker.locator('[data-agh="codex"]').click();
  await expect(picker.locator('[data-agh="codex"]')).toHaveAttribute("aria-pressed", "true");
  await picker.locator('[data-age="high"]').click();
  await expect(picker.locator('[data-age="high"]')).toHaveClass(/on/);
  await selectBeta(page);
  await expect(pill).toContainText("Beta");
});

test("model search keeps its query, focus and highlight while lists stream in (#564)", async ({ page }) => {
  const listed = (ids: string[]) => ({ pick: "listed", current: ids[0], models: ids.map(id => ({ id, name: id.replace("-", " "), description: null })) });
  const entry = { list: listed(["haiku-4", "opus-5.5"]), at: Date.now() };
  await seedUiStorage(page, { "beep.agentModels.v1": JSON.stringify({ "build-box/claude": entry, "build-box/codex": entry }) });
  await openDesktop(page, false, { agent_hosts: hosts, agent_models: listed(["haiku-4", "opus-5.5", "opus-5.5-fast"]) });
  await page.evaluate(() => window.__navigation.hold("agent_models"));
  // The project page is still reading its machines, git state and branches.
  await page.evaluate(() => { for (const command of ["project_machines", "project_git_state", "project_branches"]) window.__navigation.holdNext(command); });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  const pill = page.locator(".cc-pjc:visible").locator(startButton);
  await expect(pill).toBeEnabled();
  await openStartPicker(page);
  const picker = page.getByRole("dialog", { name: "Harness, model and thinking" });
  const input = picker.locator(".agc-search");
  await expect(input).toBeFocused();
  await input.evaluate(el => Reflect.set(window, "modelSearch", el));

  // Each part is typed with focus left where it was, then a list or the page updates.
  const hostsWith = (agents: string[]) => [{ machine_id: "build-box", machine_name: "build-box", agents, workspace: "/srv/project", home: "/path/to/work", capabilities: [] }];
  const updates = [
    () => page.evaluate(() => { window.__navigation.release("project_machines"); window.__navigation.notify("machines"); }),
    () => page.evaluate(() => { window.__navigation.release("project_git_state"); window.__navigation.notify("projects"); }),
    () => page.evaluate(next => { window.__navigation.notify("machines", [{ command: "agent_hosts", value: next }]); }, hostsWith(["codex", "claude", "flsh"])),
    () => page.evaluate(() => { window.__navigation.release("project_branches"); window.__navigation.notify("projects"); }),
    () => page.evaluate(next => { window.__navigation.notify("accounts", [{ command: "agent_hosts", value: next }]); }, hostsWith(["codex", "claude"])),
  ];
  for (const [index, part] of ["claude op", "us", " 5", ".", "5"].entries()) {
    await page.keyboard.type(part);
    await updates[index]();
  }
  await expect(picker.locator('[data-agmo="opus-5.5"]')).toBeVisible();
  await expect(input).toHaveValue("claude opus 5.5");
  await page.keyboard.press("ArrowDown");
  await expect(picker.locator('[data-agmo="opus-5.5"]')).toHaveClass(/hi/);

  // The machine's own list arrives with one more model.
  await page.evaluate(() => window.__navigation.release("agent_models"));
  await expect(picker.locator('[data-agmo="opus-5.5-fast"]')).toBeVisible();
  await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => resolve())));

  await expect(input).toHaveValue("claude opus 5.5");
  await expect(input).toBeFocused();
  await expect(picker.locator('[data-agmo="opus-5.5"]')).toHaveClass(/hi/);
  expect(await input.evaluate(el => el === Reflect.get(window, "modelSearch") && el instanceof HTMLInputElement && el.selectionStart === 15)).toBe(true);
});

test("⇧⌘M then `opus 5.5 h` and Enter picks the model and thinking across harnesses", { tag: "@windows" }, async ({ page }, info) => {
  await openDesktop(page, false, { agent_hosts: hosts, agent_models: null });
  await page.evaluate(() => {
    const lists: Record<string, unknown> = {
      codex: { pick: "listed", current: null, models: [{ id: "gpt-6", name: "GPT-6", description: null }] },
      claude: { pick: "listed", current: null, models: [{ id: "opus", name: "Opus 5.5", description: null }, { id: "sonnet", name: "Sonnet 5.5", description: null }] },
    };
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args?: Record<string, unknown>) => {
      const agent = args?.agent;
      if (command === "agent_models" && typeof agent === "string") return lists[agent] as T;
      return invoke<T>(command, args);
    };
  });
  const mod = info.project.name === "Windows" ? "Control" : "Meta";
  await openStartForm(page);
  const pill = page.locator("#agpillb");
  await expect(pill).toBeEnabled();
  await page.locator("#agprompt").press(`${mod}+Shift+m`);
  const picker = page.getByRole("dialog", { name: "Harness, model and thinking" });
  await expect(picker).toBeVisible();
  await picker.locator('[data-agh="codex"]').click();
  await page.keyboard.type("opus 5.5 h");
  await expect(picker.locator('[data-agmo="opus"]')).toBeVisible();
  await expect(picker.locator('[data-agmo="opus"] .cc-ag.claude')).toBeVisible();
  await page.keyboard.press("Enter");
  await expect(picker).toHaveCount(0);
  await expect(pill).toContainText("High Opus 5.5");
  await expect(pill.locator(".cc-ag.claude")).toBeVisible();
});
