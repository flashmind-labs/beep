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
  const reads = () => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_tree" && call.args.deep === true).length);
  await field.fill("@");
  await expect(menu.getByRole("option")).toHaveCount(1);
  const first = await reads();

  // A listing pushed with the folder's update joins the index without a read.
  const view = { command: "agent_tree", args: { machineId: "build-box", root: "/srv/project", path: "", ignored: false, deep: true }, value: listing("alpha.ts", "beta.ts") };
  await followsTopic(page, "files.%2Fsrv%2Fproject");
  await page.evaluate(([topic, value]) => window.__navigation.publish(topic, 3000, { views: [value] }), ["files.%2Fsrv%2Fproject", view] as const);
  await field.fill("");
  await field.fill("@");
  await expect(menu.getByRole("option")).toHaveCount(2);
  expect(await reads()).toBe(first);

  // An update with no listing makes the next menu read the folder again.
  await page.evaluate(() => window.__navigation.publish("files.%2Fsrv%2Fproject", 3001));
  await field.fill("");
  await field.fill("@");
  await expect.poll(reads).toBeGreaterThan(first);
});
