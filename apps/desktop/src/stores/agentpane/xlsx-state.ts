// Reading and surgically editing Excel (.xlsx) workbooks in pure TypeScript.
// Uses fflate for ZIP deflate/inflate and preserves untouched XML parts, styles,
// themes, column widths and formatting when saving cell edits.
import { strFromU8, strToU8, unzipSync, zipSync } from "fflate";

/// Maximum workbook size allowed for inline editing (matches the Rust node limit).
export const MAX_EDITABLE_XLSX_BYTES = 3 * 1024 * 1024;
/// Maximum workbook size opened in the grid to keep the webview responsive.
export const MAX_VIEWABLE_XLSX_BYTES = 20 * 1024 * 1024;

export type CellKind = "empty" | "string" | "number" | "boolean" | "error" | "formula" | "date";

export interface SheetCell {
  /// Value shown in the formula bar and inline editor (formulas start with `=`).
  raw: string;
  /// Value rendered in the grid cell.
  display: string;
  kind: CellKind;
  /// Original OOXML `s` style index, preserved when saving edits.
  styleIndex: string | null;
}

export interface SheetData {
  name: string;
  /// Exact archive path of this worksheet XML, e.g. `xl/worksheets/sheet1.xml`.
  target: string;
  /// Grid dimensions currently shown (may include extra blank rows/cols).
  rows: number;
  cols: number;
  /// Map of `"row,col"` (0-based) -> cell.
  cells: Map<string, SheetCell>;
  /// Initial column widths in pixels, keyed by 0-based column index.
  colWidths: Map<number, number>;
  /// Map of `"row,col"` -> edited raw string (`""` clears the cell).
  dirtyCells: Map<string, string>;
  /// True when any formula cell in this sheet was added, edited, or cleared.
  formulasChanged: boolean;
  /// What a CSV sheet was read from: its byte order mark, fields and lines.
  csv?: { bom: string; rows: string[][]; lines: string[] };
}

export interface WorkbookData {
  archive: Record<string, Uint8Array>;
  sheets: SheetData[];
  date1904: boolean;
}

export interface CellDelta {
  row: number;
  col: number;
  before: SheetCell | undefined;
  beforeDirty: string | undefined;
  after: SheetCell | undefined;
  afterDirty: string;
}

export interface SheetUndoEntry {
  sheetIndex: number;
  deltas: CellDelta[];
}

export const cellKey = (row: number, col: number) => `${row},${col}`;

export function colToLetters(col: number): string {
  let n = col + 1;
  let out = "";
  while (n > 0) {
    const rem = (n - 1) % 26;
    out = String.fromCharCode(65 + rem) + out;
    n = Math.floor((n - 1) / 26);
  }
  return out;
}

export function lettersToCol(letters: string): number {
  let col = 0;
  const upper = letters.toUpperCase();
  for (let i = 0; i < upper.length; i++) {
    const code = upper.charCodeAt(i) - 64;
    if (code < 1 || code > 26) return -1;
    col = col * 26 + code;
  }
  return col - 1;
}

export function cellRef(row: number, col: number): string {
  return `${colToLetters(col)}${row + 1}`;
}

export function parseCellRef(ref: string): { row: number; col: number } | null {
  const match = /^([A-Za-z]+)([1-9]\d*)$/.exec(ref.trim());
  if (!match) return null;
  const col = lettersToCol(match[1]);
  const row = Number(match[2]) - 1;
  if (col < 0 || !Number.isSafeInteger(row) || row < 0) return null;
  return { row, col };
}

/// Converts a raw input string into a `SheetCell` preserving `styleIndex`.
export function buildCellFromRaw(raw: string, styleIndex: string | null): SheetCell {
  if (raw === "") return { raw: "", display: "", kind: "empty", styleIndex };
  if (raw.startsWith("=")) {
    return { raw, display: raw, kind: "formula", styleIndex };
  }
  const trimmed = raw.trim();
  if (/^(?:true|false)$/i.test(trimmed)) {
    const upper = trimmed.toUpperCase();
    return { raw: upper, display: upper, kind: "boolean", styleIndex };
  }
  if (/^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?$/.test(trimmed)) {
    const num = Number(trimmed);
    if (Number.isFinite(num)) {
      return { raw: trimmed, display: trimmed, kind: "number", styleIndex };
    }
  }
  return { raw, display: raw, kind: "string", styleIndex };
}

/// Splits clipboard TSV (or single-value text) into a 2D cell grid.
export function parseTsv(text: string): string[][] {
  const normalized = text.replace(/\r\n/g, "\n").replace(/\r/g, "\n");
  const lines = normalized.endsWith("\n") ? normalized.slice(0, -1).split("\n") : normalized.split("\n");
  return lines.map(line => line.split("\t"));
}

