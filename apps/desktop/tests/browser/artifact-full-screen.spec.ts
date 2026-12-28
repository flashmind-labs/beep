import { expect, test, type Page } from "@playwright/test";
import { exampleSession, openDesktop } from "./harness.ts";

test.use({ viewport: { width: 750, height: 832 }, hasTouch: true });

test("an artifact opens over the whole phone and Back leaves it", async ({ page }) => {
  const src = `data:text/html,${encodeURIComponent("<h1>Report</h1>")}`;
  await page.addInitScript(() => { Object.assign(window, { __BEEP_PHONE__: true }); });
  const session = exampleSession();
  await openDesktop(page, false, {
    mobile_paired: true, agent_artifact: { kind: "html", size: 15, src },
    agent_view: { session: { ...session, question: null }, plan: [], entries: [{ kind: "tool", text: "Artifact: /srv/project/report.html" }], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null },
  });
  await page.evaluate(agent => window.__navigation.open({ agent }), session);
  await page.getByRole("tab", { name: /Artifacts/ }).click();
  await expect(page.locator(".agartshow .agartframe")).toBeVisible();
  const shots = process.env.SHOTS;
  if (shots) await page.screenshot({ path: `${shots}/pane.png` });

  const full = page.getByRole("button", { name: "Full screen" });
  await full.click();
  const viewer = page.getByRole("dialog", { name: "report.html" });
  await expect(viewer).toBeVisible();
  expect(await viewer.boundingBox()).toEqual({ x: 0, y: 0, width: 750, height: 832 });
  const frame = viewer.locator("iframe");
  await expect(frame).toHaveAttribute("sandbox", "allow-scripts");
  await expect(viewer.frameLocator("iframe").getByRole("heading", { name: "Report" })).toBeVisible();
  expect((await frame.boundingBox())?.width).toBe(750);
  if (shots) await page.screenshot({ path: `${shots}/full.png` });

  // Android's Back sends Esc to what has the focus, here the page itself.
  await frame.focus();
  await frame.evaluate(el => el.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
  await expect(viewer).toBeHidden();
  await expect(full).toBeFocused();

  await full.click();
  await viewer.getByRole("button", { name: "Close" }).click();
  await expect(viewer).toBeHidden();
});

/// Opens a session with artifacts named `names`, whose reads give `artifact`, on its Artifacts tab.
async function openArtifacts(page: Page, artifact: unknown, names = ["report.html"], responses: Record<string, unknown> = {}) {
  await page.setViewportSize({ width: 1280, height: 900 });
  const session = exampleSession();
  await openDesktop(page, false, {
    agent_artifact: artifact, ...responses,
    agent_view: { session: { ...session, question: null }, plan: [], entries: names.map(name => ({ kind: "tool", text: `Artifact: /srv/project/${name}` })), earlier: 0, error: null, queued: 0, queued_messages: [], turns: 1, usage: null },
  });
  await page.evaluate(agent => window.__navigation.open({ agent }), session);
  await page.getByRole("tab", { name: /Artifacts/ }).click();
}

test("a web link in a full screen document opens in the browser", async ({ page }) => {
  await openArtifacts(page, { kind: "md", size: 9, html: '<p><a href="https://example.com/guide">Guide</a></p>' }, ["notes.md"]);
  await page.getByRole("button", { name: "Full screen" }).click();
  await page.getByRole("dialog", { name: "notes.md" }).getByRole("link", { name: "Guide" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "open_url").map(call => call.args))).toEqual([{ url: "https://example.com/guide" }]);
});
