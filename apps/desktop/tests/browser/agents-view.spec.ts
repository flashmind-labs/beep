import { expect, test } from "@playwright/test";
import { exampleSession, openDesktop } from "./harness.ts";

const lead = exampleSession({ title: "Build the CSV importer", status: "idle" as const, question: null });
const parent = { machine_id: lead.machine_id, id: lead.id, key: "", root: lead.id, root_machine_id: lead.machine_id, depth: 1 };
const member = (id: string, title: string, status: string, tokens: number) => ({ ...lead, id, title, status, parent, tokens, turns: 1 });
const turn = (session: string, at: number, seconds: number, more: object) => ({
  machine_id: lead.machine_id, machine_name: lead.machine_name, session, agent: "codex", cwd: lead.cwd, title: null, at, from: "agent", text: "", ended_at: at + seconds, stop: "end_turn",
  tools: [], tool_works: [], questions: [], steers: [], reply: "", root: session === lead.id ? null : lead.id, messages: [], ...more,
});
const brief = (text: string) => ({ at: 0, from: `${lead.id}@${lead.machine_name}`, text });

const family = {
  agents: [
    { ...lead, tokens: 212_000, turns: 3 }, member("impl", "implementer", "working", 238_000), member("test", "tester", "ended", 104_000),
    member("docs", "writer", "ended", 0), member("lint", "linter", "ended", 0),
  ],
  turns: [
    turn(lead.id, 1_000, 12, { from: "user", text: "Build the CSV importer, with a tester", tools: [3, 8], tool_works: ["read", "run"] }),
    turn("impl", 1_010, 34, { tools: [4, 12, 20, 28], tool_works: ["read", "edit", "edit", "run"], messages: [brief("Build importer.py from SPEC.md.")], reply: "importer.py is committed." }),
    turn("test", 1_012, 20, { tools: [5, 10], tool_works: ["read", "edit"], messages: [brief("Write tests from SPEC.md only.")], reply: "12 tests are written." }),
    turn(lead.id, 1_060, 40, { tools: [10, 25], tool_works: ["run", "other"] }),
    // After two quiet hours.
    turn(lead.id, 8_260, 40, { tools: [10], tool_works: ["run"] }),
  ],
  more: false,
  needs_update: [],
};

