import { expect, test } from "@playwright/test";
import { readFile } from "node:fs/promises";
import { openWeb } from "./web-env.ts";

const QUERY = "client_id=abc&redirect_uri=http%3A%2F%2F127.0.0.1%3A5000%2Fcallback&response_type=code&allow=true";

test("the consent page asks for the login, names the client and goes where the answer says", async ({ page }) => {
  let loggedIn = false;
  const sent: unknown[] = [];
  await page.route("https://beep.test/**", async route => {
    const request = route.request(), path = new URL(request.url()).pathname;
    if (path === "/api/login") {
      if (request.method() === "POST") {
        loggedIn = true;
        return route.fulfill({ json: { done: true } });
      }
      return route.fulfill({ json: { setup: false, code: false, loggedIn } });
    }
    if (path === "/api/authorize") return route.fulfill({ json: { name: "Claude", returnsTo: "127.0.0.1:5000", local: true, access: "control", code: false } });
    if (path === "/api/authorize/answer") {
      sent.push(request.postDataJSON());
      return sent.length === 1
        ? route.fulfill({ status: 401, json: { error: "Wrong password or code." } })
        : route.fulfill({ json: { location: "http://127.0.0.1:5000/callback?code=xyz" } });
    }
    const file = path === "/authorize" ? "login.html" : path.slice(1);
    const contentType = file.endsWith(".js") ? "text/javascript" : file.endsWith(".css") ? "text/css" : "text/html";
    await readFile(new URL(`../../dist/${file}`, import.meta.url)).then(body => route.fulfill({ body, contentType }), () => route.fulfill({ status: 404 }));
  });
  await page.route("http://127.0.0.1:5000/**", route => route.fulfill({ body: "back" }));

  await page.goto(`https://beep.test/authorize?${QUERY}`);
  await page.getByLabel("Password", { exact: true }).fill("correct horse battery");
  await page.getByRole("button", { name: "Log in" }).click();
  await expect(page.getByRole("radio", { name: /^Read/ })).toBeChecked();
  await expect(page.getByLabel("Password", { exact: true })).toHaveCount(0);
  expect(await page.locator("main").ariaSnapshot()).toMatchSnapshot("consent.txt");

  await page.getByRole("radio", { name: /^Control/ }).check();
  await page.getByLabel("Password", { exact: true }).fill("wrong");
  await page.getByRole("button", { name: "Allow" }).click();
  await expect(page.getByRole("alert")).toHaveText("Wrong password or code.");
  await page.getByLabel("Password", { exact: true }).fill("correct horse battery");
  await page.getByRole("button", { name: "Allow" }).click();
  await page.waitForURL("http://127.0.0.1:5000/callback?code=xyz");
  expect(sent[1]).toEqual({ client_id: "abc", redirect_uri: "http://127.0.0.1:5000/callback", response_type: "code", allow: true, access: "control", password: "correct horse battery" });
});

test("Settings lists a connected assistant and Revoke removes it", async ({ page }) => {
  const rows = [{ id: 7, name: "Claude", access: "read", created: 1_700_000_000, used: Math.floor(Date.now() / 1000) - 2 * 3600 }];
  await openWeb(page, { settings: { name: "web-box", version: "0.1.0" } });
  await page.route("**/api/assistants**", route => {
    if (route.request().method() !== "DELETE") return route.fulfill({ json: rows });
    rows.pop();
    return route.fulfill({ status: 204 });
  });
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const sheet = page.getByRole("dialog", { name: "Settings" });
  await sheet.getByRole("button", { name: "Assistants", exact: true }).click();
  const section = sheet.locator("#set-assistants-sec");
  await expect(section.getByRole("button", { name: "Revoke Claude" })).toBeVisible();
  expect(await section.ariaSnapshot()).toMatchSnapshot("settings-assistants.txt");
  await section.getByRole("button", { name: "Revoke Claude" }).click();
  await expect(section.getByRole("button", { name: /^Revoke/ })).toHaveCount(0);
});