// ----- Minimal XML parser & writer -----

interface XmlNode {
  tag: string;
  attrs: Record<string, string>;
  children: XmlNode[];
  text: string;
}

const stripNs = (name: string) => {
  const idx = name.indexOf(":");
  return idx >= 0 ? name.slice(idx + 1) : name;
};

export function decodeXmlEntities(text: string): string {
  if (!text.includes("&")) return text;
  return text.replace(/&(#x[0-9a-fA-F]+|#\d+|amp|lt|gt|quot|apos);/g, (whole, entity: string) => {
    if (entity === "amp") return "&";
    if (entity === "lt") return "<";
    if (entity === "gt") return ">";
    if (entity === "quot") return '"';
    if (entity === "apos") return "'";
    if (entity.startsWith("#x") || entity.startsWith("#X")) {
      const code = Number.parseInt(entity.slice(2), 16);
      return Number.isFinite(code) ? String.fromCodePoint(code) : whole;
    }
    if (entity.startsWith("#")) {
      const code = Number.parseInt(entity.slice(1), 10);
      return Number.isFinite(code) ? String.fromCodePoint(code) : whole;
    }
    return whole;
  });
}

export function escapeXml(text: string): string {
  // Remove illegal XML 1.0 control characters so Excel opens the saved file cleanly.
  const clean = text.replace(/[\x00-\x08\x0B\x0C\x0E-\x1F]/g, "");
  return clean
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&apos;");
}

