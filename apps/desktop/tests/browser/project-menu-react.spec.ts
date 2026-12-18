import { expect, test } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

const openMenu = async (page: import("@playwright/test").Page) => {
  await page.evaluate(() => window.__navigation.open({ projects: { project: "example/widget" } }));
  await page.getByRole("button", { name: "More", exact: true }).click();
  return page.getByRole("menu", { name: projectName });
};

test("the project menu groups sync toggles under a label with Remove last", async ({ page }) => {
  await openDesktop(page, false, { project_ignored_sync: { enabled: true, folders: ["assets"] }, project_git_auto_recovery: false, project_syncthing_mode: null , project_syncthing_files: { available: true, enabled: true, label: "work" } });
  const menu = await openMenu(page);
  const sync = menu.getByRole("group", { name: "Sync on all machines" }).first();
  await expect(sync).toBeVisible();
  await expect(menu.getByRole("menuitemcheckbox", { name: "Sync ignored folders" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Sync engine Syncthing" })).toBeVisible();

  const lines = await menu.locator('[role="menuitem"], [role="menuitemcheckbox"], [role="separator"], header').evaluateAll(nodes => nodes.map(node => node.getAttribute("role") === "separator" ? "-" : node.tagName === "HEADER" ? `# ${node.textContent}` : node.textContent));
  expect(lines).toEqual(["Pin", "Open in New Window", "Rename", "Git remotes", "-", "# Agents", "Skills", "Harnesses", "-", "# Sync on all machines", "Preserve edits before Git sync", "Sync ignored folders", "Choose ignored folders1", "Sync rules", "Sync engine Syncthing", "-", "Remove project"]);
  await expect(menu.getByRole("menuitemcheckbox", { name: "Preserve edits before Git sync" })).toHaveAttribute("aria-checked", "false");
  await expect(menu.getByRole("menuitemcheckbox", { name: "Sync ignored folders" })).toHaveAttribute("aria-checked", "true");
  await expect(menu.getByRole("menuitem", { name: "Remove project" })).toHaveClass(/warn/);
  await expect(menu.getByRole("menuitem", { name: "All projects" })).toHaveCount(0);

  await menu.getByRole("menuitemcheckbox", { name: "Sync ignored folders" }).click();
  await expect(menu).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "project_ignored_sync" && "settings" in call.args).map(call => call.args))).toEqual([
    { project: projectName, settings: { enabled: false, folders: ["assets"] } },
  ]);
});

test("the project menu hides the folder choice while ignored sync is off and offers Syncthing back", async ({ page }) => {
  await openDesktop(page, false, { project_ignored_sync: { enabled: false, folders: [] }, project_git_auto_recovery: true, project_syncthing_mode: false });
  const menu = await openMenu(page);
  await expect(menu.getByRole("menuitem", { name: "Sync engine Beep" })).toBeVisible();
  await expect(menu.getByRole("menuitemcheckbox", { name: "Preserve edits before Git sync" })).toHaveAttribute("aria-checked", "true");
  await expect(menu.getByRole("menuitemcheckbox", { name: "Sync ignored folders" })).toHaveAttribute("aria-checked", "false");
  await expect(menu.getByRole("menuitem", { name: "Choose ignored folders" })).toHaveCount(0);
  await expect(menu.getByRole("menuitem", { name: "Sync engine Syncthing" })).toHaveCount(0);

  await menu.getByRole("menuitem", { name: "Sync engine Beep" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "project_syncthing_mode" && "enabled" in call.args).map(call => call.args))).toEqual([
    { project: projectName, enabled: true },
  ]);
});

test("the project menu leaves out the Syncthing switch when no machine shares the folder", async ({ page }) => {
  await openDesktop(page, false, { project_ignored_sync: { enabled: false, folders: [] }, project_git_auto_recovery: false, project_syncthing_mode: null, project_syncthing_files: { available: false, enabled: false, label: null } });
  const menu = await openMenu(page);
  await expect(menu.getByRole("menuitemcheckbox", { name: "Sync ignored folders" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: /Sync engine/ })).toHaveCount(0);
});

