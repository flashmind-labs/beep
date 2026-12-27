import { expect, test, type Locator, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

test.use({ viewport: { width: 390, height: 844 }, hasTouch: true });

const parent = {
  kind: "agent" as const,
  machine_id: "build-box",
  machine_name: "build-box",
  id: "parent-one",
  agent: "agy",
  title: "Parent session",
  cwd: "/srv/project",
  status: "working" as "working" | "idle",
  doing: "Running subagents",
  started_at: 10,
  last_activity: 20,
  external: false,
  question: null,
  subagents: 2,
};

const childSession = {
  ...parent,
  id: "child-one",
  title: "Child session",
  doing: "Checking files",
  subagents: 0,
  parent: { machine_id: "build-box", id: "parent-one", key: "key-1" },
};

const nativeChild = {
  ...parent,
  id: "subagent:agy:native-one",
  title: "Native worker",
  external: true,
  subagents: 0,
};

const basePage = {
  plan: [{ content: "Run workers", status: "in_progress", started_at: 100, ended_at: null }],
  earlier: 200,
  error: null,
  queued: 0,
  queued_messages: [],
  turns: 2,
  usage: null,
};

const parentEntries = [
  { kind: "user", text: "First prompt", sent_at: 50 },
  { kind: "agent", text: "Earlier reply.\n\n".repeat(12), html: "<p>Earlier reply.</p>".repeat(12), sent_at: 60 },
  { kind: "user", text: "Spawn workers", sent_at: 90 },
  { kind: "tool", sent_at: 110, text: "Native worker [in_progress]\n[steps] 2\n[agent] self\n[session] subagent:agy:native-one" },
  { kind: "tool", sent_at: 120, text: "Child session [in_progress]\n[steps] 1\n[agent] agy on build-box\n[child] child-one@build-box working key-1" },
  { kind: "agent", text: "Started both workers.", html: "<p>Started both workers.</p>", sent_at: 130 },
];

async function openPhoneSession(page: Page, activeParent = parent) {
  const sessions = [activeParent, childSession];
  await openDesktop(page, false, {
    agent_sessions: sessions,
    project_sessions: sessions,
    agent_views: {
      [activeParent.id]: { ...basePage, session: activeParent, entries: parentEntries },
      [childSession.id]: { ...basePage, plan: [], earlier: 0, turns: 1, session: childSession, entries: [{ kind: "agent", text: "Inside child session.", html: "<p>Inside child session.</p>" }] },
      [nativeChild.id]: { ...basePage, plan: [], earlier: 0, turns: 1, session: nativeChild, entries: [{ kind: "agent", text: "Inside native worker.", html: "<p>Inside native worker.</p>" }] },
    },
  });
  await page.evaluate(agent => window.__navigation.open({ agent }), activeParent);
  await expect(page.locator("body")).toHaveClass(/mobile/);
}

async function raiseKeyboard(page: Page) {
  await page.locator("#agmsg").focus();
  await page.evaluate(() => {
    const vv = window.visualViewport!;
    Object.defineProperty(vv, "height", { configurable: true, get: () => 480 });
    Object.defineProperty(vv, "offsetTop", { configurable: true, get: () => 0 });
    vv.dispatchEvent(new Event("resize"));
  });
  await expect(page.locator("body")).toHaveClass(/mb-kbd/);
}

async function tapAt(page: Page, locator: Locator) {
  await locator.scrollIntoViewIfNeeded();
  const box = (await locator.boundingBox())!;
  await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2);
}

test("tapping running subagents in the conversation with the phone keyboard up opens their conversation", async ({ page }) => {
  await openPhoneSession(page);
  const nativeRow = page.locator(".dsubgrp [data-native]");
  await expect(nativeRow).toContainText("Native worker");

  await raiseKeyboard(page);
  await tapAt(page, nativeRow);
  await expect(page.locator("#agtitle")).toHaveText("Native worker");
  await expect(page.getByText("Inside native worker.")).toBeVisible();

  await tapAt(page, page.locator("#agnativeparent"));
  await expect(page.locator("#agtitle")).toHaveText("Parent session");

  await raiseKeyboard(page);
  const childRow = page.locator('.dsubgrp [data-kid="child-one@build-box"]');
  await tapAt(page, childRow);
  await expect(page.locator("#agtitle")).toHaveText("Child session");
  await expect(page.getByText("Inside child session.")).toBeVisible();
  await expect(page.locator("#agmsg")).not.toBeFocused();
});

test("tapping a subagent in the phone Subagents tab or Plan tray opens its chat view", async ({ page }) => {
  await openPhoneSession(page);
  await tapAt(page, page.locator('#agmnav button[data-mnav="subagents"]'));
  const subRow = page.locator(".agpview.subs [data-native]");
  await expect(subRow).toBeVisible();

  await tapAt(page, subRow);
  await expect(page.locator("#agtitle")).toHaveText("Native worker");
  await expect(page.locator("#agshell")).toHaveClass(/mb-log/);
  await expect(page.getByText("Inside native worker.")).toBeVisible();

  await tapAt(page, page.locator("#agnativeparent"));
  await expect(page.locator("#agtitle")).toHaveText("Parent session");

  await tapAt(page, page.locator(".ag-plan"));
  await tapAt(page, page.locator(".ag-steps button.it").first());
  await tapAt(page, page.locator(".ag-steps .subs [data-native]"));
  await expect(page.locator("#agtitle")).toHaveText("Native worker");
  await expect(page.getByText("Inside native worker.")).toBeVisible();
});