function parseAttrs(raw: string): Record<string, string> {
  const attrs: Record<string, string> = {};
  const re = /([^\s=/>]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g;
  let match: RegExpExecArray | null;
  while ((match = re.exec(raw)) !== null) {
    const value = decodeXmlEntities(match[2] ?? match[3] ?? "");
    attrs[match[1]] = value;
    const local = stripNs(match[1]);
    if (local !== match[1] && !(local in attrs)) attrs[local] = value;
  }
  return attrs;
}

function parseXml(xml: string): XmlNode | null {
  const root: XmlNode = { tag: "__root__", attrs: {}, children: [], text: "" };
  const stack: XmlNode[] = [root];
  let i = 0;
  const len = xml.length;

  while (i < len) {
    const lt = xml.indexOf("<", i);
    if (lt < 0) {
      stack[stack.length - 1].text += decodeXmlEntities(xml.slice(i));
      break;
    }
    if (lt > i) {
      stack[stack.length - 1].text += decodeXmlEntities(xml.slice(i, lt));
    }

    if (xml.startsWith("<!--", lt)) {
      const end = xml.indexOf("-->", lt + 4);
      i = end < 0 ? len : end + 3;
      continue;
    }
    if (xml.startsWith("<![CDATA[", lt)) {
      const end = xml.indexOf("]]>", lt + 9);
      const chunk = end < 0 ? xml.slice(lt + 9) : xml.slice(lt + 9, end);
      stack[stack.length - 1].text += chunk;
      i = end < 0 ? len : end + 3;
      continue;
    }
    if (xml.startsWith("<?", lt)) {
      const end = xml.indexOf("?>", lt + 2);
      i = end < 0 ? len : end + 2;
      continue;
    }
    if (xml.startsWith("<!", lt)) {
      const end = xml.indexOf(">", lt + 2);
      i = end < 0 ? len : end + 1;
      continue;
    }

    const gt = findTagEnd(xml, lt + 1);
    if (gt < 0) break;
    const body = xml.slice(lt + 1, gt);
    i = gt + 1;

    if (body.startsWith("/")) {
      if (stack.length > 1) stack.pop();
      continue;
    }

    const selfClosing = body.endsWith("/");
    const inner = selfClosing ? body.slice(0, -1).trimEnd() : body;
    const space = inner.search(/[\s]/);
    const rawTag = space < 0 ? inner : inner.slice(0, space);
    const attrPart = space < 0 ? "" : inner.slice(space + 1);
    const node: XmlNode = {
      tag: stripNs(rawTag),
      attrs: attrPart ? parseAttrs(attrPart) : {},
      children: [],
      text: "",
    };
    stack[stack.length - 1].children.push(node);
    if (!selfClosing) stack.push(node);
  }

  return root.children[0] ?? null;
}

function findTagEnd(xml: string, from: number): number {
  let quote = 0;
  for (let i = from; i < xml.length; i++) {
    const ch = xml.charCodeAt(i);
    if (quote) {
      if (ch === quote) quote = 0;
    } else if (ch === 34 || ch === 39) {
      quote = ch;
    } else if (ch === 62) {
      return i;
    }
  }
  return -1;
}

function childOf(node: XmlNode, tag: string): XmlNode | undefined {
  return node.children.find(c => c.tag === tag);
}

function childrenOf(node: XmlNode, tag: string): XmlNode[] {
  return node.children.filter(c => c.tag === tag);
}

function collectText(node: XmlNode): string {
  let out = "";
  if (node.tag === "t") out += node.text;
  for (const child of node.children) out += collectText(child);
  return out;
}

// ----- Excel date detection & formatting -----

const BUILTIN_DATE_FMTS = new Set([14, 15, 16, 17, 18, 19, 20, 21, 22, 45, 46, 47]);

function looksLikeDateFormat(code: string): boolean {
  const stripped = code
    .replace(/"[^"]*"/g, "")
    .replace(/\\./g, "")
    .replace(/\[[^\]]*\]/g, "");
  return /[ymdh]/i.test(stripped) && !/[#0?]/.test(stripped);
}

function parseStyleDates(stylesXml: string | null): boolean[] {
  if (!stylesXml) return [];
  const root = parseXml(stylesXml);
  if (!root) return [];

  const customDates = new Set<number>();
  const numFmts = childOf(root, "numFmts");
  if (numFmts) {
    for (const fmt of childrenOf(numFmts, "numFmt")) {
      const id = Number(fmt.attrs.numFmtId);
      const code = fmt.attrs.formatCode ?? "";
      if (Number.isFinite(id) && looksLikeDateFormat(code)) customDates.add(id);
    }
  }

  const cellXfs = childOf(root, "cellXfs");
  if (!cellXfs) return [];
  return childrenOf(cellXfs, "xf").map(xf => {
    const id = Number(xf.attrs.numFmtId);
    return BUILTIN_DATE_FMTS.has(id) || customDates.has(id);
  });
}

export function formatExcelDate(serial: number, date1904: boolean): string {
  if (!Number.isFinite(serial) || serial < 0) return String(serial);
  const wholeDays = Math.floor(serial);
  const frac = serial - wholeDays;
  const epoch = date1904 ? Date.UTC(1904, 0, 1) : Date.UTC(1899, 11, 31);
  // Excel's 1900 date system includes the fictitious 1900-02-29 (serial 60).
  const adjustedDays = !date1904 && wholeDays >= 60 ? wholeDays - 1 : wholeDays;
  const ms = epoch + adjustedDays * 86_400_000 + Math.round(frac * 86_400_000);
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return String(serial);
  const yyyy = String(d.getUTCFullYear()).padStart(4, "0");
  const mm = String(d.getUTCMonth() + 1).padStart(2, "0");
  const dd = String(d.getUTCDate()).padStart(2, "0");
  if (frac > 1e-6) {
    const hh = String(d.getUTCHours()).padStart(2, "0");
    const min = String(d.getUTCMinutes()).padStart(2, "0");
    return `${yyyy}-${mm}-${dd} ${hh}:${min}`;
  }
  return `${yyyy}-${mm}-${dd}`;
}

// ----- Archive lookup & workbook reading -----

function findArchiveEntry(archive: Record<string, Uint8Array>, target: string): { key: string; bytes: Uint8Array } | null {
  const norm = target.replace(/^\/+/, "");
  if (Object.hasOwn(archive, norm)) return { key: norm, bytes: archive[norm] };
  const lower = norm.toLowerCase();
  for (const key of Object.keys(archive)) {
    if (key.toLowerCase() === lower) return { key, bytes: archive[key] };
  }
  return null;
}

function readArchiveText(archive: Record<string, Uint8Array>, target: string): string | null {
  const entry = findArchiveEntry(archive, target);
  return entry ? strFromU8(entry.bytes) : null;
}

function resolveRelTarget(target: string): string {
  const clean = target.replace(/^\/+/, "");
  if (clean.startsWith("xl/")) return clean;
  if (clean.startsWith("../")) return clean.slice(3);
  return `xl/${clean}`;
}

function parseSharedStrings(xml: string | null): string[] {
  if (!xml) return [];
  const root = parseXml(xml);
  if (!root) return [];
  return childrenOf(root, "si").map(si => collectText(si));
}

function parseWorksheet(
  name: string,
  target: string,
  xml: string,
  sharedStrings: readonly string[],
  styleDates: readonly boolean[],
  date1904: boolean,
): SheetData {
  const root = parseXml(xml);
  const cells = new Map<string, SheetCell>();
  const colWidths = new Map<number, number>();
  let maxRow = 0;
  let maxCol = 0;

  if (root) {
    const colsNode = childOf(root, "cols");
    if (colsNode) {
      for (const col of childrenOf(colsNode, "col")) {
        const min = Number(col.attrs.min);
        const max = Number(col.attrs.max);
        const width = Number(col.attrs.width);
        if (Number.isFinite(min) && Number.isFinite(max) && Number.isFinite(width) && width > 0) {
          const px = Math.round(Math.min(320, Math.max(64, width * 7.5 + 16)));
          const end = Math.min(max, min + 256);
          for (let c = min; c <= end; c++) colWidths.set(c - 1, px);
        }
      }
    }

    const sheetData = childOf(root, "sheetData");
    if (sheetData) {
      let nextRow = 0;
      for (const rowNode of childrenOf(sheetData, "row")) {
        const rowAttr = Number(rowNode.attrs.r);
        const rowIndex = Number.isInteger(rowAttr) && rowAttr >= 1 ? rowAttr - 1 : nextRow;
        nextRow = rowIndex + 1;
        let nextCol = 0;

        for (const cNode of childrenOf(rowNode, "c")) {
          const parsed = cNode.attrs.r ? parseCellRef(cNode.attrs.r) : null;
          const row = parsed ? parsed.row : rowIndex;
          const col = parsed ? parsed.col : nextCol;
          nextCol = col + 1;

          const cell = decodeCellNode(cNode, sharedStrings, styleDates, date1904);
          if (cell.kind !== "empty") {
            cells.set(cellKey(row, col), cell);
            if (row + 1 > maxRow) maxRow = row + 1;
            if (col + 1 > maxCol) maxCol = col + 1;
          } else if (cell.styleIndex !== null) {
            cells.set(cellKey(row, col), cell);
          }
        }
      }
    }
  }

  return {
    name,
    target,
    rows: Math.max(maxRow + 5, 20),
    cols: Math.max(maxCol + 2, 10),
    cells,
    colWidths,
    dirtyCells: new Map(),
    formulasChanged: false,
  };
}

function decodeCellNode(
  cNode: XmlNode,
  sharedStrings: readonly string[],
  styleDates: readonly boolean[],
  date1904: boolean,
): SheetCell {
  const type = cNode.attrs.t ?? "";
  const styleIndex = cNode.attrs.s ?? null;
  const fNode = childOf(cNode, "f");
  const vNode = childOf(cNode, "v");
  const isNode = childOf(cNode, "is");

  const valueText = vNode ? vNode.text : "";

  if (fNode) {
    const formulaText = fNode.text.trim();
    const raw = formulaText ? `=${formulaText}` : valueText;
    let display = valueText || raw;
    if (type === "b") display = valueText === "1" ? "TRUE" : "FALSE";
    else if (type === "" && valueText && styleIndex !== null && styleDates[Number(styleIndex)]) {
      display = formatExcelDate(Number(valueText), date1904);
    }
    return { raw, display, kind: "formula", styleIndex };
  }

  if (type === "s") {
    const idx = Number(valueText);
    const str = Number.isInteger(idx) && idx >= 0 && idx < sharedStrings.length ? sharedStrings[idx] : "";
    return { raw: str, display: str, kind: str === "" ? "empty" : "string", styleIndex };
  }

  if (type === "inlineStr") {
    const str = isNode ? collectText(isNode) : "";
    return { raw: str, display: str, kind: str === "" ? "empty" : "string", styleIndex };
  }

  if (type === "str") {
    return { raw: valueText, display: valueText, kind: valueText === "" ? "empty" : "string", styleIndex };
  }

  if (type === "b") {
    const str = valueText === "1" || valueText.toLowerCase() === "true" ? "TRUE" : "FALSE";
    return { raw: str, display: str, kind: "boolean", styleIndex };
  }

  if (type === "e") {
    return { raw: valueText, display: valueText, kind: "error", styleIndex };
  }

  if (valueText !== "") {
    const num = Number(valueText);
    if (Number.isFinite(num) && styleIndex !== null && styleDates[Number(styleIndex)]) {
      const formatted = formatExcelDate(num, date1904);
      return { raw: formatted, display: formatted, kind: "date", styleIndex };
    }
    return { raw: valueText, display: valueText, kind: "number", styleIndex };
  }

  return { raw: "", display: "", kind: "empty", styleIndex };
}

/// Parses an `.xlsx` workbook from its raw ZIP bytes.
export function parseXlsx(bytes: Uint8Array): WorkbookData {
  let archive: Record<string, Uint8Array>;
  try {
    archive = unzipSync(bytes);
  } catch {
    throw new Error("Could not unpack this Excel file. It may be corrupted or encrypted.");
  }

  const workbookXml = readArchiveText(archive, "xl/workbook.xml");
  if (!workbookXml) throw new Error("This file is not a valid .xlsx workbook.");
  const wbRoot = parseXml(workbookXml);
  if (!wbRoot) throw new Error("Could not read workbook.xml.");

  const wbPr = childOf(wbRoot, "workbookPr");
  const date1904 = wbPr?.attrs.date1904 === "1" || wbPr?.attrs.date1904 === "true";

  const relsXml = readArchiveText(archive, "xl/_rels/workbook.xml.rels");
  const relMap = new Map<string, string>();
  if (relsXml) {
    const relsRoot = parseXml(relsXml);
    if (relsRoot) {
      for (const rel of childrenOf(relsRoot, "Relationship")) {
        if (rel.attrs.Id && rel.attrs.Target) {
          relMap.set(rel.attrs.Id, resolveRelTarget(rel.attrs.Target));
        }
      }
    }
  }

  const sharedStrings = parseSharedStrings(readArchiveText(archive, "xl/sharedStrings.xml"));
  const styleDates = parseStyleDates(readArchiveText(archive, "xl/styles.xml"));

  const sheetsNode = childOf(wbRoot, "sheets");
  const sheetEntries = sheetsNode ? childrenOf(sheetsNode, "sheet") : [];
  const sheets: SheetData[] = [];

  for (let idx = 0; idx < sheetEntries.length; idx++) {
    const entry = sheetEntries[idx];
    const name = entry.attrs.name || `Sheet ${idx + 1}`;
    const relId = entry.attrs["r:id"] ?? entry.attrs.id ?? "";
    const targetPath = relMap.get(relId) ?? `xl/worksheets/sheet${idx + 1}.xml`;
    const found = findArchiveEntry(archive, targetPath);
    if (!found) continue;
    sheets.push(parseWorksheet(name, found.key, strFromU8(found.bytes), sharedStrings, styleDates, date1904));
  }

  if (!sheets.length) throw new Error("No worksheets were found in this workbook.");
  return { archive, sheets, date1904 };
}

// ----- Surgical XML patching & serialization -----

interface RawRowSlice {
  rowNum: number;
  openTag: string;
  innerXml: string;
}

function extractTagRanges(xml: string, localTag: string): { start: number; end: number; openEnd: number; selfClosing: boolean; attrs: Record<string, string> }[] {
  const ranges: { start: number; end: number; openEnd: number; selfClosing: boolean; attrs: Record<string, string> }[] = [];
  let i = 0;
  while (i < xml.length) {
    const lt = xml.indexOf("<", i);
    if (lt < 0) break;
    if (xml.startsWith("<!--", lt)) {
      const end = xml.indexOf("-->", lt + 4);
      i = end < 0 ? xml.length : end + 3;
      continue;
    }
    const gt = findTagEnd(xml, lt + 1);
    if (gt < 0) break;
    const body = xml.slice(lt + 1, gt);
    i = gt + 1;
    if (body.startsWith("/") || body.startsWith("?") || body.startsWith("!")) continue;

    const selfClosing = body.endsWith("/");
    const inner = selfClosing ? body.slice(0, -1).trimEnd() : body;
    const space = inner.search(/[\s]/);
    const rawName = space < 0 ? inner : inner.slice(0, space);
    if (stripNs(rawName) !== localTag) continue;

    const attrs = space < 0 ? {} : parseAttrs(inner.slice(space + 1));
    if (selfClosing) {
      ranges.push({ start: lt, end: gt + 1, openEnd: gt + 1, selfClosing: true, attrs });
      continue;
    }

    // Walk forward tracking nesting depth for the same tag name.
    let depth = 1;
    let cursor = gt + 1;
    while (cursor < xml.length && depth > 0) {
      const nextLt = xml.indexOf("<", cursor);
      if (nextLt < 0) break;
      if (xml.startsWith("<!--", nextLt)) {
        const end = xml.indexOf("-->", nextLt + 4);
        cursor = end < 0 ? xml.length : end + 3;
        continue;
      }
      if (xml.startsWith("<![CDATA[", nextLt)) {
        const end = xml.indexOf("]]>", nextLt + 9);
        cursor = end < 0 ? xml.length : end + 3;
        continue;
      }
      const nextGt = findTagEnd(xml, nextLt + 1);
      if (nextGt < 0) break;
      const nextBody = xml.slice(nextLt + 1, nextGt);
      cursor = nextGt + 1;
      if (nextBody.startsWith("/")) {
        const closeName = nextBody.slice(1).trim();
        if (stripNs(closeName) === localTag) depth--;
      } else if (!nextBody.endsWith("/") && !nextBody.startsWith("?") && !nextBody.startsWith("!")) {
        const sp = nextBody.search(/[\s]/);
        const openName = sp < 0 ? nextBody : nextBody.slice(0, sp);
        if (stripNs(openName) === localTag) depth++;
      }
    }
    ranges.push({ start: lt, end: cursor, openEnd: gt + 1, selfClosing: false, attrs });
    i = cursor;
  }
  return ranges;
}

/// `ns` is the sheet's own prefix with its colon, such as `x:`, or empty.
function encodeCellXml(ns: string, row: number, col: number, raw: string, styleIndex: string | null): string | null {
  const styleAttr = styleIndex !== null ? ` s="${escapeXml(styleIndex)}"` : "";
  const cell = (attrs: string, inner: string) => `<${ns}c r="${cellRef(row, col)}"${styleAttr}${attrs}>${inner}</${ns}c>`;
  if (raw === "") {
    return styleIndex !== null ? `<${ns}c r="${cellRef(row, col)}"${styleAttr}/>` : null;
  }
  if (raw.startsWith("=")) {
    return cell("", `<${ns}f>${escapeXml(raw.slice(1))}</${ns}f>`);
  }
  const trimmed = raw.trim();
  if (/^(?:true|false)$/i.test(trimmed)) {
    return cell(' t="b"', `<${ns}v>${trimmed.toUpperCase() === "TRUE" ? "1" : "0"}</${ns}v>`);
  }
  if (/^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?$/.test(trimmed) && Number.isFinite(Number(trimmed))) {
    return cell("", `<${ns}v>${trimmed}</${ns}v>`);
  }
  return cell(' t="inlineStr"', `<${ns}is><${ns}t xml:space="preserve">${escapeXml(raw)}</${ns}t></${ns}is>`);
}

/// The last column and row a sheet has: `YTD2024` is a name, not a cell.
const LAST_COL = lettersToCol("XFD"), LAST_ROW = 1_048_576;

/// `formula` as it reads `rows` further down and `cols` further right: relative references move,
/// `$` ones, names, text and quoted sheet names stay.
export function shiftFormula(formula: string, rows: number, cols: number): string {
  const real = (col: string, row: string) => (!col || lettersToCol(col) <= LAST_COL) && (!row || (Number(row) >= 1 && Number(row) <= LAST_ROW));
  const column = (fixed: string, name: string) => fixed ? fixed + name : colToLetters(Math.max(0, lettersToCol(name) + cols));
  const line = (fixed: string, name: string) => fixed ? fixed + name : String(Math.max(1, Number(name) + rows));
  const parts = /"(?:[^"]|"")*"|'(?:[^']|'')*'|(?<![\p{L}\p{N}_.$\\])(?:(\$?)([A-Za-z]{1,3})(\$?)(\d{1,7})|(\$?)([A-Za-z]{1,3}):(\$?)([A-Za-z]{1,3})|(\$?)(\d{1,7}):(\$?)(\d{1,7}))(?![\p{L}\p{N}_.(!])/gu;

  return formula.replace(parts, (whole, c$, c, r$, r, a$, a, b$, b, m$, m, n$, n) => {
    if (c) return real(c, r) ? column(c$, c) + line(r$, r) : whole;
    if (a) return real(a, "") && real(b, "") ? `${column(a$, a)}:${column(b$, b)}` : whole;
    if (m) return real("", m) && real("", n) ? `${line(m$, m)}:${line(n$, n)}` : whole;
    return whole;
  });
}

