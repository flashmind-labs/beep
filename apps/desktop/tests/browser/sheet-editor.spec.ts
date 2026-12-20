import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";
import { cellKey, createXlsx, parseXlsx } from "../../src/stores/agentpane/xlsx-state.ts";

function toBase64(bytes: Uint8Array) {
  return Buffer.from(bytes).toString("base64");
}

test("opens an Excel workbook, switches sheets, edits cells and saves bytes", { tag: "@windows" }, async ({ page }) => {
  const initial = createXlsx([
    {
      name: "Shopping",
      rows: [
        ["Item", "Qty", "Price"],
        ["GPS Module", 1, 42.5],
        ["Antenna", 2, 12],
      ],
    },
    {
      name: "Notes",
      rows: [["Vendor", "Status"], ["Acme", "Ordered"]],
    },
  ]);

  await openDesktop(page, true, {
    agent_tree: {
      folders: [{
        path: "",
        entries: [{ name: "shopping.xlsx", folder: false, size: initial.byteLength, ignored: false, change: null }],
        more: 0,
      }],
      truncated: false,
    },
    agent_tree_read_bytes: {
      size: initial.byteLength,
      mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
      data: toBase64(initial),
    },
    agent_file_hashes: ["hash-v1"],
    agent_tree_write_bytes: null,
  });

  await page.evaluate(() => window.__navigation.open({
    agent: {
      kind: "agent",
      machine_id: "build-box",
      machine_name: "build-box",
      id: "sheet-session",
      agent: "codex",
      title: "Spreadsheet",
      cwd: "/srv/project",
      status: "working",
      doing: null,
      started_at: 1,
      last_activity: 1,
      external: false,
    },
  }));

  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await page.locator('[data-fpath="shopping.xlsx"]').click();

  // Renders grid values and sheet tabs.
  await expect(page.locator('[data-cell="A2"]')).toHaveText("GPS Module");
  await expect(page.locator('[data-cell="C2"]')).toHaveText("42.5");
  await expect(page.getByRole("tab", { name: "Shopping", exact: true })).toHaveAttribute("aria-selected", "true");

  // Switch to the second sheet and back.
  await page.getByRole("tab", { name: "Notes", exact: true }).click();
  await expect(page.locator('[data-cell="B2"]')).toHaveText("Ordered");
  await page.getByRole("tab", { name: "Shopping", exact: true }).click();

  // Double-click cell B2 to edit inline and commit with Enter.
  await page.locator('[data-cell="B2"]').dblclick();
  const inline = page.getByRole("textbox", { name: "Edit B2", exact: true });
  await expect(inline).toBeFocused();
  await inline.fill("3");
  await inline.press("Enter");
  await expect(page.locator('[data-cell="B2"]')).toHaveText("3");

  // Edit a formula via the formula bar on C4.
  await page.locator('[data-cell="C4"]').click();
  const fx = page.getByRole("textbox", { name: "Formula or cell value", exact: true });
  await fx.click();
  await fx.fill("=SUM(C2:C3)");
  await fx.press("Enter");
  await expect(page.locator('[data-cell="C4"]')).toHaveText("=SUM(C2:C3)");

  // Undo and redo restore the formula edit.
  const modifier = await page.evaluate(() => /Mac/.test(navigator.userAgent) ? "Meta" : "Control");
  await page.keyboard.press(`${modifier}+z`);
  await expect(page.locator('[data-cell="C4"]')).toHaveText("");
  await page.keyboard.press(`${modifier}+Shift+z`);
  await expect(page.locator('[data-cell="C4"]')).toHaveText("=SUM(C2:C3)");

  // Save writes valid updated .xlsx bytes back to the machine.
  const save = page.getByRole("button", { name: "Save", exact: true });
  await expect(save).toBeEnabled();
  await save.click();

  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_tree_write_bytes").length)).toBe(1);
  const savedPayload = await page.evaluate(() => {
    const call = window.__navigation.calls().find(c => c.command === "agent_tree_write_bytes");
    return call?.args as { path: string; data: string } | undefined;
  });
  expect(savedPayload?.path).toBe("shopping.xlsx");

  const reparsed = parseXlsx(new Uint8Array(Buffer.from(savedPayload!.data, "base64")));
  expect(reparsed.sheets[0].cells.get(cellKey(1, 1))?.display).toBe("3");
  expect(reparsed.sheets[0].cells.get(cellKey(3, 2))?.raw).toBe("=SUM(C2:C3)");
  expect(reparsed.sheets[1].cells.get(cellKey(1, 1))?.display).toBe("Ordered");
});