test("in the phone layout the project menu stays open after More scrolls the header", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDesktop(page, false, { project_ignored_sync: { enabled: false, folders: [] }, project_git_auto_recovery: false, project_syncthing_mode: null });
  const menu = await openMenu(page);
  await expect(menu.getByRole("menuitemcheckbox", { name: "Sync ignored folders" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Remove project" })).toBeVisible();
});

test("the project menu moves by keyboard across its sections and a toggle asks before turning on", async ({ page }) => {
  await openDesktop(page, false, { project_ignored_sync: { enabled: true, folders: ["assets"] }, project_git_auto_recovery: false, project_syncthing_mode: null , project_syncthing_files: { available: true, enabled: true, label: "work" } });
  const menu = await openMenu(page);
  const remove = menu.getByRole("menuitem", { name: "Remove project" });
  await expect(remove).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Pin", exact: true })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("menuitem", { name: "Open in New Window" })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("menuitem", { name: "Rename", exact: true })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("menuitem", { name: "Git remotes", exact: true })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("menuitem", { name: "Skills" })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("menuitem", { name: "Harnesses" })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  const preserve = menu.getByRole("menuitemcheckbox", { name: "Preserve edits before Git sync" });
  await expect(preserve).toBeFocused();
  await page.keyboard.press("End");
  await expect(remove).toBeFocused();
  await page.keyboard.press("ArrowUp");
  await expect(menu.getByRole("menuitem", { name: "Sync engine Syncthing" })).toBeFocused();
  await page.keyboard.press("Home");
  for (let press = 0; press < 6; press++) await page.keyboard.press("ArrowDown");
  await expect(preserve).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(menu).toHaveCount(0);
  await expect(page.getByRole("dialog", { name: "Preserve edits before Git sync?" })).toBeVisible();
});

test("project rename keeps its identity and only renames the repository when selected", async ({ page }) => {
  await openDesktop(page, false);
  const menu = await openMenu(page);
  await menu.getByRole("menuitem", { name: "Rename", exact: true }).click();
  await expect(page.getByLabel("Project name", { exact: true })).toHaveValue(projectName);
  await expect(page.getByLabel("Repository name on GitHub", { exact: true })).toHaveCount(0);
  await page.getByLabel("Project name", { exact: true }).fill("New name");
  await page.evaluate(project => window.__navigation.respond("center_home", {
    machines: [], running: [], needs_you: [], projects: [{ name: project, display_name: "New name", url: "https://example.test/example/widget", machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true }],
  }), projectName);
  await page.getByRole("button", { name: "Rename", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "rename_project").map(call => call.args))).toEqual([{ project: projectName, name: "New name", repositories: [] }]);
  // The home topic brings the renamed project.
  await page.evaluate(() => window.__navigation.notify("home"));
  await expect(page.getByRole("heading", { name: "New name", exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "New name", exact: true })).toBeVisible();
});

test("repository rename sends its own name and shows errors without discarding the draft", async ({ page }) => {
  await openDesktop(page, false);
  await page.evaluate(() => window.__navigation.rejectOnce("rename_project"));
  const menu = await openMenu(page);
  await menu.getByRole("menuitem", { name: "Rename", exact: true }).click();
  await page.getByLabel("Project name", { exact: true }).fill("New name");
  await page.getByRole("checkbox", { name: /GitHub/ }).check();
  await page.getByLabel("Repository name on GitHub", { exact: true }).fill("new-repo");
  await page.getByRole("button", { name: "Rename", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "rename_project").map(call => call.args))).toEqual([{ project: projectName, name: "New name", repositories: [{ url: "https://example.test/example/widget", name: "new-repo" }] }]);
  await expect(page.getByRole("alert")).toHaveText("Requested test failure");
  await expect(page.getByLabel("Project name", { exact: true })).toHaveValue("New name");
});