/// Cells filled from one formula name it by number, and only the first of them holds it. When
/// that one is edited, each of the others gets the formula written out, as it reads there.
function writeOutSharedFormulas(ns: string, inner: string, edited: (row: number, col: number) => boolean): string {
  if (!/\bt="shared"/.test(inner)) return inner;

  const masters = new Map<string, { row: number; col: number; formula: string }>();
  let out = "", copied = 0, row = -1;

  for (const line of extractTagRanges(inner, "row")) {
    const number = Number(line.attrs.r);
    row = Number.isInteger(number) && number >= 1 ? number - 1 : row + 1;
    const cells = line.selfClosing ? "" : inner.slice(line.openEnd, line.end);
    let col = -1;

    for (const range of extractTagRanges(cells, "c")) {
      col = (range.attrs.r ? parseCellRef(range.attrs.r)?.col : undefined) ?? col + 1;
      const xml = cells.slice(range.start, range.end), f = extractTagRanges(xml, "f")[0];
      if (!f || f.attrs.t !== "shared" || !f.attrs.si) continue;

      if (f.attrs.ref) {
        const formula = f.selfClosing ? "" : decodeXmlEntities(xml.slice(f.openEnd, xml.lastIndexOf("<", f.end - 1)));
        if (edited(row, col) && formula) masters.set(f.attrs.si, { row, col, formula });
        else masters.delete(f.attrs.si);
        continue;
      }

      const from = masters.get(f.attrs.si);
      if (!from || edited(row, col)) continue;
      const at = line.openEnd + range.start;
      out += `${inner.slice(copied, at + f.start)}<${ns}f>${escapeXml(shiftFormula(from.formula, row - from.row, col - from.col))}</${ns}f>`;
      copied = at + f.end;
    }
  }

  return out + inner.slice(copied);
}

