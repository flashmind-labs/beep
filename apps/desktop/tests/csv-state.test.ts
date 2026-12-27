import test from "node:test";
import assert from "node:assert/strict";
import { csvTextToWorkbook, serializeCsvSheet } from "../src/stores/agentpane/csv-state.ts";
import { cellKey } from "../src/stores/agentpane/xlsx-state.ts";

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
