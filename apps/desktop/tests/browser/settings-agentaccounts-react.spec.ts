import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";

test("a completed save does not discard a newer token draft", async ({ page }) => {
  await openDesktop(page, false, {
    settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false },
    agent_accounts: { claude: null, codex_key: null, machines: [], named: [] },
    list_machines: [], list_credentials: [], list_github_accounts: [],
  });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Agents", exact: true }).click();
  await settings.getByRole("button", { name: "Paste a token" }).click();
  await page.evaluate(() => window.__navigation.hold("save_agent_token"));
  await settings.getByRole("textbox", { name: "Claude Code token" }).fill("first-secret");
  await settings.getByRole("textbox", { name: "Claude Code token" }).press("Enter");
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "save_agent_token"))).toBe(true);
  await settings.getByRole("button", { name: "Cancel", exact: true }).click();
  await settings.getByRole("button", { name: "Paste a token" }).click();
  const newer = settings.getByRole("textbox", { name: "Claude Code token" });
  await newer.fill("new-secret");
  await page.evaluate(() => window.__navigation.release("save_agent_token"));
  await expect(settings.getByRole("button", { name: "Save", exact: true })).toBeEnabled();
  await expect(newer).toHaveValue("new-secret");
});

test("Claude signs in on the selected machine and refreshes its account", async ({ page }) => {
  const machines = [
    { id: "build-box", name: "build-box", online: true, claude: true, codex: false, claude_sessions: 0, codex_signed_in: null },
    { id: "test-box", name: "test-box", online: true, claude: true, codex: false, claude_sessions: 0, codex_signed_in: null },
    { id: "offline-box", name: "offline-box", online: false, claude: true, codex: false, claude_sessions: 0, codex_signed_in: null },
    { id: "unknown-box", name: "unknown-box", online: true, claude: true, codex: false, claude_sessions: 0, codex_signed_in: null },
  ];
  const login = (id: string, signed_in: boolean, account: string | null) => ({ id, env: { logins: [{ tool: "claude", signed_in, account }] } });
  await openDesktop(page, false, {
    settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false },
    agent_accounts: { claude: null, codex_key: null, machines, named: [] },
    list_machines: [login("build-box", true, "one@example.com"), login("test-box", false, null)],
    list_credentials: [], list_github_accounts: [],
    machine_sign_in: { state: "signed_in", url: null, code: null, asks_code: false, reason: null },
  });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Agents", exact: true }).click();
  const row = (name: string) => settings.locator(".dline.dsm.dpy").filter({ has: page.getByText(name, { exact: true }) });
  await expect(row("build-box")).toContainText("signed in as one@example.com");
  await expect(row("build-box").locator(".ddot.ok")).toHaveCount(1);
  await expect(row("test-box").locator(".ddot.warn")).toHaveCount(1);
  await expect(row("offline-box").locator(".ddot.off")).toHaveCount(1);
  await expect(row("build-box").getByRole("button", { name: "Sign in", exact: true })).toHaveCount(0);
  await expect(row("build-box").getByRole("button", { name: "Sign out", exact: true })).toHaveCount(1);
  await expect(row("offline-box").getByRole("button")).toHaveCount(0);
  await expect(row("unknown-box").getByRole("button", { name: "Sign in", exact: true })).toBeVisible();
  await row("test-box").getByRole("button", { name: "Sign in", exact: true }).click();
  const sheet = page.getByRole("dialog", { name: "Sign in to Claude Code on test-box", exact: true });
  await expect(sheet).toContainText("Claude Code is signed in on test-box.");
  expect(await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "machine_sign_in").map(call => call.args))).toContainEqual({ machineId: "test-box", tool: "claude", step: { step: "start" } });
  const count = (command: string) => page.evaluate(name => window.__navigation.calls().filter(call => call.command === name).length, command);
  const stateReads = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "machine_sign_in" && (call.args.step as { step: string }).step === "state").length);
  const accountReads = await count("agent_accounts");
  // The node says how the sign-in stands; the sheet draws it without asking.
  // The sheet's subscription reaches native code a moment after it opens, so the update repeats until drawn.
  await expect(async () => {
    await page.evaluate(() => window.__navigation.publish("sign-in.claude", null, { SignIn: { Failed: { reason: "The sign-in timed out" } } }, "test-box"));
    await expect(sheet).toContainText("The sign-in timed out", { timeout: 300 });
  }).toPass();
  expect(await stateReads()).toBe(0);
  await page.evaluate(machines => window.__navigation.notify("machines", [{ command: "list_machines", value: machines }]), [login("build-box", true, "one@example.com"), login("test-box", true, "two@example.com")]);
  await sheet.getByRole("button", { name: "Close", exact: true }).click();
  await expect(row("test-box")).toContainText("signed in as two@example.com");
  await expect(row("test-box").getByRole("button", { name: "Sign in", exact: true })).toHaveCount(0);
  await expect(row("test-box").getByRole("button", { name: "Sign out", exact: true })).toHaveCount(1);
  await expect(row("build-box")).toContainText("signed in as one@example.com");
  expect(await page.evaluate(() => window.__navigation.calls().some(call => call.command === "claude_sign_in" || call.command === "save_agent_token"))).toBe(false);
  // Closing the sheet reads no accounts: the accounts update carries a changed sign-in.
  expect(await count("agent_accounts")).toBe(accountReads);

  // Left-clicking a signed-in row opens its menu with Sign out and Sign out on all machines.
  await row("build-box").locator("span").filter({ hasText: /^build-box$/ }).click();
  const menu = page.getByRole("menu", { name: "build-box", exact: true });
  await expect(menu.getByRole("menuitem", { name: "Sign out", exact: true })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Sign out on all 2 machines", exact: true })).toBeVisible();
  await page.evaluate(() => window.__navigation.respond("machine_sign_in", { state: "idle", url: null, code: null, asks_code: false, reason: null }));
  await menu.getByRole("menuitem", { name: "Sign out", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "machine_sign_in").map(call => call.args))).toContainEqual({ machineId: "build-box", tool: "claude", step: { step: "sign_out" } });

  // Sign out all signs out every online signed-in machine for that harness.
  const claude = settings.locator(".dbox").filter({ has: page.locator("b.dtitle", { hasText: /^Claude Code$/ }) });
  await claude.getByRole("button", { name: "Sign out all", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "machine_sign_in" && (call.args.step as { step: string }).step === "sign_out").map(call => call.args.machineId))).toEqual(["build-box", "build-box", "test-box"]);
});

