import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";
import { cellKey, createXlsx, parseXlsx } from "../../src/stores/agentpane/xlsx-state.ts";

function toBase64(bytes: Uint8Array) {
  return Buffer.from(bytes).toString("base64");
}

const SHEET_SESSION = {
  kind: "agent" as const,
  machine_id: "build-box",
  machine_name: "build-box",
  id: "sheet-session",
  agent: "codex",
  title: "Spreadsheet",
  cwd: "/srv/project",
  status: "working" as const,
  doing: null,
  started_at: 1,
  last_activity: 1,
  external: false,
};

test("opens an Excel workbook, switches sheets, edits cells, searches and saves bytes", { tag: "@windows" }, async ({ page }) => {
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

  await page.evaluate(session => window.__navigation.open({ agent: session }), SHEET_SESSION);

  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await page.locator('[data-fpath="shopping.xlsx"]').click();

  // Renders grid values and sheet tabs.
  await expect(page.locator('[data-cell="A2"]')).toHaveText("GPS Module");
  await expect(page.locator('[data-cell="C2"]')).toHaveText("42.5");
  await expect(page.getByRole("tab", { name: "Shopping", exact: true })).toHaveAttribute("aria-selected", "true");

  // Search across sheets with Cmd/Ctrl+F.
  const modifier = await page.evaluate(() => /Mac/.test(navigator.userAgent) ? "Meta" : "Control");
  await page.locator('[data-cell="A2"]').click();
  await page.keyboard.press(`${modifier}+f`);
  const searchInput = page.getByRole("search", { name: "Search spreadsheet" }).getByRole("textbox", { name: "Search cells" });
  await expect(searchInput).toBeFocused();
  await searchInput.fill("ordered");
  await expect(page.getByRole("tab", { name: "Notes", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(page.locator('[data-cell="B2"]')).toHaveText("Ordered");
  await searchInput.press("Escape");

  // Switch back to the first sheet.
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

test("opens a small CSV editable in the grid and saves via FileAction::Write", { tag: "@windows" }, async ({ page }) => {
  const csvText = "Item,Qty,Note\nSensor,2,ok\nBattery,4,spare\n";
  const csvBytes = new TextEncoder().encode(csvText);

  await openDesktop(page, true, {
    agent_tree: {
      folders: [{
        path: "",
        entries: [{ name: "parts.csv", folder: false, size: csvBytes.byteLength, ignored: false, change: null }],
        more: 0,
      }],
      truncated: false,
    },
    agent_csv_query: {
      Meta: {
        size: csvBytes.byteLength,
        total_rows: 3,
        cols: 3,
        delimiter: 44,
        editable: true,
        rows: [
          ["Item", "Qty", "Note"],
          ["Sensor", "2", "ok"],
          ["Battery", "4", "spare"],
        ],
      },
    },
    agent_tree_read_bytes: {
      size: csvBytes.byteLength,
      mime: "text/csv",
      data: toBase64(csvBytes),
    },
    agent_file_hashes: ["csv-v1"],
    agent_tree_edit: null,
  });

  await page.evaluate(session => window.__navigation.open({ agent: session }), SHEET_SESSION);
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await page.locator('[data-fpath="parts.csv"]').click();

  await expect(page.locator('[data-cell="A2"]')).toHaveText("Sensor");
  await expect(page.locator('[data-cell="C3"]')).toHaveText("spare");

  // Edit cell C2 to contain a comma so CSV escaping is exercised.
  await page.locator('[data-cell="C2"]').dblclick();
  const inline = page.getByRole("textbox", { name: "Edit C2", exact: true });
  await inline.fill("ready, tested");
  await inline.press("Enter");
  await expect(page.locator('[data-cell="C2"]')).toHaveText("ready, tested");

  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_tree_edit").length)).toBe(1);

  const written = await page.evaluate(() => {
    const call = window.__navigation.calls().find(c => c.command === "agent_tree_edit");
    return call?.args as { action?: { Write?: { path: string; text: string } } } | undefined;
  });
  expect(written?.action?.Write?.path).toBe("parts.csv");
  expect(written?.action?.Write?.text).toBe('Item,Qty,Note\nSensor,2,"ready, tested"\nBattery,4,spare\n');
});

test("opens a large CSV lazily from disk without loading full bytes and searches on disk", { tag: "@windows" }, async ({ page }) => {
  const page0Rows = [
    ["id", "event", "region"],
    ...Array.from({ length: 199 }, (_, i) => [String(i + 1), `event-${i + 1}`, "eu"]),
  ];
  const targetRow = 50_000;
  const targetPageStart = Math.floor(targetRow / 200) * 200;
  const targetPageRows = Array.from({ length: 200 }, (_, i) => {
    const rowNum = targetPageStart + i;
    return [String(rowNum), rowNum === targetRow ? "needle-match" : `event-${rowNum}`, "us"];
  });

  await openDesktop(page, true, {
    agent_tree: {
      folders: [{
        path: "",
        entries: [{ name: "huge.csv", folder: false, size: 120_000_000, ignored: false, change: null }],
        more: 0,
      }],
      truncated: false,
    },
    agent_csv_query: {
      Meta: {
        size: 120_000_000,
        total_rows: 100_000,
        cols: 3,
        delimiter: 44,
        editable: false,
        rows: page0Rows,
      },
      pages: {
        [String(targetPageStart)]: {
          start: targetPageStart,
          total_rows: 100_000,
          rows: targetPageRows,
        },
      },
      Rows: {
        start: 0,
        total_rows: 100_000,
        rows: page0Rows,
      },
      Search: {
        hits: [{ row: targetRow, col: 1, value: "needle-match" }],
        has_more: false,
        next_row: 100_000,
      },
    },
  });

  await page.evaluate(session => window.__navigation.open({ agent: session }), SHEET_SESSION);
  await page.getByRole("tab", { name: "Files", exact: true }).click();
  await page.locator('[data-fpath="huge.csv"]').click();

  // First page renders immediately; full-file byte read is never invoked.
  await expect(page.locator('[data-cell="A1"]')).toHaveText("id");
  await expect(page.locator('[data-cell="B2"]')).toHaveText("event-1");
  await expect(page.locator('.agpview:not([hidden]) .agpacts .meta')).toContainText("read-only (paged)");
  const byteReads = await page.evaluate(() => window.__navigation.calls().filter(c => c.command === "agent_tree_read_bytes").length);
  expect(byteReads).toBe(0);

  // Cmd/Ctrl+F searches on disk, jumps to row 50001 (0-based 50000), and fetches its page.
  const modifier = await page.evaluate(() => /Mac/.test(navigator.userAgent) ? "Meta" : "Control");
  await page.locator('[data-cell="A1"]').click();
  await page.keyboard.press(`${modifier}+f`);
  const searchInput = page.getByRole("search", { name: "Search spreadsheet" }).getByRole("textbox", { name: "Search cells" });
  await searchInput.fill("needle");
  await searchInput.press("Enter");

  await expect(page.locator(".agsheet-count")).toHaveText("1 / 1");
  await expect(page.locator(`[data-cell="B${targetRow + 1}"]`)).toHaveText("needle-match");
});
