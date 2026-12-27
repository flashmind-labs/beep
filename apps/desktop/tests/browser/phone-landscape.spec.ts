import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const session = {
  machine_id: "build-box", machine_name: "build-box", id: "s", agent: "codex",
  title: "Retry the sync upload", cwd: "/srv/project", status: "working", external: false,
  doing: null, question: null, started_at: 1, last_activity: 1,
};
const view = {
  session, model: null, plan: [], earlier: 0, error: null, turns: 2,
  entries: [...Array.from({ length: 11 }, (_, i) => ({ kind: i % 2 ? "assistant" : "user", text: `Message ${i}` })), { kind: "agent", text: "Read `src/upload.rs` first.", html: "<p>Read <code>src/upload.rs</code> first.</p>" }],
  queued: 0, queued_messages: [],
};

// A touch screen this small takes the phone layout, as a phone does, without the pairing screen.
test.use({ hasTouch: true, isMobile: true });

const home = {
  machines: [], running: [], coming_up: null, updates: null,
  projects: [{ name: "example/app", url: "https://example.test/example/app", machine_id: "build-box", machine_name: "build-box", folder: "/srv/project", cloned: true }],
  needs_you: [],
};

test("a file opened from the log takes a phone's screen", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDesktop(page, false, { agent_view: view, center_home: home });
  await page.evaluate(agent => window.__navigation.open({ agent: { ...agent, kind: "agent" } }), session);
  await expect(page.locator("#agmnav [aria-selected=true]")).toHaveText("Chat");
  await page.locator('code.fref[data-file^="src/upload.rs"]').click();
  await expect(page.locator(".agconv")).toBeHidden();
  await expect(page.locator("#agmnav [aria-selected=true]")).toHaveText("upload.rs");
});