test("the rename sheet fits a phone and hides window-only actions", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDesktop(page, false);
  await page.evaluate(() => Object.defineProperty(window, "__BEEP_PHONE__", { value: true }));
  const menu = await openMenu(page);
  await expect(menu.getByRole("menuitem", { name: "Open in New Window" })).toHaveCount(0);
  await menu.getByRole("menuitem", { name: "Rename", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Rename project", exact: true });
  await expect(dialog.getByLabel("Project name", { exact: true })).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Rename", exact: true })).toBeVisible();
  const bounds = await dialog.boundingBox();
  expect(bounds).not.toBeNull();
  expect(bounds?.x).toBeGreaterThanOrEqual(0);
  expect((bounds?.x ?? 0) + (bounds?.width ?? 0)).toBeLessThanOrEqual(390);
});

test("GitHub and Forgejo rename independently and retry sends only the failed repository", async ({ page }) => {
  const github = "https://github.com/example/widget", forgejo = "https://forge.example.test/team/widget";
  await openDesktop(page, false, {
    project_rename_repositories: [{ url: github, host: "GitHub", name: "widget" }, { url: forgejo, host: "Forgejo", name: "widget" }],
    rename_project: [{ kind: "renamed", from: github, to: "https://github.com/example/new" }, { kind: "failed", url: forgejo, message: "Repository administration access is required." }],
  });
  const menu = await openMenu(page);
  await menu.getByRole("menuitem", { name: "Rename", exact: true }).click();
  await page.getByRole("checkbox", { name: /GitHub/ }).check();
  await page.getByRole("checkbox", { name: /Forgejo/ }).check();
  await page.getByLabel("Repository name on GitHub").fill("new");
  await page.getByLabel("Repository name on Forgejo").fill("new");
  await page.getByRole("button", { name: "Rename", exact: true }).click();
  await expect(page.getByText("Renamed", { exact: true })).toBeVisible();
  await expect(page.getByRole("checkbox", { name: /GitHub/ })).toBeDisabled();
  await expect(page.getByRole("alert")).toHaveText("Repository administration access is required.");
  await expect(page.getByLabel("Repository name on Forgejo")).toHaveValue("new");
  await page.evaluate(url => window.__navigation.respond("rename_project", [{ kind: "renamed", from: url, to: "https://forge.example.test/team/new" }]), forgejo);
  await page.getByRole("button", { name: "Retry failed", exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Rename project", exact: true })).toHaveCount(0);
  const calls = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "rename_project").map(call => call.args));
  expect(calls).toEqual([
    { project: projectName, name: projectName, repositories: [{ url: github, name: "new" }, { url: forgejo, name: "new" }] },
    { project: projectName, name: projectName, repositories: [{ url: forgejo, name: "new" }] },
  ]);
});

test("the ignored folder sheet suggests the folders and files the project's .gitignore names", async ({ page }) => {
  const gitignore = "/assets/models/\ndata/captures\n*.log\ndist/\n.env\n";
  await openDesktop(page, false, { project_ignored_sync: { enabled: true, folders: [] }, project_git_auto_recovery: false, project_syncthing_mode: null, agent_file: { size: gitignore.length, mime: "text/plain", data: Buffer.from(gitignore).toString("base64") } });
  const menu = await openMenu(page);
  await menu.getByRole("menuitem", { name: "Choose ignored folders" }).click();

  const folders = page.getByRole("textbox", { name: "Folders relative to the project, one per line" });
  await expect(folders).toHaveAttribute("placeholder", "assets/models\ndata/captures");
  await page.getByRole("button", { name: "data/captures" }).click();
  await expect(folders).toHaveValue("data/captures");
  await expect(page.getByRole("button", { name: "data/captures" })).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByRole("button", { name: "dist" })).toHaveCount(0);
  await expect(page.getByText("Files stay on each machine: .env")).toBeVisible();
});

