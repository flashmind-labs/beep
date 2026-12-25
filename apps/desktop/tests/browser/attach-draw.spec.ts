import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const session = { kind: "agent" as const, machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Sketches", cwd: "/srv/project", status: "idle", doing: null, started_at: 1, last_activity: 1, external: false };
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=", "base64");
const PHONES = { "a folded phone": { width: 390, height: 844 }, "an unfolded phone": { width: 750, height: 832 } };

interface SentImage { name: string; mime: string; data: string }

async function openSession(page: Page) {
  await openDesktop(page, false, {
    agent_view: { session, model: null, plan: [], earlier: 0, error: null, turns: 1, queued: 0, queued_messages: [], entries: [{ kind: "agent", text: "Hi." }] },
    agent_steer: [], outbox_attach: true, mobile_paired: true, agent_upload_send: "/cache/uploads/notes.txt",
  });
  await page.evaluate(agent => window.__navigation.open({ agent }), session);
  await expect(page.locator("#agmsg")).toBeVisible();
}

const plus = (page: Page) => page.getByRole("button", { name: "Attach files" });
const sheet = (page: Page) => page.getByRole("dialog", { name: "Draw" });
const count = (page: Page) => page.locator("#agfield .attachment-count");
const choose = async (page: Page, item: string) => { await plus(page).click(); await page.getByRole("menuitem", { name: item }).click(); };
const calls = (page: Page, ...commands: string[]) => page.evaluate(names => window.__navigation.calls().filter(call => names.includes(call.command)), commands);
const shot = async (page: Page, name: string) => { if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/${name}.png` }); };

/// Draws a line across the paper, from `from` to `to` as parts of its size.
async function line(page: Page, from: [number, number] = [.2, .3], to: [number, number] = [.8, .6]) {
  const box = await page.locator(".dw-paper").boundingBox();
  if (!box) throw new Error("No paper");
  await page.mouse.move(box.x + box.width * from[0], box.y + box.height * from[1]);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * to[0], box.y + box.height * to[1], { steps: 12 });
  await page.mouse.up();
}

/// The pictures the messages carried, wherever they joined them.
async function sentImages(page: Page): Promise<SentImage[]> {
  const sent = await calls(page, "agent_steer", "outbox_attach", "agent_begin");
  return page.evaluate(list => {
    const images: { name: string; mime: string; data: string }[] = [];
    const visit = (value: unknown) => {
      if (Array.isArray(value)) value.forEach(visit);
      else if (value && typeof value === "object") {
        const { name, mime, data } = value as Record<string, unknown>;
        if (typeof name === "string" && typeof mime === "string" && typeof data === "string") images.push({ name, mime, data });
        else Object.values(value).forEach(visit);
      }
    };
    visit(list);
    return images;
  }, sent);
}

/// How many dark pixels a picture has, its size and its corner.
const look = (page: Page, data: string) => page.evaluate(async source => {
  const image = new Image();
  image.src = `data:image/png;base64,${source}`;
  await image.decode();
  const canvas = document.createElement("canvas");
  canvas.width = image.width; canvas.height = image.height;
  const cx = canvas.getContext("2d");
  if (!cx) throw new Error("No canvas");
  cx.drawImage(image, 0, 0);
  const pixels = cx.getImageData(0, 0, canvas.width, canvas.height).data;
  let dark = 0;
  for (let at = 0; at < pixels.length; at += 4) if (pixels[at] < 128) dark++;
  return { width: image.width, height: image.height, dark, corner: pixels[0] };
}, data);

test("the + picks files on a computer and closes its own menu", async ({ page }) => {
  await openSession(page);
  await page.locator("#agmsg").focus();
  await plus(page).click();
  await expect(page.getByRole("menuitem")).toHaveText(["Files", "Draw"]);
  await shot(page, "menu-desktop");
  const menu = await page.locator(".cc-menu").boundingBox(), button = await plus(page).boundingBox();
  expect(menu && button && menu.y + menu.height <= button.y).toBe(true);
  await plus(page).click();
  await expect(page.locator(".cc-menu")).toHaveCount(0);

  const chooser = page.waitForEvent("filechooser");
  await choose(page, "Files");
  expect((await chooser).isMultiple()).toBe(true);
  await (await chooser).setFiles([{ name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("Hello") }, { name: "dot.png", mimeType: "image/png", buffer: PNG }]);
  await expect(count(page)).toHaveText("2 files");
  await expect(page.locator("#agmsg")).toBeFocused();
});

test("a drawing is sent at once with what is typed", async ({ page }) => {
  await openSession(page);
  await page.locator("#agmsg").fill("What is this?");
  await choose(page, "Draw");
  await expect(sheet(page).getByRole("button", { name: "Send" })).toBeDisabled();
  await expect(sheet(page).getByRole("button", { name: "Add to message" })).toBeDisabled();
  // Keys typed over the page stay out of the message.
  await page.keyboard.type("x");
  await line(page);
  await shot(page, "draw-desktop");
  await sheet(page).getByRole("button", { name: "Send" }).click();
  await expect(sheet(page)).toHaveCount(0);

  await expect.poll(async () => (await sentImages(page)).map(({ name, mime }) => ({ name, mime }))).toEqual([{ name: "Drawing.png", mime: "image/png" }]);
  expect(JSON.stringify(await calls(page, "agent_steer"))).toContain("What is this?");
  await expect(page.locator("#agmsg")).toHaveValue("");
  await expect(count(page)).toHaveCount(0);
  const seen = await look(page, (await sentImages(page))[0].data);
  expect(Math.max(seen.width, seen.height)).toBeLessThanOrEqual(1536);
  expect(seen.dark).toBeGreaterThan(500);
  expect(seen.corner).toBe(255);

  // A sent drawing is gone from the page.
  await choose(page, "Draw");
  await expect(page.locator(".dw-hint")).toBeVisible();
});

test("a drawing alone is a message", async ({ page }) => {
  await openSession(page);
  await choose(page, "Draw");
  await line(page);
  await sheet(page).getByRole("button", { name: "Send" }).click();
  await expect.poll(async () => (await sentImages(page)).length).toBe(1);
});

test("a closed page keeps its drawing, and undo and redo step through it", async ({ page }) => {
  await openSession(page);
  await choose(page, "Draw");
  await line(page);
  await page.keyboard.press("Escape");
  await expect(sheet(page)).toHaveCount(0);

  await choose(page, "Draw");
  await expect(page.locator(".dw-hint")).toHaveCount(0);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(page.locator(".dw-hint")).toBeVisible();
  await page.getByRole("button", { name: "Redo" }).click();
  await page.getByRole("button", { name: "Clear" }).click();
  await expect(page.locator(".dw-hint")).toBeVisible();
  await page.getByRole("button", { name: "Undo" }).click();
  await page.getByRole("button", { name: "Add to message" }).click();
  await expect(count(page)).toHaveText("1 file");
  expect(await sentImages(page)).toEqual([]);
});

test("the eraser removes ink", async ({ page }) => {
  await openSession(page);
  const send = async (nth: number) => {
    await sheet(page).getByRole("button", { name: "Send" }).click();
    await expect.poll(async () => (await sentImages(page)).length).toBe(nth);
    return look(page, (await sentImages(page))[nth - 1].data);
  };
  await choose(page, "Draw");
  await line(page, [.2, .5], [.8, .5]);
  const whole = await send(1);
  await choose(page, "Draw");
  await line(page, [.2, .5], [.8, .5]);
  await page.getByRole("button", { name: "Eraser" }).click();
  await line(page, [.5, .5], [.8, .5]);
  const part = await send(2);
  expect(part.dark).toBeGreaterThan(0);
  expect(part.dark).toBeLessThan(whole.dark * .7);
});

test("opening another session closes the page and sends nothing", async ({ page }) => {
  await openSession(page);
  await choose(page, "Draw");
  await line(page);
  await page.evaluate(agent => window.__navigation.open({ agent }), { ...session, id: "notice-two", title: "Another" });
  await expect(sheet(page)).toHaveCount(0);
  expect(await sentImages(page)).toEqual([]);
});

test("a new session starts with a drawing", async ({ page }) => {
  await openDesktop(page, false, {
    agent_hosts: [{ machine_id: session.machine_id, machine_name: session.machine_name, agents: ["codex"], home: "/srv", workspace: null, capabilities: [], assistant: true }],
    agent_sessions: [], agent_begin: { session: { ...session, cwd: "/srv", assistant: false }, why: "" }, agent_upload_send: "/cache/uploads/Drawing.png",
  });
  await page.evaluate(() => window.__navigation.open("report"));
  await page.getByRole("button", { name: "Debug with an agent" }).click();
  await page.locator("#agprompt").fill("Build this");
  await choose(page, "Draw");
  await line(page);
  await shot(page, "draw-new-session");
  await sheet(page).getByRole("button", { name: "Send" }).click();
  await expect.poll(async () => (await sentImages(page)).map(image => image.name)).toEqual(["Drawing.png"]);
  expect(JSON.stringify(await calls(page, "agent_begin"))).toContain("Build this");
});

for (const [phone, viewport] of Object.entries(PHONES)) test.describe(`on ${phone}`, () => {
  test.use({ hasTouch: true, viewport });

  test("photos, files and a drawing that fills the screen", async ({ page }) => {
    await page.addInitScript(() => { Object.assign(window, { __BEEP_PHONE__: true }); });
    await openSession(page);
    const name = phone.replace(/ /g, "-");
    await shot(page, `rest-${name}`);
    // The + is there before the field is tapped.
    await plus(page).tap();
    await expect(page.getByRole("menuitem")).toHaveText(["Photos", "Files", "Draw"]);
    const chooser = page.waitForEvent("filechooser");
    await page.getByRole("menuitem", { name: "Photos" }).tap();
    expect(await (await chooser).element().getAttribute("accept")).toBe("image/*");
    await (await chooser).setFiles({ name: "dot.png", mimeType: "image/png", buffer: PNG });
    await expect(count(page)).toHaveText("1 file");
    await expect(page.locator("#agfield .uptiles")).toHaveCount(0);
    await shot(page, `attached-${name}`);

    await page.locator("#agmsg").tap();
    await plus(page).tap();
    await expect(page.getByRole("menuitem")).toHaveCount(3);
    await expect.poll(async () => {
      const menu = await page.locator(".cc-menu").boundingBox(), button = await plus(page).boundingBox();
      return !!menu && !!button && menu.y >= 0 && Math.abs(button.y - menu.y - menu.height - 6) <= 2;
    }).toBe(true);
    await shot(page, `menu-${name}`);
    await page.getByRole("menuitem", { name: "Draw" }).tap();

    await expect.poll(() => page.locator(".dw-sheet").boundingBox()).toMatchObject({ x: 0, y: 0, ...viewport });
    for (const button of await sheet(page).getByRole("button").all()) {
      const at = await button.boundingBox();
      expect(at && at.x >= 0 && at.x + at.width <= viewport.width && at.width >= 40 && at.height >= 40).toBe(true);
    }
    await line(page);
    await shot(page, `draw-${name}`);

    // Folding the phone keeps the drawing.
    await page.setViewportSize({ width: 360, height: 700 });
    await expect(page.locator(".dw-sheet")).toHaveCSS("width", "360px");
    await shot(page, `draw-${name}-to-360`);
    // What Undo brings back after Clear fits the smaller paper too.
    const ink = () => page.locator(".dw-paper canvas").first().evaluate(node => {
      const canvas = node as HTMLCanvasElement, data = canvas.getContext("2d")?.getImageData(0, 0, canvas.width, canvas.height).data ?? [];
      let drawn = 0;
      for (let at = 3; at < data.length; at += 4) if (data[at]) drawn++;
      return drawn;
    });
    await expect.poll(ink).toBeGreaterThan(0);
    const fitted = await ink();
    await page.getByRole("button", { name: "Clear" }).click();
    await expect.poll(ink).toBe(0);
    await page.getByRole("button", { name: "Undo" }).click();
    await expect.poll(ink).toBe(fitted);
    await page.keyboard.press("Escape");
    await expect(sheet(page)).toHaveCount(0);
    expect(await sentImages(page)).toEqual([]);
  });
});

test.describe("touch", () => {
  test.use({ hasTouch: true, viewport: PHONES["a folded phone"] });

  test("a stroke from the left edge draws, and does not go back", async ({ page, browserName }) => {
    test.skip(browserName !== "chromium", "Touch input is sent through Chromium's protocol");
    await openSession(page);
    await plus(page).tap();
    await page.getByRole("menuitem", { name: "Draw" }).tap();
    const box = await page.locator(".dw-paper").boundingBox();
    if (!box) throw new Error("No paper");
    const cdp = await page.context().newCDPSession(page), y = box.y + 100;
    await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: box.x + 4, y }] });
    for (let x = 20; x <= 260; x += 40) await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [{ x: box.x + x, y }] });
    await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    await expect(sheet(page)).toBeVisible();
    await expect(page.locator("#agmsg")).toBeAttached();
    await sheet(page).getByRole("button", { name: "Send" }).tap();
    await expect.poll(async () => (await sentImages(page)).length).toBe(1);
  });
});
