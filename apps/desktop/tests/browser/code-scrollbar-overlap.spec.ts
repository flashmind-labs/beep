import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";

test("wide code blocks and tables in chat do not overlap text below when scrollbars take space", async ({ page }) => {
  const wideLine = Array.from({ length: 12 }, (_, i) => `config_file_${i}_example.json`).join("  ");
  await openDesktop(page, false, {
    agent_view: {
      session: { status: "idle", question: null },
      entries: [
        {
          kind: "user",
          text: `Nope, not true\n\n\`\`\`\n$ ls dir/\n${wideLine}\n\`\`\`\n\nthis is below the code block`,
          html: `<p>Nope, not true</p><pre><code>$ ls dir/\n${wideLine}</code></pre><p>this is below the code block</p>`,
          sent_at: 1794579242,
        },
        {
          kind: "agent",
          text: "Summary table",
          html: `<p>Before table</p><table><thead><tr><th>Column A</th><th>Column B</th><th>Column C</th></tr></thead><tbody><tr><td><code>${wideLine}</code></td><td><code>${wideLine}</code></td><td><code>${wideLine}</code></td></tr></tbody></table><p>this is below the table</p>`,
          sent_at: 1794579245,
        },
      ],
    },
  });
  await page.evaluate(() => window.__navigation.open({
    agent: {
      kind: "agent",
      machine_id: "build-box",
      machine_name: "build-box",
      id: "notice-one",
      agent: "codex",
      title: "Example session",
      cwd: "/srv/project",
      status: "idle",
      doing: null,
      started_at: 1,
      last_activity: 1,
      external: false,
    },
  }));

  // Simulate non-overlay desktop scrollbars (e.g. macOS "Show scroll bars: Always").
  await page.addStyleTag({
    content: "*::-webkit-scrollbar { height: 15px; width: 15px; }",
  });

  const userPre = page.locator(".dcoderen.user.md .said pre").first();
  const userAfter = page.locator(".dcoderen.user.md .said p").last();
  await expect(userPre).toBeVisible();
  await expect(userAfter).toHaveText("this is below the code block");

  const userMetrics = await page.evaluate(() => {
    const bubble = document.querySelector<HTMLElement>(".dcoderen.user.md");
    const pre = document.querySelector<HTMLElement>(".dcoderen.user.md .said pre");
    const after = document.querySelector<HTMLElement>(".dcoderen.user.md .said p:last-of-type");
    if (!bubble || !pre || !after) throw new Error("missing user prompt elements");
    const br = bubble.getBoundingClientRect();
    const pr = pre.getBoundingClientRect();
    const ar = after.getBoundingClientRect();
    return {
      canScrollX: pre.scrollWidth > pre.clientWidth,
      gap: ar.top - pr.bottom,
      contained: br.bottom >= ar.bottom,
    };
  });
  expect(userMetrics.canScrollX).toBe(true);
  expect(userMetrics.gap).toBeGreaterThanOrEqual(4);
  expect(userMetrics.contained).toBe(true);

  const tableMetrics = await page.evaluate(() => {
    const table = document.querySelector<HTMLElement>(".dcoderen.agent.md table");
    const after = document.querySelector<HTMLElement>(".dcoderen.agent.md p:last-of-type");
    if (!table || !after) throw new Error("missing agent table elements");
    const tr = table.getBoundingClientRect();
    const ar = after.getBoundingClientRect();
    return {
      canScrollX: table.scrollWidth > table.clientWidth,
      gap: ar.top - tr.bottom,
    };
  });
  expect(tableMetrics.canScrollX).toBe(true);
  expect(tableMetrics.gap).toBeGreaterThanOrEqual(4);
});
