import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const env = (tools: string[], logins: { tool: string; signed_in: boolean; account: string | null }[] = []) => ({
  os: "linux",
  os_version: "Ubuntu 26.04",
  arch: "x86_64",
  hostname: "box",
  cpus: 16,
  memory_mb: 65536,
  home: "/home/user",
  tools: tools.map(name => ({ name, version: "1.0.0" })),
  logins,
  avds: [],
  gpus: [],
  wsl: [],
});

const machine = (id: string, tools: string[], logins: { tool: string; signed_in: boolean; account: string | null }[] = []) => ({
  id,
  name: id,
  online: true,
  can_host: true,
  seen_at: 1,
  version: "0.9.0",
  env: env(tools, logins),
  adapters: [],
});

const calls = (page: Page, command: string) =>
  page.evaluate(name => window.__navigation.calls().filter(call => call.command === name).map(call => call.args), command);

test("machine detail suggests coding agents from other machines and auto-installs Node.js for Codex", async ({ page }) => {
  const existing = machine("build-box", ["git", "node", "claude", "codex", "agy"]);
  const fresh = machine("new-box", ["git", "python3"]);

  await openDesktop(page, false, {
    settings: { name: existing.name, version: "0.9.0", autostart: false, agent_notices: false },
    list_machines: [existing, fresh],
    agent_accounts: { claude: { last4: "4242", unreadable: false }, codex_key: null, machines: [], named: [] },
    machine_mcp_harnesses: [],
    machine_set_up: true,
    agent_harness_update: { machine_id: fresh.id, machine_name: fresh.name, checked_at: null, harnesses: [] },
    agent_adapters_install: null,
  });

  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("dialog", { name: "Settings" }).getByRole("navigation", { name: "Settings pages" })
    .getByRole("button", { name: /^Machines/ }).click();
  await page.locator("[data-machine='new-box']").click();

  const section = page.getByRole("region", { name: "Coding agents" });
  await expect(section.getByRole("button", { name: "Set up suggested" })).toBeVisible();
  await expect(section.getByText("On other machines")).toHaveCount(3);
  await expect(section.getByRole("button", { name: "Install: Claude Code" })).toBeVisible();
  await expect(section.getByRole("button", { name: "Install: Codex" })).toBeVisible();
  await expect(section.getByRole("button", { name: "Install: Antigravity" })).toBeVisible();

  await section.getByRole("button", { name: "Install: Codex" }).click();
  await expect.poll(() => calls(page, "machine_set_up")).toEqual([{ machineId: "new-box", need: "node" }]);
  await expect.poll(() => calls(page, "agent_harness_update")).toEqual([{ machineId: "new-box", agent: "codex" }]);
  await expect.poll(() => calls(page, "agent_adapters_install")).toEqual([{ machineId: "new-box" }]);
  await expect(section.getByRole("button", { name: "Sign in: Codex" })).toBeVisible();

  await section.getByRole("button", { name: "Install: Claude Code" }).click();
  await expect.poll(() => calls(page, "agent_harness_update")).toEqual([
    { machineId: "new-box", agent: "codex" },
    { machineId: "new-box", agent: "claude" },
  ]);
  // Claude Code has a shared Beep token, so it becomes ready without prompting sign-in.
  await expect(section.getByText("Ready · Beep token")).toBeVisible();

  await section.getByRole("button", { name: "Install: flsh" }).click();
  await expect.poll(() => calls(page, "agent_harness_update")).toEqual([
    { machineId: "new-box", agent: "codex" },
    { machineId: "new-box", agent: "claude" },
    { machineId: "new-box", agent: "flsh" },
  ]);
  await expect(section.getByText("Installed", { exact: true })).toBeVisible();
});

test("multi-line install errors show a full-width summary with collapsed command output", async ({ page }) => {
  const existing = machine("build-box", ["git", "node", "claude"]);
  const fresh = machine("new-box", ["git"]);
  const failure = "Could not update Claude Code on new-box: installer failed (exit code 134).\n\n$ sh -c \"curl -fsSL https://example.test/install.sh | bash\"\nSetting up Claude Code...\nerror: CPU missing SSE4.2";

  await openDesktop(page, false, {
    settings: { name: existing.name, version: "0.9.0", autostart: false, agent_notices: false },
    list_machines: [existing, fresh],
    agent_accounts: { claude: null, codex_key: null, machines: [], named: [] },
    machine_mcp_harnesses: [],
  });
  await page.evaluate(msg => window.__navigation.rejectOnce("agent_harness_update", msg), failure);

  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("dialog", { name: "Settings" }).getByRole("navigation", { name: "Settings pages" })
    .getByRole("button", { name: /^Machines/ }).click();
  await page.locator("[data-machine='new-box']").click();

  const section = page.getByRole("region", { name: "Coding agents" });
  await section.getByRole("button", { name: "Install: Claude Code" }).click();

  await expect(section.getByText("Install failed")).toBeVisible();
  await expect(section.getByRole("button", { name: "Retry: Claude Code" })).toBeVisible();
  const alert = section.getByRole("alert");
  await expect(alert).toContainText("Could not update Claude Code on new-box: installer failed (exit code 134).");
  const details = alert.locator("details");
  await expect(details).not.toHaveAttribute("open", "");
  await alert.getByText("Details", { exact: true }).click();
  await expect(details).toHaveAttribute("open", "");
  await expect(alert.locator("pre")).toContainText("error: CPU missing SSE4.2");
});