test("a long .gitignore shows eight folder chips until more is asked for", async ({ page }) => {
  const gitignore = Array.from({ length: 20 }, (_, i) => `data${i}`).join("\n");
  await openDesktop(page, false, { project_ignored_sync: { enabled: true, folders: [] }, project_git_auto_recovery: false, project_syncthing_mode: null, agent_file: { size: gitignore.length, mime: "text/plain", data: Buffer.from(gitignore).toString("base64") } });
  const menu = await openMenu(page);
  await menu.getByRole("menuitem", { name: "Choose ignored folders" }).click();

  const chips = page.getByRole("group", { name: "Folders in .gitignore" }).getByRole("button");
  await expect(page.getByRole("textbox", { name: "Folders relative to the project, one per line" })).toHaveAttribute("placeholder", "data0\ndata1\ndata2");
  await expect(chips).toHaveCount(9);
  await page.getByRole("button", { name: "Show 12 more" }).click();
  await expect(chips).toHaveCount(20);
});

test("Git remotes sheet adds a remote, moves origin and removes a remote", async ({ page }) => {
  await openDesktop(page, false, {
    project_remotes: {
      url: "https://example.test/example/widget",
      remotes: [{ name: "origin", url: "https://example.test/example/widget.git", conflicts: [], machines: ["build-box"] }],
      offline: ["gpu-box"],
    },
    project_forges: [
      { host: "github.com", github: true, owners: ["example"], error: null },
      { host: "forge.example.test", github: false, owners: ["team"], error: null },
    ],
    save_project_remote: {
      name: "origin",
      url: "https://forge.example.test/team/widget.git",
      web_url: "https://forge.example.test/team/widget",
      pushed: { kind: "pushed", machine: "build-box", branch: "main" },
      machines: [
        { machine: "build-box", status: "updated", message: null },
        { machine: "gpu-box", status: "pending_offline", message: null },
      ],
    },
  });
  const menu = await openMenu(page);
  await menu.getByRole("menuitem", { name: "Git remotes", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Git remotes", exact: true });
  await expect(dialog.getByText("https://example.test/example/widget.git")).toBeVisible();
  await expect(dialog.getByText(/Offline: gpu-box/)).toBeVisible();

  const remoteName = dialog.getByLabel("Remote name");
  await remoteName.pressSequentially("origin-mirror");
  await expect(dialog).toBeVisible();
  await expect(remoteName).toHaveValue("origin-mirror");

  await dialog.getByRole("button", { name: "Existing URL", exact: true }).click();
  const remoteUrl = dialog.getByLabel("Remote URL");
  await remoteUrl.pressSequentially("https://forge.example.test/team/widget-mirror.git");
  await expect(remoteUrl).toHaveValue("https://forge.example.test/team/widget-mirror.git");

  await dialog.getByRole("button", { name: "Create repository", exact: true }).click();
  const repoName = dialog.getByLabel("Repository name");
  await repoName.fill("");
  await repoName.pressSequentially("widget-mirror");
  await expect(repoName).toHaveValue("widget-mirror");

  await dialog.getByRole("button", { name: "Move", exact: true }).click();
  await dialog.getByRole("button", { name: "Create repository", exact: true }).click();
  await dialog.getByRole("button", { name: "forge.example.test", exact: true }).click();
  await dialog.getByRole("button", { name: "Create & move origin", exact: true }).click();

  await expect.poll(() =>
    page.evaluate(() =>
      window.__navigation.calls().filter(call => call.command === "save_project_remote").map(call => call.args),
    ),
  ).toEqual([
    {
      project: projectName,
      request: {
        name: "origin",
        source: { kind: "create", host: "forge.example.test", owner: "team", repo: "widget-mirror", private: true },
        push: true,
      },
    },
  ]);
  await expect(dialog.getByText("Updated on build-box.")).toBeVisible();
  await expect(dialog.getByText("Queued for gpu-box when back online.")).toBeVisible();
  await expect(dialog.getByText("Pushed main from build-box.")).toBeVisible();

  await dialog.getByRole("button", { name: "Remove", exact: true }).click();
  await expect.poll(() =>
    page.evaluate(() =>
      window.__navigation.calls().filter(call => call.command === "remove_project_remote").map(call => call.args),
    ),
  ).toEqual([{ project: projectName, name: "origin" }]);
});
