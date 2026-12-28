import { expect, test } from "@playwright/test";
import { openDesktop, openExample } from "./harness.ts";

test("selecting text in an agent reply offers Quote and appends a blockquote to the composer", async ({ page }) => {
  await openDesktop(page, false, {
    agent_view: {
      session: { status: "idle", question: null },
      entries: [
        { kind: "user", text: "Report on the fix.", html: "<p>Report on the fix.</p>", sent_at: 1794579242 },
        { kind: "agent", text: "Done: the redirect keeps the query string.\n\nOld mobile builds still send ?next=.", html: "<p>Done: the redirect keeps the query string.</p><p>Old mobile builds still send ?next=.</p>", sent_at: 1794579245 },
      ],
    },
  });
  await openExample(page, { status: "idle" });

  const reply = page.locator(".dcoderen.agent");
  await expect(reply).toContainText("keeps the query string");

  await page.evaluate(() => {
    const p = document.querySelector(".dcoderen.agent p");
    const node = p?.firstChild;
    if (!node?.textContent) throw new Error("missing reply text");
    const at = node.textContent.indexOf("keeps the query string");
    const range = document.createRange();
    range.setStart(node, at);
    range.setEnd(node, at + "keeps the query string".length);
    const sel = getSelection();
    sel?.removeAllRanges();
    sel?.addRange(range);
  });

  const bar = page.getByRole("toolbar", { name: "Selection actions" });
  await expect(bar).toBeVisible();
  await bar.getByRole("button", { name: /^Quote/ }).click();

  const field = page.locator("#agmsg");
  await expect(field).toBeFocused();
  await expect(field).toHaveValue("> keeps the query string\n\n");
  await expect(bar).toHaveCount(0);

  // A second selection quoted with Q appends cleanly below the first.
  await page.evaluate(() => {
    const p = document.querySelectorAll(".dcoderen.agent p")[1];
    const node = p?.firstChild;
    if (!node?.textContent) throw new Error("missing second paragraph");
    const range = document.createRange();
    range.selectNodeContents(p);
    const sel = getSelection();
    sel?.removeAllRanges();
    sel?.addRange(range);
  });
  await expect(bar).toBeVisible();
  await page.keyboard.press("q");
  await expect(field).toHaveValue("> keeps the query string\n\n> Old mobile builds still send ?next=.\n\n");

  // Typing a message with "q" works normally once the reply selection is cleared.
  await page.keyboard.type("Why keep query?");
  await expect(field).toHaveValue("> keeps the query string\n\n> Old mobile builds still send ?next=.\n\nWhy keep query?");
});
