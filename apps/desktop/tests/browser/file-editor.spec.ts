import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

async function openFile(page: Page, editable: boolean, name = "notes.txt", text = "first match\r\nsecond match\r\n") {
  await openDesktop(page, true, {
    agent_tree: { folders: [{ path: "", entries: [{ name, folder: false, size: text.length, ignored: false, change: null }], more: 0 }], truncated: false },
    agent_tree_text: { size: text.length, text, cut: false, binary: false, editable },
    agent_tree_edit: null,
  });
  await page.evaluate(() => window.__navigation.open({ agent: {
    kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example",
    cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false,
  } }));
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await page.locator(`[data-fpath="${name}"]`).click();
  await expect(page.locator(".agcode pre")).toBeVisible();
}

test("Find searches the focused editor and keeps Escape in the pane", { tag: "@windows" }, async ({ page }) => {
  await openFile(page, true);
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  const modifier = await page.evaluate(() => /Mac/.test(navigator.userAgent) ? "Meta" : "Control");
  await page.keyboard.press(`${modifier}+f`);
  const field = page.getByRole("textbox", { name: "Find", exact: true });
  await expect(field).toBeFocused();
  await field.pressSequentially("match");
  await field.press("Enter");
  await expect(page.locator(".cm-searchMatch-selected")).toHaveText("match");
  await field.press("Enter");
  await expect(page.locator(".cm-line").filter({ hasText: "second" }).locator(".cm-searchMatch-selected")).toHaveText("match");
  await expect(page.getByRole("search", { name: "Search conversation" })).toHaveCount(0);
  await field.press("Escape");
  await expect(field).toHaveCount(0);
  await expect(page.locator(".cm-content")).toBeFocused();
});

test("Vim toggles on a draft, searches, edits and writes the current file", { tag: "@windows" }, async ({ page }) => {
  await openFile(page, true);
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  const editor = page.locator(".agcm .cm-content");
  await expect(editor).toBeFocused();
  await page.keyboard.type("draft ");
  const vim = page.getByRole("button", { name: "Vim", exact: true });
  await vim.click();
  await expect(page.locator(".cm-vim-panel")).toHaveText("--NORMAL--");
  await expect(editor).toBeFocused();
  const modifier = await page.evaluate(() => /Mac/.test(navigator.userAgent) ? "Meta" : "Control");
  await page.keyboard.press(`${modifier}+f`);
  const find = page.getByRole("textbox", { name: "Find", exact: true });
  await expect(find).toBeFocused();
  await find.press("Escape");
  await expect(editor).toBeFocused();
  await page.keyboard.type("0dw");
  await expect(editor).toContainText("first match");
  await expect(editor).not.toContainText("draft");
  await page.keyboard.type("iupdated ");
  await page.keyboard.press("Escape");
  await expect(page.locator(".cm-vim-panel")).toHaveText("--NORMAL--");
  await page.keyboard.press("Escape");
  await expect(editor).toBeFocused();
  await page.keyboard.type(":w");
  await page.keyboard.press("Enter");
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "agent_tree_edit").map(call => call.args.action)))
    .toEqual([{ Write: { path: "notes.txt", text: "updated first match\r\nsecond match\r\n" } }]);
  await page.getByRole("button", { name: "Done", exact: true }).click();
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  await expect(vim).toHaveAttribute("aria-pressed", "true");
  await vim.click();
  await page.keyboard.type("x");
  await expect(editor).toContainText("xupdated first match");
});

test("replace two occurrences with multiple cursors", async ({ page }) => {
  await openFile(page, true, "notes.txt", "one two one");
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  const editor = page.locator(".agcm .cm-content");
  await expect(editor).toBeFocused();
  const modifier = await page.evaluate(() => /Mac/.test(navigator.platform) ? "Meta" : "Control");
  await editor.press(`${modifier}+d`);
  await editor.press(`${modifier}+d`);
  await page.keyboard.type("three");
  await expect(editor).toHaveText("three two three");
});

test("double click selects a word without editing and triple click opens the editor there", async ({ page }) => {
  await openFile(page, true, "notes.txt", "first\nlet value = 1\n");

  const pointFor = (word: string, atStart: boolean) => page.locator(".agcode pre").evaluate((pre, { word, atStart }) => {
    const walker = document.createTreeWalker(pre, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const start = node.textContent?.indexOf(word) ?? -1;
      if (start < 0) continue;
      const range = document.createRange();
      const offset = atStart ? start : start + 2;
      range.setStart(node, offset); range.setEnd(node, offset + 1);
      const box = range.getBoundingClientRect();
      return { x: atStart ? box.x + 1 : box.x + box.width / 2, y: box.y + box.height / 2 };
    }
    return null;
  }, { word, atStart });

  const first = await pointFor("first", false);
  if (!first) throw new Error("The code view does not show the first line.");
  await page.mouse.dblclick(first.x, first.y);
  await expect(page.locator(".agcm")).toHaveCount(0);
  await expect(page.locator("[data-tedit]")).toBeVisible();
  expect(await page.evaluate(() => getSelection()?.toString())).toBe("first");

  const at = await pointFor("value", true);
  if (!at) throw new Error("The code view does not show the text.");
  await page.mouse.click(at.x, at.y, { clickCount: 3 });

  const editor = page.locator(".agcm .cm-content");
  await expect(editor).toBeFocused();
  await page.keyboard.type("my");
  await expect(editor).toContainText("let myvalue = 1");
});