test("a named account is added beside the default one", async ({ page }) => {
  await openDesktop(page, false, {
    settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false },
    agent_profile_identity: {email:"a-very-long-subscription-address-that-needs-to-fit-next-to-the-account-actions@example.test",plan:"max_20x",active_until:"2028-02-08T12:00:00Z",login_expires:"2027-01-28T12:00:00Z"},
    agent_accounts: { claude: null, codex_key: null, machines: [], native_profiles: true, named: [{agent: "claude", name: "Personal", token: null}] },
    list_machines: [], list_credentials: [], list_github_accounts: [],
  });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Agents", exact: true }).click();
  const claude = settings.locator(".profile-group").filter({ has: page.locator("b.dtitle", { hasText: /^Claude Code$/ }) });
  await claude.getByRole("button", { name: "Add account" }).click();
  await expect(claude.locator("#agNamedSign")).toBeVisible();
  await expect(claude.getByRole("textbox", { name: "Claude Code token" })).toHaveCount(0);
  await claude.locator("#agNamedPaste").click();
  await expect(claude.getByRole("textbox", { name: "Claude Code token" })).toBeVisible();
  const codex = settings.locator(".profile-group").filter({ has: page.locator("b.dtitle", { hasText: /^Codex$/ }) });
  await codex.getByRole("button", { name: "Add account" }).click();
  await codex.locator("#agNamedPaste").click();
  await settings.getByRole("textbox", { name: "Account name" }).fill("default");
  await settings.getByRole("textbox", { name: "Codex access token" }).fill("example-token");
  await settings.locator("#agNamedSave").click();
  await expect(settings.locator("#agNamedErr")).toContainText("pick another name");
  await settings.getByRole("textbox", { name: "Account name" }).fill(" Work ");
  await settings.locator("#agNamedSave").click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "save_agent_token").map(call => call.args))).toEqual([{ agentSlug: "codex", name: "Work", secret: "example-token" }]);

  const agy = settings.locator(".profile-group").filter({ has: page.locator("b.dtitle", { hasText: /^Antigravity$/ }) });
  const email = agy.locator(".profile-who .acct").first();
  await expect(email).toHaveCSS("font-size", "12px");
  await expect(email).toHaveCSS("text-overflow", "ellipsis");
  await expect(claude.locator(".profile-plan").first()).toHaveText("Max 20×");
  await expect(claude.locator(".profile-date").first()).toHaveText("Date unavailable");
  await expect(settings.locator(".profile-group").filter({has:page.locator("b.dtitle", {hasText:/^Codex$/})}).locator(".profile-date").first()).toContainText(/Active until.*2028/);
  await expect(agy.locator(".profile-date")).toHaveText("Date unavailable");
  await agy.getByRole("button", { name: "Add account" }).click();
  await agy.getByRole("textbox", { name: "Account name" }).fill(" Work ");
  await agy.locator("#agNamedSign").click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_profile").map(call => call.args))).toEqual([{ agent: "agy", name: "Work", logout: false }]);
  await agy.getByRole("button", {name: /^Options for/}).click();
  await page.getByText("Edit subscription details", { exact: true }).click();
  await agy.getByRole("radio", {name:"Cancels", exact:true}).click();
  await agy.getByLabel("Billing date", {exact:true}).fill("2099-08-14");
  await agy.getByRole("button", {name:"Save", exact:true}).click();
  await expect(agy.locator(".profile-date")).toContainText(/Cancels.*2099.*Checked/);
});

