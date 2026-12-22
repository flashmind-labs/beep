// RFC-4180 CSV/TSV parsing, serialization, LRU page cache for large disk-backed
// CSVs, and in-memory cell search for workbooks and small CSV files.
import { buildCellFromRaw, cellKey, type SheetCell, type SheetData, type WorkbookData } from "./xlsx-state.ts";

export const CSV_PAGE_SIZE = 200;
export const CSV_MAX_CACHED_PAGES = 16;
export const CSV_SEARCH_LIMIT = 200;

export interface SheetSearchHit {
  sheetIndex: number;
  row: number;
  col: number;
  value: string;
}

/// Wire shape of `beep_proto::node::agent::CsvReply`.
export type CsvQueryReply =
  | { Meta: { size: number; total_rows: number; cols: number; delimiter: number; editable: boolean; rows: string[][] } }
  | { Rows: { start: number; total_rows: number; rows: string[][] } }
  | { Search: { hits: { row: number; col: number; value: string }[]; has_more: boolean; next_row: number } };

export interface CsvMeta {
  size: number;
  total_rows: number;
  cols: number;
  delimiter: number;
  editable: boolean;
  rows: string[][];
}

/// Detects delimiter (`,`, `\t`, or `;`) from the start of a CSV/TSV string.
export function detectCsvDelimiter(text: string, hintExt?: string): string {
  if (hintExt?.toLowerCase() === "tsv") return "\t";
  const sample = text.startsWith("\uFEFF") ? text.slice(1, 16_384) : text.slice(0, 16_384);
  const candidates = [",", "\t", ";"];
  let best = ",";
  let bestScore = 0;

  for (const cand of candidates) {
    const counts: number[] = [];
    let inQuotes = false;
    let cur = 0;

    for (let i = 0; i < sample.length && counts.length < 20; i++) {
      const ch = sample[i];
      if (inQuotes) {
        if (ch === '"') {
          if (sample[i + 1] === '"') i++;
          else inQuotes = false;
        }
      } else if (ch === '"') {
        inQuotes = true;
      } else if (ch === cand) {
        cur++;
      } else if (ch === "\n" || ch === "\r") {
        if (ch === "\r" && sample[i + 1] === "\n") i++;
        counts.push(cur);
        cur = 0;
      }
    }
    if (cur > 0 || counts.length) counts.push(cur);
    const nonZero = counts.filter(c => c > 0);
    if (!nonZero.length) continue;
    const total = nonZero.reduce((a, b) => a + b, 0);
    const first = nonZero[0];
    const consistent = nonZero.filter(c => c === first).length;
    const score = total + consistent * 10;
    if (score > bestScore) {
      bestScore = score;
      best = cand;
    }
  }

  return best;
}

/// Parses RFC-4180 CSV/TSV text (handling BOM, quoted newlines, and `""` escapes).
export function parseCsvText(text: string, explicitDelimiter?: string, hintExt?: string): { rows: string[][]; lines: string[]; delimiter: string; eol: string } {
  const stripped = text.startsWith("\uFEFF") ? text.slice(1) : text;
  const eol = stripped.includes("\r\n") ? "\r\n" : stripped.includes("\r") && !stripped.includes("\n") ? "\r" : "\n";
  const delimiter = explicitDelimiter ?? detectCsvDelimiter(stripped, hintExt);
  const rows: string[][] = [];
  // The source of each row with its line end, to write an unchanged one back as it was.
  const lines: string[] = [];
  let lineStart = 0;
  if (!stripped.length) return { rows, lines, delimiter, eol };

  let row: string[] = [];
  let field = "";
  let inQuotes = false;
  let fieldStart = true;

  for (let i = 0; i < stripped.length; i++) {
    const ch = stripped[i];
    if (inQuotes) {
      if (ch === '"') {
        if (stripped[i + 1] === '"') {
          field += '"';
          i++;
        } else {
          inQuotes = false;
        }
      } else {
        field += ch;
      }
      continue;
    }

    if (fieldStart && ch === '"') {
      inQuotes = true;
      fieldStart = false;
      continue;
    }

    if (ch === delimiter) {
      row.push(field);
      field = "";
      fieldStart = true;
      continue;
    }

    if (ch === "\n" || ch === "\r") {
      if (ch === "\r" && stripped[i + 1] === "\n") i++;
      row.push(field);
      rows.push(row);
      lines.push(stripped.slice(lineStart, i + 1));
      lineStart = i + 1;
      row = [];
      field = "";
      fieldStart = true;
      continue;
    }

    field += ch;
    fieldStart = false;
  }

  // Only push the final line if it had content (avoids phantom row after trailing newline).
  if (!fieldStart || row.length > 0 || field.length > 0) {
    row.push(field);
    rows.push(row);
    lines.push(stripped.slice(lineStart));
  }

  return { rows, lines, delimiter, eol };
}

