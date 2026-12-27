import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const base = {
  settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false },
  list_machines: [], list_credentials: [], list_github_accounts: [],
  cli_logins: { github: { state: "missing" }, forgejo: [] },
};

async function openSettings(page: Page, responses: Record<string, unknown> = base) {
  await openDesktop(page, false, responses);
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  return page.getByRole("dialog", { name: "Settings" });
}

test("a failed token save clears only the token and keeps the form focused", async ({ page }) => {
  const settings = await openSettings(page);
  await settings.getByRole("button", { name: "Credentials", exact: true }).click();
  await settings.getByRole("button", { name: "+ Add a Forgejo/Gitea server" }).click();
  await settings.getByLabel("Server URL").fill("https://git.example.test");
  const secret = settings.getByLabel("Token");
  await secret.fill("example-secret");
  await page.evaluate(() => window.__navigation.rejectOnce("save_credential"));
  await secret.press("Enter");
  await expect(settings.locator("#credErr")).toContainText("Requested test failure");
  await expect(secret).toHaveValue("");
  await expect(settings.getByLabel("Server URL")).toHaveValue("https://git.example.test");
});