function patchRowXml(ns: string, rowNum: number, openTag: string, innerXml: string, dirtyByCol: Map<number, { raw: string; styleIndex: string | null }>): string {
  const existingCells = new Map<number, string>();
  let nextCol = 0;
  for (const range of extractTagRanges(innerXml, "c")) {
    const parsed = range.attrs.r ? parseCellRef(range.attrs.r) : null;
    const col = parsed ? parsed.col : nextCol;
    nextCol = col + 1;
    if (!dirtyByCol.has(col)) {
      existingCells.set(col, innerXml.slice(range.start, range.end));
    }
  }

  for (const [col, edit] of dirtyByCol) {
    const encoded = encodeCellXml(ns, rowNum - 1, col, edit.raw, edit.styleIndex);
    if (encoded !== null) existingCells.set(col, encoded);
    else existingCells.delete(col);
  }

  if (existingCells.size === 0) return "";
  const sorted = [...existingCells.entries()].sort((a, b) => a[0] - b[0]).map(([, xml]) => xml).join("");
  return `${openTag}${sorted}</${ns}row>`;
}

function patchWorksheetXml(xml: string, sheet: SheetData): string {
  if (sheet.dirtyCells.size === 0) return xml;

  const dirtyByRow = new Map<number, Map<number, { raw: string; styleIndex: string | null }>>();
  for (const [key, raw] of sheet.dirtyCells) {
    const [rStr, cStr] = key.split(",");
    const row = Number(rStr);
    const col = Number(cStr);
    const styleIndex = sheet.cells.get(key)?.styleIndex ?? null;
    const rowNum = row + 1;
    let map = dirtyByRow.get(rowNum);
    if (!map) {
      map = new Map();
      dirtyByRow.set(rowNum, map);
    }
    map.set(col, { raw, styleIndex });
  }

  const sdRanges = extractTagRanges(xml, "sheetData");
  if (!sdRanges.length) return xml;
  const sd = sdRanges[0];
  // Some writers prefix every tag of the sheet.
  const ns = /^<([\w.-]+:)/.exec(xml.slice(sd.start, sd.openEnd))?.[1] ?? "";
  const inner = writeOutSharedFormulas(ns, sd.selfClosing ? "" : xml.slice(sd.openEnd, xml.lastIndexOf("<", sd.end - 1)), (row, col) => dirtyByRow.get(row + 1)?.has(col) ?? false);

  const rawRows = new Map<number, RawRowSlice>();
  let nextRowNum = 1;
  for (const range of extractTagRanges(inner, "row")) {
    const rAttr = Number(range.attrs.r);
    const rowNum = Number.isInteger(rAttr) && rAttr >= 1 ? rAttr : nextRowNum;
    nextRowNum = rowNum + 1;
    const openTag = range.selfClosing ? `<${ns}row r="${rowNum}">` : inner.slice(range.start, range.openEnd);
    const closeIdx = range.selfClosing ? range.end : inner.lastIndexOf("<", range.end - 1);
    const rowInner = range.selfClosing ? "" : inner.slice(range.openEnd, closeIdx);
    rawRows.set(rowNum, { rowNum, openTag, innerXml: rowInner });
  }

  const allRowNums = new Set<number>([...rawRows.keys(), ...dirtyByRow.keys()]);
  const sortedRowNums = [...allRowNums].sort((a, b) => a - b);

  const outRows: string[] = [];
  for (const rowNum of sortedRowNums) {
    const dirtyCols = dirtyByRow.get(rowNum);
    const existing = rawRows.get(rowNum);
    if (!dirtyCols) {
      if (existing) outRows.push(`${existing.openTag}${existing.innerXml}</${ns}row>`);
      continue;
    }
    const patched = patchRowXml(ns, rowNum, existing?.openTag ?? `<${ns}row r="${rowNum}">`, existing?.innerXml ?? "", dirtyCols);
    if (patched) outRows.push(patched);
  }

  const newSheetData = `<${ns}sheetData>${outRows.join("")}</${ns}sheetData>`;
  let updated = xml.slice(0, sd.start) + newSheetData + xml.slice(sd.end);

  // Update <dimension ref="..."/> when present so Excel sees the new used range.
  let maxRow = 0;
  let maxCol = 0;
  for (const [key, cell] of sheet.cells) {
    if (cell.kind === "empty" && cell.styleIndex === null) continue;
    const [rStr, cStr] = key.split(",");
    maxRow = Math.max(maxRow, Number(rStr));
    maxCol = Math.max(maxCol, Number(cStr));
  }
  const dimRef = `A1:${cellRef(maxRow, maxCol)}`;
  updated = updated.replace(/<((?:[\w.-]+:)?dimension)\b[^>]*\bref="[^"]*"[^>]*\/>/, `<$1 ref="${dimRef}"/>`);
  return updated;
}

