import assert from "node:assert/strict";
import test from "node:test";
import { strFromU8, strToU8, unzipSync, zipSync } from "fflate";
import { buildCellFromRaw, cellKey, formatExcelDate, parseXlsx, serializeXlsx } from "../src/stores/agentpane/xlsx-state.ts";

test("parseXlsx reads shared strings, rich text, date styles and column widths", () => {
  const archive: Record<string, Uint8Array> = {
    "[Content_Types].xml": strToU8(
      `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">`
      + `<Override PartName="/xl/calcChain.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.calcChain+xml"/>`
      + `</Types>`,
    ),
    "xl/workbook.xml": strToU8(
      `<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">`
      + `<sheets><sheet name="Parts" sheetId="1" r:id="rId1"/></sheets>`
      + `</workbook>`,
    ),
    "xl/_rels/workbook.xml.rels": strToU8(
      `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">`
      + `<Relationship Id="rId1" Target="worksheets/sheet1.xml"/>`
      + `<Relationship Id="rId2" Target="calcChain.xml"/>`
      + `</Relationships>`,
    ),
    "xl/sharedStrings.xml": strToU8(
      `<sst><si><t>Plain</t></si><si><r><t>Rich </t></r><r><t>Text</t></r></si></sst>`,
    ),
    "xl/styles.xml": strToU8(
      `<styleSheet><numFmts><numFmt numFmtId="164" formatCode="yyyy-mm-dd"/></numFmts>`
      + `<cellXfs><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="164"/></cellXfs></styleSheet>`,
    ),
    "xl/calcChain.xml": strToU8(`<calcChain><c r="C2" i="1"/></calcChain>`),
    "xl/theme/theme1.xml": strToU8(`<a:theme name="KeepMe"/>`),
    "xl/worksheets/sheet1.xml": strToU8(
      `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">`
      + `<dimension ref="A1:C2"/>`
      + `<cols><col min="1" max="1" width="24"/></cols>`
      + `<sheetData>`
      + `<row r="1" ht="20"><c r="A1" t="s" s="0"><v>0</v></c><c r="B1" t="s" s="1"><v>1</v></c></row>`
      + `<row r="2"><c r="A2" s="1"><v>46011</v></c><c r="B2" s="2"><v>46011.5</v></c><c r="C2" s="0"><f>SUM(1,2)</f><v>3</v></c></row>`
      + `</sheetData>`
      + `<mergeCells count="1"><mergeCell ref="A1:A1"/></mergeCells>`
      + `</worksheet>`,
    ),
  };

  const wb = parseXlsx(zipSync(archive));
  const sheet = wb.sheets[0];
  assert.equal(sheet.cells.get(cellKey(0, 0))?.display, "Plain");
  assert.equal(sheet.cells.get(cellKey(0, 1))?.display, "Rich Text");
  assert.equal(sheet.cells.get(cellKey(1, 0))?.display, formatExcelDate(46011, false));
  assert.equal(sheet.cells.get(cellKey(1, 0))?.kind, "date");
  assert.equal(sheet.cells.get(cellKey(1, 1))?.display, `${formatExcelDate(46011, false)} 12:00`);
  assert.equal(sheet.cells.get(cellKey(1, 2))?.raw, "=SUM(1,2)");
  assert.equal(sheet.cells.get(cellKey(1, 2))?.display, "3");
  assert.ok((sheet.colWidths.get(0) ?? 0) > 150);

  // Surgically edit B1 (styled), C2 (formula), and add D4 beyond original dimension.
  const b1 = sheet.cells.get(cellKey(0, 1))!;
  sheet.cells.set(cellKey(0, 1), buildCellFromRaw("Updated & Saved", b1.styleIndex));
  sheet.dirtyCells.set(cellKey(0, 1), "Updated & Saved");

  const c2 = sheet.cells.get(cellKey(1, 2))!;
  sheet.cells.set(cellKey(1, 2), buildCellFromRaw("=SUM(1,2,3)", c2.styleIndex));
  sheet.dirtyCells.set(cellKey(1, 2), "=SUM(1,2,3)");
  sheet.formulasChanged = true;

  sheet.cells.set(cellKey(3, 3), buildCellFromRaw("99", null));
  sheet.dirtyCells.set(cellKey(3, 3), "99");

  const saved = serializeXlsx(wb);
  const unpacked = unzipSync(saved);

  // Untouched theme, styles, mergeCells, row height, and untouched A1 shared string stay intact.
  assert.equal(strFromU8(unpacked["xl/theme/theme1.xml"]), `<a:theme name="KeepMe"/>`);
  const sheetXml = strFromU8(unpacked["xl/worksheets/sheet1.xml"]);
  assert.match(sheetXml, /<mergeCells count="1"><mergeCell ref="A1:A1"\/><\/mergeCells>/);
  assert.match(sheetXml, /<row r="1" ht="20">/);
  assert.match(sheetXml, /<c r="A1" t="s" s="0"><v>0<\/v><\/c>/);
  assert.match(sheetXml, /<c r="B1" s="1" t="inlineStr">/);
  assert.match(sheetXml, /<dimension ref="A1:D4"\/>/);
  // Formula change drops stale calcChain cleanly.
  assert.equal(unpacked["xl/calcChain.xml"], undefined);
  assert.doesNotMatch(strFromU8(unpacked["[Content_Types].xml"]), /calcChain/);
  assert.doesNotMatch(strFromU8(unpacked["xl/_rels/workbook.xml.rels"]), /calcChain/);

  // Re-parse saved bytes and confirm values.
  const reloaded = parseXlsx(saved);
  assert.equal(reloaded.sheets[0].cells.get(cellKey(0, 0))?.display, "Plain");
  assert.equal(reloaded.sheets[0].cells.get(cellKey(0, 1))?.display, "Updated & Saved");
  assert.equal(reloaded.sheets[0].cells.get(cellKey(0, 1))?.styleIndex, "1");
  assert.equal(reloaded.sheets[0].cells.get(cellKey(1, 2))?.raw, "=SUM(1,2,3)");
  assert.equal(reloaded.sheets[0].cells.get(cellKey(3, 3))?.display, "99");
});
