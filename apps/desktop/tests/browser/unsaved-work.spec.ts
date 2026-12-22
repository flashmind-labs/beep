import { expect, test, type Page } from "@playwright/test";
import { openDesktop, projectName, pushHome } from "./harness.ts";

const session = (id: string) => ({
  kind: "agent" as const, machine_id: "build-box", machine_name: "build-box", id, agent: "codex", title: id,
  cwd: "/srv/project", status: "idle", doing: null, started_at: 1, last_activity: 1, external: false,
});

const show = (page: Page, id: string) => page.evaluate(agent => window.__navigation.open({ agent }), session(id));

const csv = "item,qty\nbolt,1\n";
const files = {
  agent_tree: { folders: [{ path: "", entries: [{ name: "parts.csv", folder: false, size: csv.length, ignored: false, change: null }], more: 0 }], truncated: false },
  agent_csv_query: { Meta: { size: csv.length, total_rows: 2, cols: 2, delimiter: 44, editable: true, rows: [["item", "qty"], ["bolt", "1"]] } },
  agent_tree_read_bytes: { size: csv.length, mime: "text/csv", data: Buffer.from(csv).toString("base64") },
  agent_file_hashes: ["hash-v1"],
};

async function openSheet(page: Page) {
  await openDesktop(page, true, files);
  await show(page, "notice-one");
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await page.locator('[data-fpath="parts.csv"]').click();
  await expect(page.locator('[data-cell="B2"]')).toHaveText("1");
}

test("Escape leaves a spreadsheet cell as it was", async ({ page }) => {
  await openSheet(page);
  await page.locator('[data-cell="B2"]').dblclick();
  const cell = page.getByRole("textbox", { name: "Edit B2", exact: true });
  await cell.fill("99");
  await cell.press("Escape");
  await expect(page.locator('[data-cell="B2"]')).toHaveText("1");
  await expect(cell).toHaveCount(0);
});

test("a sheet edit not saved yet is there after another session was shown", async ({ page }) => {
  await openSheet(page);
  await page.locator('[data-cell="B2"]').dblclick();
  const cell = page.getByRole("textbox", { name: "Edit B2", exact: true });
  await cell.fill("7");
  await cell.press("Enter");
  await expect(page.locator('[data-cell="B2"]')).toHaveText("7");

  await show(page, "notice-two");
  await expect(page.locator('[data-cell="B2"]')).toHaveCount(0);
  await show(page, "notice-one");
  await expect(page.locator('[data-cell="B2"]')).toHaveText("7");
});

test("a message refused after its session was left is in the field again on return", async ({ page }) => {
  await openDesktop(page, false, {});
  await show(page, "notice-one");
  const field = page.locator("#agmsg");
  await field.fill("Do not lose me");
  // Refused, but only once the other session shows.
  await page.evaluate(() => window.__navigation.hold("agent_steer"));
  await page.evaluate(() => window.__navigation.rejectOnce("agent_steer", "refused"));
  await field.press("Enter");
  await expect(field).toHaveValue("");
  await show(page, "notice-two");
  await page.evaluate(() => window.__navigation.release("agent_steer"));
  await show(page, "notice-one");
  await expect(field).toHaveValue("Do not lose me");
  await expect(page.getByText("The last message was not sent.")).toBeVisible();
});

test("the file menu stays closed after Escape when the folder changes", async ({ page }) => {
  const listing = (...names: string[]) => ({ folders: [{ path: "", entries: names.map(name => ({ name, folder: false, size: 1, ignored: false, change: null })), more: 0 }], truncated: false });
  await openDesktop(page, true, { agent_tree: listing("alpha.ts") });
  await show(page, "notice-one");
  const field = page.locator("#agmsg"), menu = page.locator(".cm-menu");
  await field.fill("@");
  await expect(menu.getByRole("option")).toHaveCount(1);
  await field.press("Escape");
  await expect(menu.getByRole("option")).toHaveCount(0);

  const view = { command: "agent_tree", args: { machineId: "build-box", root: "/srv/project", path: "", ignored: false, deep: true }, value: listing("alpha.ts", "beta.ts") };
  await page.evaluate(([topic, value]) => window.__navigation.publish(topic, 3000, { views: [value] }), ["files.%2Fsrv%2Fproject", view] as const);
  await expect(menu.getByRole("option")).toHaveCount(0);
  await field.pressSequentially("b");
  await expect(menu.getByRole("option")).toHaveCount(1);
});

test("what is attached to a project's task stays with that project", async ({ page }) => {
  const row = (name: string) => ({ display_name: null, name, url: `https://example.test/${name}`, machine_id: "build-box", machine_name: "build-box", folder: `/srv/${name}`, cloned: true });
  await openDesktop(page, false, { agent_hosts: [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex"], workspace: null, home: "/srv", capabilities: [] }] });
  await pushHome(page, { machines: [], projects: [row(projectName), row("example/other")], running: [], needs_you: [] } as { projects: unknown[] });
  const open = (project: string) => page.evaluate(name => window.__navigation.open({ projects: { project: name } }), project);
  const form = page.locator(".cc-pjc:visible"), files = form.locator(".attachment-count");

  await open(projectName);
  await form.locator('input[type="file"]').setInputFiles([{ name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("notes") }]);
  await expect(files).toHaveText("1 file");
  await open("example/other");
  await expect(form.getByRole("textbox", { name: "Task for a coding agent" })).toBeVisible();
  await expect(files).toHaveCount(0);
  await open(projectName);
  await expect(files).toHaveText("1 file");
});
