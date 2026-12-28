import { expect, test } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

test("a pending pop does not close another project's stash", async ({ page }) => {
  const first = { name: projectName, url: 'https://example.test/example/widget', machine_id: 'build-box', machine_name: 'build-box', folder: '/srv/project', cloned: true };
  const second = { ...first, name: 'example/other', folder: '/srv/other' };
  const entries = [{ id: 'entry', text: 'Saved message', images: [], files: [] }];
  await openDesktop(page, false, { center_home: { machines: [], projects: [first, second], running: [], needs_you: [] }, agent_hosts: [{ machine_id: 'build-box', machine_name: 'build-box', agents: ['codex'], workspace: null, home: '/srv', capabilities: [] }], prompt_stash_list: entries, prompt_stash_read: { text: 'Restored draft', images: [], files: [], paths: [] } });
  await page.evaluate(project => window.__navigation.open({ projects: { project } }), first.name);
  await page.getByRole('textbox', { name: 'Task for a coding agent' }).fill('Original draft');
  await page.getByRole('button', { name: 'Stash 1' }).click();
  await page.evaluate(() => window.__navigation.hold('prompt_stash_take'));
  await page.getByRole('dialog', { name: 'Project stash' }).getByRole('button', { name: 'Stash draft & pop' }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === 'prompt_stash_take').length)).toBe(1);
  await page.evaluate(() => {
    window.__navigation.respond('agent_view', { session: { cwd: '/srv/other' } });
    window.__navigation.open({ agent: { kind: 'agent', machine_id: 'build-box', machine_name: 'build-box', id: 'notice-two', agent: 'codex', title: 'Other session', cwd: '/srv/other', status: 'working', doing: null, started_at: 1, last_activity: 1, external: false } });
  });
  await page.locator('[data-stash-open="example/other"]:visible').click();
  const panel = page.getByRole('dialog', { name: 'Project stash' });
  await expect(panel).toContainText(second.name);
  const reads = await page.evaluate(() => window.__navigation.calls().filter(call => call.command === 'prompt_stash_list').length);
  await page.evaluate(() => window.__navigation.release('prompt_stash_take'));
  // The write says so in an event, which reads the list.
  await page.evaluate(project => window.__navigation.emit('prompt-stash-changed', project), first.name);
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === 'prompt_stash_list').length)).toBeGreaterThan(reads);
  await expect(panel).toBeVisible();
  await expect(panel).toContainText(second.name);
});