/// Serializes a `SheetData` back into RFC-4180 CSV/TSV text. A row nobody edited goes back as
/// the file had it, and an edited one keeps its number of fields.
export function serializeCsvSheet(sheet: SheetData, delimiter: string, eol = "\n"): string {
  const source = sheet.csv ?? { bom: "", rows: [], lines: [] };
  const edited = new Map<number, string[]>();
  let count = source.rows.length;

  for (const [key, cell] of sheet.cells) {
    if (cell.kind === "empty" && cell.raw === "") continue;
    const [row, col] = key.split(",").map(Number);
    const fields = edited.get(row) ?? [];
    // What was typed, not the cell it was read as: `true` stays `true`.
    fields[col] = sheet.dirtyCells.get(key) ?? cell.raw;
    edited.set(row, fields);
    count = Math.max(count, row + 1);
  }

  let out = source.bom;
  for (let row = 0; row < count; row++) {
    const was = source.rows[row] ?? [], now = edited.get(row) ?? [];
    const fields = Array.from({ length: Math.max(was.length, now.length) }, (_, col) => now[col] ?? "");
    const same = row < source.rows.length && fields.every((field, col) => field === (was[col] ?? ""));
    const line = same ? source.lines[row] : fields.map(field => escapeCsvField(field, delimiter)).join(delimiter) + eol;
    // Only the last line of a file can lack its end.
    out += same && row < count - 1 && !/[\r\n]$/.test(line) ? line + eol : line;
  }

  return out;
}

function escapeCsvField(value: string, delimiter: string): string {
  if (value.includes(delimiter) || value.includes('"') || value.includes("\n") || value.includes("\r")) {
    return `"${value.replace(/"/g, '""')}"`;
  }
  return value;
}

/// Builds a `WorkbookData` from a small CSV/TSV text so `SheetView` can edit it identically to `.xlsx`.
export function csvTextToWorkbook(text: string, name: string, hintExt?: string): { workbook: WorkbookData; delimiter: string; eol: string } {
  const { rows, lines, delimiter, eol } = parseCsvText(text, undefined, hintExt);
  const cells = new Map<string, SheetCell>();
  let maxCol = 0;

  rows.forEach((cols, r) => {
    if (cols.length > maxCol) maxCol = cols.length;
    cols.forEach((raw, c) => {
      if (raw === "") return;
      cells.set(cellKey(r, c), { ...buildCellFromRaw(raw, null), raw });
    });
  });

  const sheet: SheetData = {
    name,
    target: "",
    rows: Math.max(rows.length + 5, 20),
    cols: Math.max(maxCol + 2, 10),
    cells,
    colWidths: new Map(),
    dirtyCells: new Map(),
    formulasChanged: false,
    csv: { bom: text.startsWith("\uFEFF") ? "\uFEFF" : "", rows, lines },
  };

  return {
    workbook: { archive: {}, sheets: [sheet], date1904: false },
    delimiter,
    eol,
  };
}

/// Searches all sheets of an in-memory `WorkbookData` for `query`.
export function searchWorkbook(
  workbook: WorkbookData,
  query: string,
  caseSensitive: boolean,
  limit = CSV_SEARCH_LIMIT,
): { hits: SheetSearchHit[]; hasMore: boolean } {
  if (!query) return { hits: [], hasMore: false };
  const needle = caseSensitive ? query : query.toLowerCase();
  const hits: SheetSearchHit[] = [];

  for (let sheetIndex = 0; sheetIndex < workbook.sheets.length; sheetIndex++) {
    const sheet = workbook.sheets[sheetIndex];
    // Collect populated entries in row-major order so Next/Previous steps cleanly top-to-bottom.
    const coords: { row: number; col: number; cell: SheetCell }[] = [];
    for (const [key, cell] of sheet.cells) {
      if (cell.kind === "empty" && !cell.display && !cell.raw) continue;
      const [rStr, cStr] = key.split(",");
      coords.push({ row: Number(rStr), col: Number(cStr), cell });
    }
    coords.sort((a, b) => a.row - b.row || a.col - b.col);

    for (const { row, col, cell } of coords) {
      const displayHay = caseSensitive ? cell.display : cell.display.toLowerCase();
      const rawHay = caseSensitive ? cell.raw : cell.raw.toLowerCase();
      if (displayHay.includes(needle) || rawHay.includes(needle)) {
        if (hits.length >= limit) return { hits, hasMore: true };
        hits.push({ sheetIndex, row, col, value: cell.display || cell.raw });
      }
    }
  }

  return { hits, hasMore: false };
}

/// Bounded LRU page cache for large disk-backed CSV files (keeps webview memory flat).
export class CsvPageCache {
  private pages = new Map<number, string[][]>();
  readonly pageSize: number;
  readonly maxPages: number;

  constructor(pageSize = CSV_PAGE_SIZE, maxPages = CSV_MAX_CACHED_PAGES) {
    this.pageSize = pageSize;
    this.maxPages = maxPages;
  }

  pageOf(row: number): number {
    return Math.floor(row / this.pageSize);
  }

  hasPage(pageIndex: number): boolean {
    return this.pages.has(pageIndex);
  }

  setPage(pageIndex: number, rows: string[][]): void {
    this.pages.delete(pageIndex);
    this.pages.set(pageIndex, rows);
    while (this.pages.size > this.maxPages) {
      const oldest = this.pages.keys().next().value;
      if (oldest === undefined) break;
      this.pages.delete(oldest);
    }
  }

  getRow(row: number): string[] | null {
    const pageIndex = this.pageOf(row);
    const page = this.pages.get(pageIndex);
    if (!page) return null;
    // Touch LRU order.
    this.pages.delete(pageIndex);
    this.pages.set(pageIndex, page);
    return page[row - pageIndex * this.pageSize] ?? [];
  }

  size(): number {
    return this.pages.size;
  }

  clear(): void {
    this.pages.clear();
  }
}
