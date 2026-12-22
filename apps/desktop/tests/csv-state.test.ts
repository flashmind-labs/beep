import test from "node:test";
import assert from "node:assert/strict";
import {
  CsvPageCache,
  csvTextToWorkbook,
  detectCsvDelimiter,
  parseCsvText,
  searchWorkbook,
  serializeCsvSheet,
} from "../src/stores/agentpane/csv-state.ts";
import { cellKey, createXlsx, parseXlsx } from "../src/stores/agentpane/xlsx-state.ts";

test("parseCsvText handles BOM, CRLF, quoted newlines and escaped quotes", () => {
  const input = '\uFEFF"Item","Notes","Price"\r\n"Widget ""Pro""","Line 1\r\nLine 2",19.5\r\nCable,"A, B",4\r\n';
  const parsed = parseCsvText(input);
  assert.equal(parsed.delimiter, ",");
  assert.equal(parsed.eol, "\r\n");
  assert.deepEqual(parsed.rows, [
    ["Item", "Notes", "Price"],
    ['Widget "Pro"', "Line 1\r\nLine 2", "19.5"],
    ["Cable", "A, B", "4"],
  ]);
});

test("detectCsvDelimiter distinguishes comma, tab and semicolon", () => {
  assert.equal(detectCsvDelimiter("a;b;c\n1;2;3\n4;5;6\n"), ";");
  assert.equal(detectCsvDelimiter("a\tb\tc\n1\t2\t3\n"), "\t");
  assert.equal(detectCsvDelimiter("a,b,c\n1,2,3\n", "tsv"), "\t");
});

test("csvTextToWorkbook and serializeCsvSheet round-trip edits and quoting", () => {
  const { workbook, delimiter, eol } = csvTextToWorkbook("Item,Note,Qty\nSensor,plain,2\n", "items.csv", "csv");
  assert.equal(delimiter, ",");
  assert.equal(eol, "\n");
  const sheet = workbook.sheets[0];
  assert.equal(sheet.cells.get(cellKey(1, 0))?.display, "Sensor");
  assert.equal(sheet.cells.get(cellKey(1, 2))?.kind, "number");

  // Edit a cell to require quoting.
  sheet.cells.set(cellKey(1, 1), { kind: "string", raw: 'needs, "quotes"', display: 'needs, "quotes"', styleIndex: null });
  const serialized = serializeCsvSheet(sheet, delimiter, eol);
  assert.equal(serialized, 'Item,Note,Qty\nSensor,"needs, ""quotes""",2\n');
});

test("searchWorkbook matches across sheets in row-major order and respects case and limit", () => {
  const bytes = createXlsx([
    { name: "First", rows: [["Name", "Tag"], ["Alpha", "core"], ["Beta", "alpha-2"]] },
    { name: "Second", rows: [["Ref"], ["ALPHA-3"]] },
  ]);
  const wb = parseXlsx(bytes);

  const ci = searchWorkbook(wb, "alpha", false);
  assert.equal(ci.hasMore, false);
  assert.deepEqual(ci.hits.map(h => [h.sheetIndex, h.row, h.col]), [
    [0, 1, 0],
    [0, 2, 1],
    [1, 1, 0],
  ]);

  const cs = searchWorkbook(wb, "Alpha", true);
  assert.deepEqual(cs.hits.map(h => [h.sheetIndex, h.row, h.col]), [[0, 1, 0]]);

  const limited = searchWorkbook(wb, "alpha", false, 2);
  assert.equal(limited.hits.length, 2);
  assert.equal(limited.hasMore, true);
});

test("CsvPageCache evicts least-recently-used pages beyond capacity", () => {
  const cache = new CsvPageCache(2, 2);
  cache.setPage(0, [["r0"], ["r1"]]);
  cache.setPage(1, [["r2"], ["r3"]]);
  // Touch page 0 so page 1 becomes least-recently-used.
  assert.deepEqual(cache.getRow(1), ["r1"]);
  cache.setPage(2, [["r4"], ["r5"]]);

  assert.equal(cache.size(), 2);
  assert.equal(cache.hasPage(0), true);
  assert.equal(cache.hasPage(1), false);
  assert.equal(cache.hasPage(2), true);
  assert.equal(cache.getRow(2), null);
  assert.deepEqual(cache.getRow(5), ["r5"]);
});

test("saving a CSV changes only the rows that were edited", () => {
  const text = '\uFEFFflag,n,x,y\r\ntrue, 007 ,,\r\n"kept",2,,\r\n,,,\r\n\r\nlast,1';
  const { workbook, delimiter, eol } = csvTextToWorkbook(text, "data.csv", "csv");
  const sheet = workbook.sheets[0];
  assert.equal(serializeCsvSheet(sheet, delimiter, eol), text);

  const key = cellKey(1, 1);
  sheet.cells.set(key, { kind: "boolean", raw: "TRUE", display: "TRUE", styleIndex: null });
  sheet.dirtyCells.set(key, "true");
  assert.equal(serializeCsvSheet(sheet, delimiter, eol), text.replace(" 007 ", "true"));

  sheet.cells.delete(cellKey(2, 0));
  sheet.cells.set(cellKey(6, 0), { kind: "string", raw: "new", display: "new", styleIndex: null });
  assert.equal(serializeCsvSheet(sheet, delimiter, eol), text.replace(" 007 ", "true").replace('"kept"', "") + "\r\nnew\r\n");
});

test("a CSV with old Mac line ends keeps its rows", () => {
  const { workbook, delimiter, eol } = csvTextToWorkbook("a\rb\r", "old.csv", "csv");
  workbook.sheets[0].cells.set(cellKey(3, 0), { kind: "string", raw: "d", display: "d", styleIndex: null });
  const saved = serializeCsvSheet(workbook.sheets[0], delimiter, eol);
  assert.deepEqual(parseCsvText(saved).rows.map(row => row[0]), ["a", "b", "", "d"]);
});
