import assert from "node:assert/strict";
import test from "node:test";
import { strFromU8, strToU8, unzipSync, zipSync } from "fflate";
import {
  buildCellFromRaw,
  cellKey,
  cellRef,
  colToLetters,
  createXlsx,
  formatExcelDate,
  lettersToCol,
  parseCellRef,
  parseTsv,
  parseXlsx,
  serializeXlsx,
  shiftFormula,
} from "../src/stores/agentpane/xlsx-state.ts";

test("column letters and cell references convert both ways", () => {
  assert.equal(colToLetters(0), "A");
  assert.equal(colToLetters(25), "Z");
  assert.equal(colToLetters(26), "AA");
  assert.equal(colToLetters(701), "ZZ");
  assert.equal(colToLetters(702), "AAA");

  assert.equal(lettersToCol("A"), 0);
  assert.equal(lettersToCol("z"), 25);
  assert.equal(lettersToCol("AA"), 26);
  assert.equal(lettersToCol("ZZ"), 701);
  assert.equal(lettersToCol("AAA"), 702);

  assert.equal(cellRef(0, 0), "A1");
  assert.equal(cellRef(11, 27), "AB12");
  assert.deepEqual(parseCellRef("AB12"), { row: 11, col: 27 });
  assert.equal(parseCellRef("bad"), null);
});

test("createXlsx and parseXlsx round-trip multi-sheet values and formulas", () => {
  const bytes = createXlsx([
    {
      name: "Budget",
      rows: [
        ["Item", "Price & Tax", "In Stock"],
        ["Motor", 24.5, true],
        ["Frame <v2>", "=B2*2", false],
      ],
    },
    {
      name: "Notes",
      rows: [["  padded  "]],
    },
  ]);

  const wb = parseXlsx(bytes);
  assert.equal(wb.sheets.length, 2);
  assert.equal(wb.sheets[0].name, "Budget");
  assert.equal(wb.sheets[0].cells.get(cellKey(0, 1))?.display, "Price & Tax");
  assert.equal(wb.sheets[0].cells.get(cellKey(1, 1))?.display, "24.5");
  assert.equal(wb.sheets[0].cells.get(cellKey(1, 1))?.kind, "number");
  assert.equal(wb.sheets[0].cells.get(cellKey(1, 2))?.display, "TRUE");
  assert.equal(wb.sheets[0].cells.get(cellKey(2, 0))?.display, "Frame <v2>");
  assert.equal(wb.sheets[0].cells.get(cellKey(2, 1))?.raw, "=B2*2");
  assert.equal(wb.sheets[0].cells.get(cellKey(2, 1))?.kind, "formula");
  assert.equal(wb.sheets[1].cells.get(cellKey(0, 0))?.display, "  padded  ");
});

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

test("parseTsv splits rows and columns from clipboard text", () => {
  assert.deepEqual(parseTsv("a\tb\r\n1\t2\r\n"), [["a", "b"], ["1", "2"]]);
  assert.deepEqual(parseTsv("single"), [["single"]]);
});

test("parseXlsx rejects invalid bytes with a clear message", () => {
  assert.throws(() => parseXlsx(new Uint8Array([1, 2, 3, 4])), /Could not unpack/);
});

/// Edits one cell of a workbook whose only sheet is `xml`, and gives the sheet as saved.
function savedSheet(xml: string, row: number, col: number, raw: string): string {
  const files = unzipSync(createXlsx([{ name: "S", rows: [["x"]] }]));
  const path = Object.keys(files).find(name => name.startsWith("xl/worksheets/"));
  assert.ok(path);
  const workbook = parseXlsx(zipSync({ ...files, [path]: strToU8(xml) }));
  const sheet = workbook.sheets[0];
  sheet.cells.set(cellKey(row, col), buildCellFromRaw(raw, null));
  sheet.dirtyCells.set(cellKey(row, col), raw);
  return strFromU8(unzipSync(serializeXlsx(workbook))[path]);
}

test("editing a sheet whose tags have a prefix keeps the prefix", () => {
  const xml = '<x:worksheet xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><x:dimension ref="A1:A2"/><x:sheetData><x:row r="1"><x:c r="A1"><x:v>1</x:v></x:c></x:row><x:row r="2"><x:c r="A2"><x:v>2</x:v></x:c></x:row></x:sheetData></x:worksheet>';
  assert.equal(savedSheet(xml, 0, 0, "5"), xml.replace("<x:v>1<", "<x:v>5<"));
  assert.ok(savedSheet(xml, 2, 0, "hi").includes('<x:row r="3"><x:c r="A3" t="inlineStr"><x:is><x:t xml:space="preserve">hi</x:t></x:is></x:c></x:row></x:sheetData>'));
});

test("editing the first cell of a filled formula writes the formula out in the others", () => {
  const xml = '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="B1"><f t="shared" ref="B1:B3" si="0">A1*$C$1&amp;"A1"</f><v>1</v></c></row><row r="2"><c r="B2"><f t="shared" si="0"/><v>2</v></c></row><row r="3"><c r="B3"><f t="shared" si="0"/><v>3</v></c></row></sheetData></worksheet>';
  const saved = savedSheet(xml, 0, 1, "9");
  assert.ok(saved.includes('<c r="B1"><v>9</v></c>'));
  assert.ok(saved.includes('<c r="B2"><f>A2*$C$1&amp;&quot;A1&quot;</f><v>2</v></c>'), saved);
  assert.ok(saved.includes('<c r="B3"><f>A3*$C$1&amp;&quot;A1&quot;</f><v>3</v></c>'), saved);

  // Some writers leave the cells' own references out.
  const bare = savedSheet(xml.replaceAll(/<c r="B\d">/g, "<c>").replaceAll("B1:B3", "A1:A3"), 0, 0, "9");
  assert.ok(bare.includes("<c><f>A3*$C$1&amp;&quot;A1&quot;</f><v>3</v></c>"), bare);
});

test("shiftFormula moves relative references only", () => {
  assert.equal(shiftFormula("SUM(A1:B$2)+LOG10($C3)+'Q1 A1'!D4+Q1!E5", 2, 1), "SUM(B3:C$2)+LOG10($C5)+'Q1 A1'!E6+Q1!F7");
  assert.equal(shiftFormula("SUM(A:A)+SUM(1:$1)", 1, 1), "SUM(B:B)+SUM(2:$1)");
  assert.equal(shiftFormula("A1*YTD2024+Sätze24+XFD1", 1, 0), "A2*YTD2024+Sätze24+XFD2");
});
