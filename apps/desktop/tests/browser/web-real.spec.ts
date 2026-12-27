import { expect, test, type Page } from "@playwright/test";
import { createHmac } from "node:crypto";

// Drives a running `beep-web`, not a stand-in for its commands: tests/e2e/web/run.sh runs it
// against the container. It needs a server with a password, a project on the web device, and a
// coding agent there that answers "The stand-in ran 100 commands."
//
//   BEEP_WEB_REAL       its address, as BEEP_WEB_URL or http://127.0.0.1:47130
//   BEEP_WEB_PASSWORD   the password
//   BEEP_WEB_TOTP       the authenticator's secret, in base32, where a login takes a code
//   BEEP_WEB_PROJECT    the project's name, local/demo by default
//   BEEP_WEB_DEVICE     the web device's name, where other devices with the project have agents
const address = process.env.BEEP_WEB_REAL ?? "";
const password = process.env.BEEP_WEB_PASSWORD ?? "";
const project = process.env.BEEP_WEB_PROJECT ?? "local/demo";
const device = process.env.BEEP_WEB_DEVICE ?? "";
const REPLY = "The stand-in ran 100 commands.";
/// How long an authenticator code lasts.
const STEP = 30_000;

test.skip(!address, "BEEP_WEB_REAL names no server");
// A local certificate authority signs the address the script gives.
test.use({ ignoreHTTPSErrors: true });

/// The authenticator code for `secret`, in base32, at `time`.
function code(secret: string, time = Date.now()): string {
  const bits = [...secret].map(c => "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".indexOf(c).toString(2).padStart(5, "0")).join("");
  const key = Buffer.from((bits.match(/.{8}/g) ?? []).map(byte => Number.parseInt(byte, 2)));
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(Math.floor(time / STEP)));
  const hash = createHmac("sha1", key).update(counter).digest();
  const at = hash.readUInt8(hash.length - 1) & 15;
  return String((hash.readUInt32BE(at) & 0x7fffffff) % 1_000_000).padStart(6, "0");
}

async function logIn(page: Page) {
  await page.goto(`${address}/login`);
  await page.getByLabel("Password", { exact: true }).fill(password);
  const secret = process.env.BEEP_WEB_TOTP;
  if (secret) {
    // A code is taken once, and the one for now may be used already: wait for the next.
    await page.waitForTimeout(STEP - (Date.now() % STEP) + 1_000);
    await page.getByLabel("Code from the authenticator app").fill(code(secret));
  }
  await page.getByRole("button", { name: "Log in" }).click();
  await page.waitForURL(`${address}/`);
}

/// Starts the next task with OpenCode on the web device, where the project is on other devices
/// that have an agent too: the composer then names one and offers the others, once they have
/// told what they have.
async function startOnTheWeb(page: Page) {
  const picker = page.getByRole("button", { name: /^(Claude Code|Codex|OpenCode|flsh)( \S+)?$/ });
  const machine = page.getByRole("menuitem", { name: "Machine" });
  const agent = page.getByRole("menuitem", { name: "Agent and model" });
  await expect(async () => {
    await picker.click();
    await expect(agent).toBeVisible();
    const offered = await machine.isVisible();
    // With its menu open, Escape closes that; without one it would leave the project.
    if (!offered) await page.keyboard.press("Escape");
    expect(offered).toBe(true);
  }).toPass({ timeout: 30_000 });
  await machine.click();
  await page.getByRole("menuitem", { name: device, exact: true }).click();
  await picker.click();
  await agent.click();
  const harnesses = page.getByRole("dialog", { name: "Harness, model and thinking" });
  await harnesses.getByRole("button", { name: "OpenCode", exact: true }).click();
  await page.keyboard.press("Escape");
  await expect(picker).toHaveText(new RegExp(`^OpenCode ?${device}$`));
}

test("a browser logs in, opens a synced project and talks to an agent", async ({ page }) => {
  test.setTimeout(90_000);
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(String(error)));
  // A browser that was never here is asked what this computer is for, over everything else.
  const first = page.getByRole("dialog", { name: "First run" });
  await page.addLocatorHandler(first, async () => {
    await first.getByRole("button", { name: /Start here/ }).click();
    await page.getByRole("button", { name: "Later" }).click();
  });
  await logIn(page);
  await expect(page.getByRole("heading", { name: "Home" })).toBeVisible();

  // The sidebar's row, which also counts the sessions that run there.
  const name = project.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&");
  const sidebar = page.getByRole("button", { name: new RegExp(`^${name}( \\d+)?$`) });
  await sidebar.click();
  await expect(page.getByRole("heading", { name: project })).toBeVisible();
  if (device) await startOnTheWeb(page);
  await page.getByRole("textbox", { name: "Task for a coding agent" }).fill("Say what you did");
  await page.keyboard.press("Enter");
  const reply = page.getByText(REPLY).last();
  await expect(reply).toBeVisible({ timeout: 30_000 });
  await page.screenshot({ path: test.info().outputPath("reply.png") });

  await page.reload();
  // The session's own page, not Home, which shows the reply too.
  await expect(page.locator("#agconv").getByText(REPLY).last()).toBeVisible({ timeout: 30_000 });
  await page.screenshot({ path: test.info().outputPath("reloaded.png") });
  expect(errors).toEqual([]);
});