/// Applies all pending cell edits to the workbook's ZIP archive and returns the `.xlsx` bytes.
export function serializeXlsx(workbook: WorkbookData): Uint8Array {
  const nextArchive: Record<string, Uint8Array> = { ...workbook.archive };
  let dropCalcChain = false;

  for (const sheet of workbook.sheets) {
    if (sheet.dirtyCells.size === 0) continue;
    const original = nextArchive[sheet.target];
    if (!original) continue;
    const patched = patchWorksheetXml(strFromU8(original), sheet);
    nextArchive[sheet.target] = strToU8(patched);
    if (sheet.formulasChanged) dropCalcChain = true;
  }

  if (dropCalcChain) {
    const calc = findArchiveEntry(nextArchive, "xl/calcChain.xml");
    if (calc) delete nextArchive[calc.key];
    const ct = findArchiveEntry(nextArchive, "[Content_Types].xml");
    if (ct) {
      const cleaned = strFromU8(ct.bytes).replace(/<Override\b[^>]*PartName="\/xl\/calcChain\.xml"[^>]*\/>/gi, "");
      nextArchive[ct.key] = strToU8(cleaned);
    }
    const rels = findArchiveEntry(nextArchive, "xl/_rels/workbook.xml.rels");
    if (rels) {
      const cleaned = strFromU8(rels.bytes).replace(/<Relationship\b[^>]*Target="[^"]*calcChain\.xml"[^>]*\/>/gi, "");
      nextArchive[rels.key] = strToU8(cleaned);
    }
  }

  return zipSync(nextArchive, { level: 6 });
}

