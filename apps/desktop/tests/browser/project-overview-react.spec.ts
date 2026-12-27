import { expect, test } from "@playwright/test";
import { openDesktop, projectName, pushPinned } from "./harness.ts";

test("outside project rows retain focus and keep import clicks separate", async ({ page }) => {
  const item = { host: 'example.test', repo: 'other/project', number: 7, kind: 'pull_request', title: 'Outside change', url: 'https://example.test/other/project/pull/7', updated_at: 1, authored: false, assigned: false, review_requested: true, draft: false, review: 'none', checks_failing: false, labels: ['review'] };
  await openDesktop(page, false, { git_items: { items: [item], hosts: [] } });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const section = page.locator('#sec-elsewhere'), title = section.locator('.it .t');
  await expect(title).toContainText('Outside change');
  await title.focus();
  await title.evaluate(el => { (el as HTMLElement).dataset.identity = 'kept'; });
  await pushPinned(page, [projectName]);
  await expect(title).toHaveAttribute('data-identity', 'kept');
  await expect(title).toBeFocused();
  await title.press('Enter');
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === 'open_url').map(call => call.args.url))).toContain(item.url);
  await section.locator('.pl-row.repo').hover();
  await section.getByRole('button', { name: 'Import project' }).click();
  await expect(page.getByRole('dialog')).toBeVisible();
  expect(await page.evaluate(() => window.__navigation.calls().filter(call => call.command === 'open_url').length)).toBe(1);
});

test("the lists under the cards fold, open a repo's items and keep button clicks apart", async ({ page }) => {
  const item = (repo: string, number: number, kind: string) => ({ host: 'example.test', repo, number, kind, title: `Change ${number}`, url: `https://example.test/${repo}/${number}`, updated_at: 1000 - number, authored: true, assigned: false, review_requested: false, draft: false, review: 'none', checks_failing: false, labels: [] });
  const items = [item('other/first', 1, 'pull_request'), item('other/first', 2, 'issue'), item('other/second', 3, 'pull_request')];
  await openDesktop(page, false, { git_items: { items, hosts: [] } });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const section = page.locator('#sec-elsewhere');
  const first = section.getByRole('button', { name: /other\/first/ }), second = section.getByRole('button', { name: /other\/second/ });
  await expect(section.locator('.pl-head')).toContainText('2 repos · 3 open');
  await expect(first).toContainText('1 PR · 1 issue');
  await expect(first).toHaveAttribute('aria-expanded', 'true');
  await expect(second).toHaveAttribute('aria-expanded', 'false');
  await expect(section.locator('.it')).toHaveCount(2);
  await section.locator('.it').first().hover();
  await expect(section.locator('.it').first().getByRole('button', { name: 'Review' })).toHaveCount(0);
  await expect(section.locator('.it').nth(1).getByRole('button', { name: 'Review' })).toHaveCount(0);
  await second.click();
  await expect(second).toHaveAttribute('aria-expanded', 'true');
  await expect(section.locator('.it')).toHaveCount(3);
  await first.click();
  await expect(section.locator('.it')).toHaveCount(1);
  await section.locator('.it .t').click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === 'open_url').map(call => call.args.url))).toContain(items[2].url);
  const head = section.locator('.pl-head');
  await head.click();
  await expect(head).toHaveAttribute('aria-expanded', 'false');
  await expect(section.locator('.pl-row')).toHaveCount(0);
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), projectName);
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await expect(section.locator('.pl-head')).toHaveAttribute('aria-expanded', 'false');
  await head.click();
  await expect(section.locator('.it')).toHaveCount(1);
  // Import opens its sheet without also opening the repository item.
  const opened = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === 'open_url').length);
  await second.hover();
  await section.getByRole('button', { name: 'Import project' }).last().click();
  await expect(page.getByRole('dialog')).toBeVisible();
  expect(await page.evaluate(() => window.__navigation.calls().filter(call => call.command === 'open_url').length)).toBe(opened);
});

test("group rename keeps its draft during refresh and saves on Enter", async ({ page }) => {
  await openDesktop(page, false, { project_groups: [
    { id: 'group', name: 'Example group', paths: ['example'] },
    { id: 'second', name: 'Second group', paths: ['other'] },
  ] });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  const group = page.locator('.pj-org').filter({ hasText: 'Example group' });
  const second = page.locator('.pj-org').filter({ hasText: 'Second group' });
  await expect(second).toBeVisible();
  await second.evaluate(element => { element.dataset.identity = 'kept'; });
  await group.getByRole('button', { name: 'Rename' }).click();
  const input = page.getByRole('textbox', { name: 'Group name' });
  await input.fill('Updated group');
  await page.locator('.pj-boxes').first().getByRole('button', { name: /^Pin / }).first().evaluate(el => { if (el instanceof HTMLElement) el.click(); });
  await expect(input).toHaveValue('Updated group');
  await expect(input).toBeFocused();
  await expect(second).toHaveAttribute('data-identity', 'kept');
  await input.press('Enter');
  await expect(page.locator('.pj-org').filter({ hasText: 'Updated group' })).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === 'project_group_save' && call.args.name === 'Updated group'))).toBe(true);
});

test("folder group editor keeps its draft and retries a failed save", async ({ page }) => {
  await openDesktop(page, false, { project_groups: [{ id: "group", name: "Example group", paths: ["work"] }] });
  await page.evaluate(() => window.__navigation.open({ projects: { project: null } }));
  await page.locator(".pj-org").filter({ hasText: "Example group" }).getByRole("button", { name: "Folders…" }).click();
  const sheet = page.getByRole("dialog", { name: "Folders of Example group" });
  const field = sheet.locator(".gp-field");
  await expect(field).toBeFocused();
  await field.fill("~/Projects/personal");
  await field.press("Enter");
  await expect(field).toHaveValue("");
  await expect(field).toBeFocused();
  await expect(sheet.locator(".gp-path")).toHaveCount(2);
  await sheet.locator(".gp-path").filter({ hasText: "personal" }).getByRole("button", { name: "Remove" }).click();
  await expect(field).toBeFocused();
  await field.fill("~/Projects/personal");
  await field.press("Enter");
  await page.evaluate(() => window.__navigation.rejectOnce("project_group_save"));
  await sheet.getByRole("button", { name: "Save group" }).click();
  await expect(sheet.locator(".am-msg.bad")).toContainText("Requested test failure");
  await expect(sheet.locator(".gp-path")).toHaveCount(2);
  await page.evaluate(() => window.__navigation.hold("project_group_save"));
  await sheet.getByRole("button", { name: "Save group" }).click();
  await expect(sheet.getByRole("button", { name: "Saving…" })).toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(sheet).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "project_group_save").map(call => call.args))).toEqual([
    { id: "group", name: "Example group", paths: ["work", "personal"] },
    { id: "group", name: "Example group", paths: ["work", "personal"] },
  ]);
  await page.evaluate(() => { window.__navigation.respond("project_group_save", { id: "group", name: "Example group", paths: ["work", "personal"] }); window.__navigation.release("project_group_save"); });
  await expect(sheet).toHaveCount(0);
});
