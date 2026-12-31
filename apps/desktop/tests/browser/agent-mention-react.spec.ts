import { expect, test } from "@playwright/test";
import { followsTopic, openDesktop, openExample } from "./harness.ts";

test("command suggestions keep focus and insert the selected command", async ({ page }) => {
  const commands = [{ name: "review", description: "Review work", hint: "[path]" }, { name: "run", description: "Run checks", hint: "" }];
  await openDesktop(page, true, { agent_commands: commands });
  await openExample(page, { title: "Example" });
  const field = page.locator("#agmsg");
  await expect(field).toBeVisible();
  await field.fill("/");
  const menu = page.locator(".cm-menu");
  await expect(menu.getByRole("option")).toHaveCount(2);
  await expect(field).toBeFocused();
  await field.press("ArrowDown");
  await expect(menu.getByRole("option", { selected: true })).toContainText("/run");
  await field.press("Enter");
  await expect(field).toHaveValue("/run ");
  await expect(field).toBeFocused();
  await field.fill("/re");
  await menu.getByRole("option", { name: /review/ }).click();
  await expect(field).toHaveValue("/review ");
  await expect(field).toBeFocused();
});

test("the file menu reads the folder once and takes its changes from the folder's updates", async ({ page }) => {
  const listing = (...names: string[]) => ({ folders: [{ path: "", entries: names.map(name => ({ name, folder: false, size: 1, ignored: false, change: null })), more: 0 }], truncated: false });
  await openDesktop(page, true, { agent_tree: listing("alpha.ts") });
  await openExample(page, { title: "Example" });
  const field = page.locator("#agmsg"), menu = page.locator(".cm-menu");
  const fileOptions = menu.locator('.cm-row[data-kind="file"]');
  const reads = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_tree" && call.args.deep === true).length);
  await field.fill("@");
  await expect(fileOptions).toHaveCount(1);
  const first = await reads();

  // A listing pushed with the folder's update joins the index without a read.
  const view = { command: "agent_tree", args: { machineId: "build-box", root: "/srv/project", path: "", ignored: false, deep: true }, value: listing("alpha.ts", "beta.ts") };
  await followsTopic(page, "files.%2Fsrv%2Fproject");
  await page.evaluate(([topic, value]) => window.__navigation.publish(topic, 3000, { views: [value] }), ["files.%2Fsrv%2Fproject", view] as const);
  await field.fill("");
  await field.fill("@");
  await expect(fileOptions).toHaveCount(2);
  expect(await reads()).toBe(first);

  // An update with no listing makes the next menu read the folder again.
  await page.evaluate(() => window.__navigation.publish("files.%2Fsrv%2Fproject", 3001));
  await field.fill("");
  await field.fill("@");
  await expect.poll(reads).toBeGreaterThan(first);
});

test("@ menu unifies models, files and chats, edits atomic tags, and keeps sent mentions clickable", async ({ page }) => {
  const listing = (...names: string[]) => ({ folders: [{ path: "", entries: names.map(name => ({ name, folder: false, size: 1, ignored: false, change: null })), more: 0 }], truncated: false });
  const idle = {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex",
    title: "First notification", cwd: "/srv/project", status: "idle", doing: null, started_at: 1, last_activity: 2, external: false, question: null,
  };
  const second = { ...idle, id: "notice-two", title: "Second notification", last_activity: 1 };
  await openDesktop(page, false, {
    agent_sessions: [idle, second],
    agent_view: {
      session: idle, entries: [], earlier: 0, total: 0, turns: 0, has_older: false, queued_messages: [],
      usage: null, modes: null, tasks: [],
    },
    agent_tree: listing("outbox.rs"),
    agent_hosts: [{ machine_id: "build-box", machine_name: "build-box", agents: ["claude", "codex", "agy"] }],
    project_harnesses: ["agy"],
    agent_models: {
      pick: "listed",
      current: "Gemini Neon (High)",
      named: false,
      models: [
        { id: "Gemini Neon (High)", name: "Google Gemini 4 Neon", provider: "Google", description: null },
        { id: "Gemini Carbon (High)", name: "Google Gemini 4 Carbon", provider: "Google", description: null },
      ],
    },
    agent_steer: [],
  });
  await openExample(page, { title: "First notification", status: "idle" });
  const field = page.locator("#agmsg"), menu = page.locator(".cm-menu");

  // `#` no longer triggers a chat picker.
  await field.fill("check #second");
  await expect(menu).toBeHidden();

  // `@neon` offers only harnesses the project allows (`agy`, leaving `claude` and `codex` out).
  await field.fill("include @neon");
  await expect(menu.locator(".cm-sec").first()).toHaveText("Models");
  await expect(menu.locator('.cm-row[data-kind="model"] .cm-badge.harness')).toHaveText(["agy"]);
  await expect(menu.getByRole("option", { selected: true })).toContainText("Google Gemini 4 Neon");
  await expect(menu.getByRole("option", { selected: true }).locator(".cm-badge.harness")).toHaveText("agy");
  await field.press("Enter");
  await expect(field).toHaveValue("include @Google Gemini 4 Neon ");
  await expect(page.locator(".cx-layer .cx-mention")).toHaveText(["@Google Gemini 4 Neon"]);

  // Multi-word `@` query matches conversation titles, and Backspace removes the picked tag whole.
  await field.pressSequentially("@second notification");
  await expect(menu.locator(".cm-sec")).toContainText(["Chats"]);
  await field.press("Tab");
  await expect(field).toHaveValue("include @Google Gemini 4 Neon @Second notification ");
  await field.press("Backspace");
  await field.press("Backspace");
  await expect(field).toHaveValue("include @Google Gemini 4 Neon ");

  // Re-pick a chat and an inline file, then send.
  await field.pressSequentially("against @second notification");
  await expect(menu.getByRole("option", { selected: true })).toContainText("Second notification");
  await field.press("Enter");
  await field.pressSequentially("in @outbox");
  await expect(menu.getByRole("option", { selected: true })).toContainText("outbox.rs");
  await field.press("Enter");
  await field.press("Enter");

  const sent = await page.evaluate(() =>
    window.__navigation.calls().find(call => call.command === "agent_steer")?.args
  );
  expect(JSON.stringify(sent)).toContain('[@Google Gemini 4 Neon](beep://model/agy/Gemini%20Neon%20%28High%29 \\"harness=agy model=Gemini Neon (High)\\")');
  expect(JSON.stringify(sent)).toContain("[@Second notification](beep://session/notice-two@build-box)");
  expect(JSON.stringify(sent)).toContain("@outbox.rs");

  const modelChip = page.locator('.dcoderen.user a.dmention-ref[data-kind="model"][data-harness="agy"]');
  await expect(modelChip).toHaveText("@Google Gemini 4 Neon");
  await expect(page.locator('.dcoderen.user a.dmention-ref[data-kind="chat"]')).toHaveText("@Second notification");
  await expect(page.locator('.dcoderen.user a.dmention-ref[data-kind="file"]')).toHaveText("@outbox.rs");

  await modelChip.click();
  const openedUrls = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "open_url"));
  expect(openedUrls).toEqual([]);
});
