import { expect, test } from "@playwright/test";
import { openDesktop, projectName } from "./harness.ts";

const NOW_MS = Date.UTC(2026, 10, 29, 14, 30, 0);
const NOW_SEC = Math.floor(NOW_MS / 1000);

function timelineFixtures() {
  const folder = "/srv/example/widget";
  const projects = [
    { name: projectName, url: `https://example.test/${projectName}`, machine_id: "build-box", machine_name: "build-box", folder, cloned: true },
  ];
  const running = [
    {
      kind: "agent",
      machine_id: "build-box",
      machine_name: "build-box",
      id: "sess-1",
      agent: "claude",
      title: "Build timeline",
      cwd: folder,
      status: "working",
      doing: "Running tests",
      started_at: NOW_MS - 3600_000,
      last_activity: NOW_MS - 60_000,
      external: false,
      question: null,
      assistant: false,
      persona: null,
    },
    {
      kind: "agent",
      machine_id: "gpu-box",
      machine_name: "gpu-box",
      id: "sess-2",
      agent: "codex",
      title: "Fix flaky test",
      cwd: "/srv/example/web",
      status: "idle",
      doing: null,
      started_at: NOW_MS - 7200_000,
      last_activity: NOW_MS - 600_000,
      external: false,
      question: null,
      assistant: false,
      persona: null,
    },
  ];
  const home = {
    machines: [
      { id: "build-box", name: "build-box", online: true, can_host: true, seen_at: NOW_MS, version: "0.9.0", env: null, apps: [], gpus: [], capabilities: [], agents: 1, stats: null },
      { id: "gpu-box", name: "gpu-box", online: true, can_host: true, seen_at: NOW_MS, version: "0.9.0", env: null, apps: [], gpus: [], capabilities: [], agents: 1, stats: null },
    ],
    projects,
    running,
    needs_you: [],
  };

  const turns = [
    {
      machine_id: "build-box",
      machine_name: "build-box",
      session: "sess-1",
      agent: "claude",
      cwd: folder,
      title: "Build timeline",
      at: NOW_SEC - 180,
      from: "user",
      text: "Wire the live session view beside the timeline",
      ended_at: null,
      stop: null,
      tools: [15, 45, 90],
      questions: [{ asked: 60, answered: null }],
      steers: [{ at: 30, text: "Keep the composer live" }],
      reply: "",
    },
    {
      machine_id: "gpu-box",
      machine_name: "gpu-box",
      session: "sess-2",
      agent: "codex",
      cwd: "/srv/example/web",
      title: "Fix flaky test",
      at: NOW_SEC - 720,
      from: "user",
      text: "Fix the flaky integration test",
      ended_at: NOW_SEC - 620,
      stop: "end_turn",
      tools: [12, 50],
      questions: [],
      steers: [],
      reply: "Stabilized the retry wait and verified 10 runs.",
    },
    {
      machine_id: "build-box",
      machine_name: "build-box",
      session: "sess-1",
      agent: "claude",
      cwd: folder,
      title: "Build timeline",
      at: NOW_SEC - 3 * 3600,
      from: "user",
      text: "Design the persistent turn log format",
      ended_at: NOW_SEC - 3 * 3600 + 120,
      stop: "end_turn",
      tools: [10, 40],
      questions: [],
      steers: [],
      reply: "Added TimelineLog with JSONL persistence and compaction.",
    },
  ];

  const recentEntries = [
    { kind: "user", text: "Wire the live session view beside the timeline", html: "<p>Wire the live session view beside the timeline</p>", sent_at: NOW_SEC - 180 },
    { kind: "agent", text: "Mounting the timeline next to the pane.", html: "<p>Mounting the timeline next to the pane.</p>", sent_at: NOW_SEC - 120 },
  ];
  const olderEntries = [
    { kind: "user", text: "Design the persistent turn log format", html: "<p>Design the persistent turn log format</p>", sent_at: NOW_SEC - 3 * 3600 },
    { kind: "agent", text: "Added TimelineLog with JSONL persistence and compaction.", html: "<p>Added TimelineLog with JSONL persistence and compaction.</p>", sent_at: NOW_SEC - 3 * 3600 + 120 },
  ];

  return {
    center_home: home,
    agent_sessions: running,
    agent_timeline: {
      turns,
      more: false,
      needs_update: [{ machine_id: "old-box", machine_name: "old-box" }],
    },
    agent_view: {
      session: running[0],
      plan: [],
      entries: recentEntries,
      earlier: 2,
      error: null,
      queued: 0,
      queued_messages: [],
      turns: 2,
      usage: null,
    },
    agent_older: {
      entries: olderEntries,
      earlier: 0,
    },
  };
}