test("a Codex sign-in is asked about only once its task has ended, from the processes update", async ({ page }) => {
  const machines = [{ id: "test-box", name: "test-box", online: true, claude: false, codex: true, claude_sessions: 0, codex_signed_in: false }];
  await openDesktop(page, false, {
    settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false },
    agent_accounts: { claude: null, codex_key: null, machines, named: [] },
    list_machines: [], list_credentials: [], list_github_accounts: [],
    codex_login_start: { task: 4, url: "https://auth.openai.com/codex/device", code: "ABCD-12345", expires_at: Date.now() + 900_000 },
    codex_login_state: { state: "waiting", message: null },
    open_url: null,
  });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Agents", exact: true }).click();
  await settings.locator(".dbox").filter({ has: page.locator("b.dtitle", { hasText: /^Codex$/ }) }).getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(settings).toContainText("ABCD-12345");
  const asked = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "codex_login_state").length);
  const tasks = (state: unknown) => ({ Process: { Tasks: { tasks: [{ id: 4, command: "codex login --device-auth", state }] } } });
  const before = await asked();

  // While the task runs, its updates say so and nothing is asked.
  for (const revision of [7000, 7001]) await page.evaluate(([data, at]) => window.__navigation.publish("processes.*", at, data, "test-box"), [tasks("running"), revision] as const);
  await expect(settings).toContainText("ABCD-12345");
  expect(await asked()).toBe(before);

  // Once it ended, the state is read once and the row follows it.
  await page.evaluate(() => window.__navigation.respond("codex_login_state", { state: "signed_in", message: null }));
  await expect(async () => {
    await page.evaluate(data => window.__navigation.publish("processes.*", null, data, "test-box"), tasks({ exited: { code: 0 } }));
    await expect(settings).not.toContainText("ABCD-12345", { timeout: 300 });
  }).toPass();
  expect(await asked()).toBeGreaterThan(before);
});
