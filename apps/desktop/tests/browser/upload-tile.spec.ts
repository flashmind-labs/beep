import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const row = { kind: "agent" as const, machine_id: "build-box", machine_name: "build-box", id: "tile-one", agent: "codex", title: "Tiles", cwd: "/srv/project", status: "idle", doing: null, started_at: 1, last_activity: 1, external: false };

/// A red picture, so a reveal that has not reached color reads as gray.
const red = (page: Page) => page.evaluate(() => {
  const canvas = document.createElement("canvas");
  canvas.width = 400;
  canvas.height = 300;
  const cx = canvas.getContext("2d");
  if (!cx) throw new Error("Canvas unavailable");
  cx.fillStyle = "#d33";
  cx.fillRect(0, 0, 400, 300);
  return canvas.toDataURL("image/png").split(",")[1];
});

/// Opens the session with an image dropped on it whose upload the machine never finishes.
async function dropped(page: Page) {
  await openDesktop(page, false, { agent_view: { session: row, model: null, plan: [], earlier: 0, error: null, turns: 0, queued: 0, queued_messages: [], entries: [] } });
  await page.evaluate(agent => window.__navigation.open({ agent }), row);
  await page.evaluate(() => {
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = <T>(command: string, args?: Record<string, unknown>) => command === "agent_upload_send" ? new Promise<T>(() => {}) : invoke<T>(command, args);
  });
  const png = await red(page);
  // Too big to go inline: it uploads.
  await page.locator('#agfield input[type="file"]').setInputFiles({ name: "shot.png", mimeType: "image/png", buffer: Buffer.concat([Buffer.from(png, "base64"), Buffer.alloc(3 * 1024 * 1024)]) });
  const id = await page.evaluate(() => window.__navigation.calls().find(call => call.command === "agent_upload_stage")?.args?.id);
  expect(id).toEqual(expect.any(String));

  return { id, size: await page.evaluate(() => window.__navigation.calls().find(call => call.command === "agent_upload_stage")?.args?.size) };
}

const middle = (page: Page) => page.locator(".uptile canvas").evaluate((canvas: HTMLCanvasElement) => {
  const [r, g, b] = canvas.getContext("2d")!.getImageData(canvas.width / 2, canvas.height / 2, 1, 1).data;
  return { r, g, b };
});

test("an image on its way is a tile that reveals as the machine's progress is pushed", async ({ page }) => {
  const { id, size } = await dropped(page);
  const tile = page.locator(".uptile");
  await expect(tile).toHaveCount(1);
  await expect(tile).toContainText("shot.png");

  await page.evaluate(({ id, size }) => window.__navigation.emit("agent-upload-progress", { id, done: size * 0.4, size }), { id, size: Number(size) });
  await expect(tile).toHaveAttribute("aria-valuenow", "40");
  await expect(tile.locator("small")).toHaveText("40%");
  const half = await middle(page);
  expect(Math.abs(half.r - half.b), "gray before color").toBeLessThan(40);

  await page.evaluate(({ id, size }) => window.__navigation.emit("agent-upload-progress", { id, done: size, size }), { id, size: Number(size) });
  await expect.poll(async () => (await middle(page)).r).toBeGreaterThan(180);
});

test("under Reduce Motion the tile shows the whole picture and only the percentage moves", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const { id, size } = await dropped(page);
  await page.evaluate(({ id, size }) => window.__navigation.emit("agent-upload-progress", { id, done: size * 0.2, size }), { id, size: Number(size) });
  await expect(page.locator(".uptile small")).toHaveText("20%");
  await expect.poll(async () => (await middle(page)).r).toBeGreaterThan(180);
});

test("a small picture that goes inline still lands as a tile, then leaves its chip", async ({ page }) => {
  await openDesktop(page, false, { agent_view: { session: row, model: null, plan: [], earlier: 0, error: null, turns: 0, queued: 0, queued_messages: [], entries: [] } });
  await page.evaluate(agent => window.__navigation.open({ agent }), row);
  const png = await red(page);
  await page.locator('#agfield input[type="file"]').setInputFiles({ name: "small.png", mimeType: "image/png", buffer: Buffer.from(png, "base64") });
  const tile = page.locator(".uptile");
  await expect(tile).toHaveCount(1);
  await expect(tile.locator("small")).toHaveText("attached");
  await expect(page.locator("#agfield .attachment-count")).toHaveText("1 file");
  // The file count leads, with the landing picture on the row under it.
  const [count, landing] = await Promise.all([page.locator("#agfield .attachment-count").boundingBox(), tile.boundingBox()]);
  expect(count && landing && count.y + count.height <= landing.y && Math.abs(count.x - landing.x) <= 2).toBe(true);
  await expect(tile).toHaveCount(0);
  expect(await page.evaluate(() => window.__navigation.calls().some(call => call.command === "agent_upload_stage"))).toBe(false);
});