test("the Agents view shows a lane per agent, their messages in order, and sends to one", async ({ page }) => {
  // Minutes after the last turn: the axis ends at the work, not at now.
  await page.clock.setFixedTime((8_300 + 20 * 60) * 1000);
  const view = { session: lead, plan: [], earlier: 0, error: null, queued: 0, queued_messages: [], turns: 2, usage: null, entries: [{ kind: "user", text: "Build the CSV importer, with a tester" }] };
  await openDesktop(page, false, { agent_family: family, agent_view: view, agent_views: { [lead.id]: view } });
  await page.evaluate(agent => window.__navigation.open({ agent }), lead);
  await page.getByRole("radio", { name: "Agents" }).click();

  const agents = page.locator(".agmap");
  await expect(agents).toMatchAriaSnapshot(`
    - text: 5 agents · 5 messages · 0.6M tokens · 2:01:40
    - group "Agent timeline":
      - button "lead"
      - button "implementer"
      - button "tester"
      - button "2 agents with no recorded turns"
    - text: edit run read message dashed = waiting, no tokens
    - button /0:00 ?you to lead Build the CSV importer/ [pressed]
    - button /0:10 ?lead to implementer Build importer\\.py from SPEC\\.md\\./
    - button /0:12 ?lead to tester Write tests from SPEC\\.md only\\./
    - button /0:32 ?tester to lead 12 tests are written\\./
    - button /0:44 ?implementer to lead importer\\.py is committed\\./
    - heading "you to lead · 0:00" [level=3]
    - paragraph: Build the CSV importer, with a tester
    - button "Recipient to lead"
    - textbox "Message"
    - button "Send" [disabled]
  `);

  const timeline = agents.getByRole("group", { name: "Agent timeline" });
  await expect(timeline.locator(".htl-gap-pill")).toHaveText("2 h quiet");
  const canvas = (await timeline.locator(".htl-canvas-wrap").boundingBox())!;
  const last = (await timeline.locator(".htl-track.hue0").first().locator(".agspan").last().boundingBox())!;
  expect(canvas.x + canvas.width - (last.x + last.width)).toBeLessThan(80);
  await expect(timeline).not.toContainText("0 tok");
  // No tick's text is under a break's pill.
  expect(await timeline.evaluate(el => {
    const boxes = (name: string) => [...el.querySelectorAll(name)].map(one => one.getBoundingClientRect());
    return boxes(".htl-gap-pill").some(pill => boxes(".htl-tick").some(tick => tick.left < pill.right && pill.left < tick.right));
  })).toBe(false);
  await timeline.getByRole("button", { name: "2 agents with no recorded turns" }).click();
  await expect(timeline.getByRole("button", { name: "writer", exact: true })).toBeVisible();
  await expect(timeline).not.toContainText("0 tok");

  // Ctrl + scroll zooms around the pointer; scrolling and dragging pan; the names stay.
  const wrap = timeline.locator(".htl-canvas-wrap"), span = timeline.locator(".htl-track.hue1 .agspan"), names = timeline.locator(".htl-left");
  const scrolled = () => wrap.evaluate(el => el.scrollLeft);
  const overflow = () => wrap.evaluate(el => el.scrollWidth - el.clientWidth);
  const before = (await span.boundingBox())!, namesBefore = await names.boundingBox();
  await page.mouse.move(before.x + 1, before.y + before.height / 2);
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, -100);
  await page.mouse.wheel(0, -100);
  await page.keyboard.up("Control");
  await expect.poll(async () => (await span.boundingBox())!.width).toBeGreaterThan(before.width * 2);
  expect(Math.abs((await span.boundingBox())!.x - before.x)).toBeLessThan(3);

  let at = await scrolled();
  await page.mouse.wheel(60, 0);
  await expect.poll(scrolled).toBeGreaterThan(at);
  at = await scrolled();
  await page.mouse.down();
  await page.mouse.move(before.x + 41, before.y + before.height / 2, { steps: 4 });
  await page.mouse.up();
  await expect.poll(scrolled).toBeLessThan(at);
  // The drag's end opens nothing.
  await expect(agents.locator(".agmap-detail h3")).toHaveText("you to lead · 0:00");
  expect(await names.boundingBox()).toEqual(namesBefore);

  await timeline.locator(".agarcs circle").first().click();
  await expect(agents.locator(".agmap-detail h3")).toContainText("lead to implementer");
  await span.click();
  await expect(agents.locator(".agmap-detail h3")).toHaveText("implementer");
  await page.keyboard.down("Control");
  for (let i = 0; i < 6; i++) await page.mouse.wheel(0, 100);
  await page.keyboard.up("Control");
  await expect.poll(overflow).toBeLessThanOrEqual(0);

  // The focused canvas zooms, pans and fits by keys.
  await timeline.getByRole("region", { name: /Time axis/ }).focus();
  await page.keyboard.press("+");
  await page.keyboard.press("+");
  await expect.poll(overflow).toBeGreaterThan(0);
  at = await scrolled();
  await page.keyboard.press("ArrowRight");
  await expect.poll(scrolled).toBeGreaterThan(at);
  await page.keyboard.press("ArrowLeft");
  await expect.poll(scrolled).toBe(at);
  await page.keyboard.press("0");
  await expect.poll(overflow).toBeLessThanOrEqual(0);

  await agents.getByRole("button", { name: "implementer", exact: true }).click();
  await expect(agents.locator(".agmap-detail")).toContainText("0.2M tok · 1 turn");
  await agents.getByRole("textbox", { name: "Message" }).fill("Handle quoted newlines");
  await agents.getByRole("button", { name: "Send", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_steer").map(call => [call.args.session, call.args.steer])))
    .toEqual([["impl", { steer: { text: "Handle quoted newlines" } }]]);

  await expect(agents.getByRole("status")).toHaveText("Sent to implementer: Handle quoted newlines");
  // A member's page of the same family keeps the turns while it asks again.
  await page.evaluate(agent => { window.__navigation.hold("agent_family"); window.__navigation.open({ agent }); }, member("impl", "implementer", "working", 0));
  await page.getByRole("radio", { name: "Agents" }).click();
  await expect(agents.getByRole("group", { name: "Agent timeline" })).toBeVisible();
  await page.evaluate(agent => { window.__navigation.release("agent_family"); window.__navigation.open({ agent }); }, lead);
  await page.getByRole("radio", { name: "Agents" }).click();

  await page.getByRole("radio", { name: "Chat" }).click();
  await expect(page.locator("#agbody").getByText("Build the CSV importer")).toBeVisible();
});