/// Builds a minimal valid `.xlsx` workbook from plain sheet data (useful for tests and creation).
export function createXlsx(sheets: { name: string; rows: (string | number | boolean | null | undefined)[][] }[]): Uint8Array {
  const list = sheets.length ? sheets : [{ name: "Sheet1", rows: [] }];
  const files: Record<string, Uint8Array> = {};

  const overrides = list
    .map((_, i) => `<Override PartName="/xl/worksheets/sheet${i + 1}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>`)
    .join("");
  files["[Content_Types].xml"] = strToU8(
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>`
    + `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">`
    + `<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>`
    + `<Default Extension="xml" ContentType="application/xml"/>`
    + `<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>`
    + overrides
    + `</Types>`,
  );

  files["_rels/.rels"] = strToU8(
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>`
    + `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">`
    + `<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>`
    + `</Relationships>`,
  );

  const wbSheets = list
    .map((s, i) => `<sheet name="${escapeXml(s.name)}" sheetId="${i + 1}" r:id="rId${i + 1}"/>`)
    .join("");
  files["xl/workbook.xml"] = strToU8(
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>`
    + `<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">`
    + `<sheets>${wbSheets}</sheets>`
    + `</workbook>`,
  );

  const wbRels = list
    .map((_, i) => `<Relationship Id="rId${i + 1}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet${i + 1}.xml"/>`)
    .join("");
  files["xl/_rels/workbook.xml.rels"] = strToU8(
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>`
    + `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">${wbRels}</Relationships>`,
  );

  list.forEach((sheet, idx) => {
    const rowXml: string[] = [];
    let maxRow = 0;
    let maxCol = 0;
    sheet.rows.forEach((row, r) => {
      const cells: string[] = [];
      row.forEach((val, c) => {
        if (val === null || val === undefined || val === "") return;
        maxRow = Math.max(maxRow, r);
        maxCol = Math.max(maxCol, c);
        const ref = cellRef(r, c);
        if (typeof val === "number" && Number.isFinite(val)) {
          cells.push(`<c r="${ref}"><v>${val}</v></c>`);
        } else if (typeof val === "boolean") {
          cells.push(`<c r="${ref}" t="b"><v>${val ? 1 : 0}</v></c>`);
        } else {
          const text = String(val);
          if (text.startsWith("=")) cells.push(`<c r="${ref}"><f>${escapeXml(text.slice(1))}</f></c>`);
          else cells.push(`<c r="${ref}" t="inlineStr"><is><t xml:space="preserve">${escapeXml(text)}</t></is></c>`);
        }
      });
      if (cells.length) rowXml.push(`<row r="${r + 1}">${cells.join("")}</row>`);
    });
    files[`xl/worksheets/sheet${idx + 1}.xml`] = strToU8(
      `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>`
      + `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">`
      + `<dimension ref="A1:${cellRef(maxRow, maxCol)}"/>`
      + `<sheetData>${rowXml.join("")}</sheetData>`
      + `</worksheet>`,
    );
  });

  return zipSync(files, { level: 6 });
}