test("horizontal timeline keeps left session column fixed, jumps to old turns via agent_older, and supports filters/split/keys", async ({ page }) => {
  await page.clock.setFixedTime(NOW_MS);
  await openDesktop(page, false, timelineFixtures());

  const navBtn = page.locator("#side").getByRole("button", { name: "Timeline", exact: true });
  await expect(navBtn).toBeVisible();
  await navBtn.click();

  const tl = page.locator("#timeline");
  await expect(tl).toBeVisible();
  await expect(tl.getByText("old-box needs an update to show here")).toBeVisible();
  await expect(tl.locator(".htl-left").getByText("Build timeline")).toBeVisible();
  await expect(tl.locator(".htl-left").getByText("Asks you")).toBeVisible();
  await expect(tl.locator(".htl-left").getByText("Fix flaky test")).toBeVisible();
  await expect(tl.getByText(/quiet/)).toBeVisible();

  // Live session pane opens in the split with the composer live
  await expect(page.locator("#pane-box")).toBeVisible();
  await expect(page.locator("#agmsg")).toBeVisible();

  // Horizontal scroll on the canvas leaves the fixed left session column completely stationary
  const leftBoxBefore = await tl.locator(".htl-left").boundingBox();
  await tl.locator(".htl-canvas-wrap").evaluate(el => { el.scrollLeft = 0; });
  const leftBoxAfter = await tl.locator(".htl-left").boundingBox();
  expect(leftBoxAfter?.x).toBe(leftBoxBefore?.x);
  expect(leftBoxAfter?.width).toBe(leftBoxBefore?.width);

  // Ctrl + scroll zooms past the buttons' scales
  const canvas = tl.locator(".htl-canvas");
  const widthBefore = (await canvas.boundingBox())!.width;
  await tl.locator(".htl-canvas-wrap").hover();
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, -50);
  await page.keyboard.up("Control");
  await expect.poll(async () => (await canvas.boundingBox())!.width).toBeGreaterThan(widthBefore);
  await expect(tl.getByRole("button", { name: "Normal" })).toHaveAttribute("aria-pressed", "false");
  await tl.getByRole("button", { name: "Normal" }).click();
  await expect.poll(async () => (await canvas.boundingBox())!.width).toBe(widthBefore);

  // A zoom button lands on now at its new scale
  const fromEnd = () => tl.locator(".htl-canvas-wrap").evaluate(el => el.scrollWidth - el.clientWidth - el.scrollLeft);
  await tl.getByRole("button", { name: "Wide" }).click();
  await expect.poll(fromEnd).toBeLessThan(2);
  await tl.getByRole("button", { name: "Normal" }).click();
  await expect.poll(fromEnd).toBeLessThan(2);

  // Clicking the older turn bar loads earlier transcript entries via agent_older and reveals that turn
  await tl.locator(".htl-turn", { hasText: "Design the persistent turn log format" }).click();
  await expect(page.locator("#pane-box").getByText("Added TimelineLog with JSONL persistence and compaction.")).toBeVisible();

  // Dragging the split divider resizes the bottom conversation panel and double-click resets it
  const divider = page.locator("#timeline-divider");
  await expect(divider).toBeVisible();
  const paneBefore = await page.locator("#pane-box").boundingBox();
  const divBox = await divider.boundingBox();
  expect(paneBefore && divBox).toBeTruthy();
  await page.mouse.move(divBox!.x + divBox!.width / 2, divBox!.y + divBox!.height / 2);
  await page.mouse.down();
  await page.mouse.move(divBox!.x + divBox!.width / 2, divBox!.y - 110, { steps: 4 });
  await page.mouse.up();
  const paneResized = await page.locator("#pane-box").boundingBox();
  expect(paneResized!.height).toBeGreaterThan(paneBefore!.height + 50);
  await divider.dblclick();
  const paneReset = await page.locator("#pane-box").boundingBox();
  expect(Math.abs(paneReset!.height - paneBefore!.height)).toBeLessThan(8);

  // Split toggle switches between bottom and right split
  await tl.getByRole("button", { name: "Split right" }).click();
  await expect(tl).toHaveClass(/split-right/);
  await expect(divider).toHaveAttribute("aria-orientation", "vertical");
  await tl.getByRole("button", { name: "Split bottom" }).click();
  await expect(tl).toHaveClass(/split-bottom/);
  await expect(divider).toHaveAttribute("aria-orientation", "horizontal");

  // Filter hides idle session when Active is selected
  await tl.getByRole("button", { name: /Active 1/ }).click();
  await expect(tl.locator(".htl-left").getByText("Fix flaky test")).toBeHidden();
  await tl.getByRole("button", { name: /All 2/ }).click();
  await expect(tl.locator(".htl-left").getByText("Fix flaky test")).toBeVisible();

  // Keyboard navigation moves between sessions and Enter opens
  await expect(tl.locator(".htl-foot")).toContainText("sessions");
  await expect(tl.locator(".htl-foot")).toContainText("turns");
  await expect(tl.locator(".htl-foot")).toContainText("open");
  await tl.locator(".htl-card").focus();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(tl.locator('.htl-srow[aria-current="true"]')).toContainText("Fix flaky test");
});
