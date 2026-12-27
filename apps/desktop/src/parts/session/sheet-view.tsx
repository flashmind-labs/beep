// Virtualized spreadsheet viewer/editor for .xlsx, .csv and .tsv tabs.
// Small files (<= 3 MB) load editable in memory; large CSV/TSV files stay on
// disk and page rows + grep-style search through `agent_csv_query`.
import { useVirtualizer } from "@tanstack/react-virtual";
import { useCallback, useEffect, useMemo, useRef, useState, type ClipboardEvent, type KeyboardEvent } from "react";
import { addMention } from "../../stores/agents/mentions.ts";
import {
  CSV_PAGE_SIZE,
  CSV_SEARCH_LIMIT,
  CsvPageCache,
  csvTextToWorkbook,
  searchWorkbook,
  serializeCsvSheet,
  type CsvMeta,
  type CsvQueryReply,
  type SheetSearchHit,
} from "../../stores/agentpane/csv-state.ts";
import { bytesToBase64, extension, isCsvPath } from "../../stores/agentpane/media-state.ts";
import { P, type MediaTab } from "../../stores/agentpane/pane-state.ts";
import { readError, saveWorkFile } from "../../stores/agentpane/read-file.ts";
import { mentioned } from "../../stores/agentpane/worktree-state.ts";
import {
  buildCellFromRaw,
  cellKey,
  cellRef,
  colToLetters,
  MAX_EDITABLE_XLSX_BYTES,
  MAX_VIEWABLE_XLSX_BYTES,
  parseTsv,
  parseXlsx,
  serializeXlsx,
  type CellDelta,
  type SheetCell,
  type SheetData,
  type SheetUndoEntry,
  type WorkbookData,
} from "../../stores/agentpane/xlsx-state.ts";
import { Icon } from "../../ui/icons.tsx";
import { Button, ChipToggle, IconButton } from "../../ui/kit.tsx";
import { onPhone, primaryModifier } from "../../ui/platform.ts";
import { invoke, nativeFiles } from "../../ui/tauri.ts";
import { FileActions } from "./media-view.tsx";
import { fileSize } from "./media.tsx";
import { discardSheet, noteTab, touchTab } from "./pane-tabs.ts";
import { load } from "./read.ts";

const MAX_UNDO = 100;
const ROW_HEIGHT = 25;

interface CellPos { row: number; col: number }
interface InlineEdit extends CellPos { value: string }

interface ParsedSource {
  workbook: WorkbookData | null;
  csvDelimiter: string;
  csvEol: string;
  error: string;
  /// Its text is not UTF-8: writing it back would spoil what could not be read.
  lossy?: boolean;
}

/// A file as it is open: its workbook takes the edits, with what undoes them.
interface OpenSource { parsed: ParsedSource; undo: SheetUndoEntry[]; redo: SheetUndoEntry[]; saving: boolean }

/// By the bytes it was read from, so edits not saved yet outlive the view: the tab can move to
/// another dock, or its session can go off screen.
const openSources = new WeakMap<ArrayBuffer, OpenSource>();

function openSource(bytes: ArrayBuffer | null, name: string, isCsv: boolean): OpenSource {
  const open = bytes && openSources.get(bytes);
  if (open) return open;
  const source: OpenSource = { parsed: parseSource(bytes, name, isCsv), undo: [], redo: [], saving: false };
  if (bytes) openSources.set(bytes, source);
  return source;
}

const isEdited = (workbook: WorkbookData | null) => !!workbook?.sheets.some(s => s.dirtyCells.size > 0);

function parseSource(bytes: ArrayBuffer | null, name: string, isCsv: boolean): ParsedSource {
  if (!bytes) return { workbook: null, csvDelimiter: ",", csvEol: "\n", error: "" };
  if (bytes.byteLength > MAX_VIEWABLE_XLSX_BYTES) {
    return {
      workbook: null,
      csvDelimiter: ",",
      csvEol: "\n",
      error: `This file is ${fileSize(bytes.byteLength)}, over the 20 MB preview limit. Open or save it instead.`,
    };
  }
  try {
    if (isCsv) {
      const text = new TextDecoder("utf-8", { ignoreBOM: true }).decode(new Uint8Array(bytes));
      const parsed = csvTextToWorkbook(text, name, extension(name));
      return { workbook: parsed.workbook, csvDelimiter: parsed.delimiter, csvEol: parsed.eol, error: "", lossy: !isUtf8(bytes) };
    }
    return { workbook: parseXlsx(new Uint8Array(bytes)), csvDelimiter: ",", csvEol: "\n", error: "" };
  } catch (error) {
    return { workbook: null, csvDelimiter: ",", csvEol: "\n", error: error instanceof Error ? error.message : String(error) };
  }
}

function isUtf8(bytes: ArrayBuffer) {
  try {
    new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array(bytes));
    return true;
  } catch {
    return false;
  }
}

export default function SheetView({
  tab,
  bytes,
  csvMeta,
  findRequest,
  machine,
}: {
  tab: MediaTab;
  bytes: ArrayBuffer | null;
  csvMeta: CsvMeta | null;
  findRequest: number;
  machine: string | null;
}) {
  const isCsv = isCsvPath(tab.rel ?? tab.path ?? tab.name);
  const pagedCsv = !bytes && !!csvMeta;

  const [reloadSeq, setReloadSeq] = useState(0);
  const source = useMemo(() => openSource(bytes, tab.name, isCsv), [bytes, tab.name, isCsv, reloadSeq]);
  const { parsed, saving } = source;
  const workbook = parsed.workbook;
  const [activeIndex, setActiveIndex] = useState(0);
  const [selected, setSelected] = useState<CellPos>({ row: 0, col: 0 });
  const [editing, setEditing] = useState<InlineEdit | null>(null);
  const [formulaDraft, setFormulaDraft] = useState("");
  const [formulaFocused, setFormulaFocused] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [conflict, setConflict] = useState(false);
  const [, setRev] = useState(0);

  // Disk-backed CSV LRU page cache.
  const pageCache = useRef(new CsvPageCache(CSV_PAGE_SIZE));
  const inFlightPages = useRef(new Set<number>());
  const [pageTick, setPageTick] = useState(0);

  // Search state (works for .xlsx, small CSV, and disk-backed large CSV).
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [searchHits, setSearchHits] = useState<SheetSearchHit[]>([]);
  const [searchIndex, setSearchIndex] = useState(0);
  const [searchHasMore, setSearchHasMore] = useState(false);
  const [searchNextRow, setSearchNextRow] = useState(0);
  const [searching, setSearching] = useState(false);
  const [searchError, setSearchError] = useState("");
  const [searchRan, setSearchRan] = useState(false);
  const searchSeq = useRef(0);
  const searchInputRef = useRef<HTMLInputElement>(null);

  // Set while Escape takes the keys off a field, which must not commit it.
  const cancelling = useRef(false);
  const gridRef = useRef<HTMLDivElement>(null);
  const inlineRef = useRef<HTMLInputElement>(null);

  const phone = onPhone();
  const writable = !pagedCsv && !!tab.rel && !phone && !!bytes && bytes.byteLength <= MAX_EDITABLE_XLSX_BYTES && !parsed.lossy;
  // A save writes the cells as they are when it starts, and the file is read again after it.
  const editable = writable && !saving;
  const sheetIndex = workbook ? Math.min(activeIndex, workbook.sheets.length - 1) : 0;
  const sheet: SheetData | null = workbook ? workbook.sheets[sheetIndex] ?? null : null;

  const totalRows = pagedCsv ? Math.max(csvMeta?.total_rows ?? 0, 1) : (sheet?.rows ?? 0);
  const totalCols = pagedCsv ? Math.max(csvMeta?.cols ?? 0, 1) : (sheet?.cols ?? 0);

  // Seed page 0 whenever a paged CSV loads or reloads.
  useEffect(() => {
    pageCache.current.clear();
    inFlightPages.current.clear();
    if (csvMeta?.rows.length) {
      pageCache.current.setPage(0, csvMeta.rows);
    }
    setPageTick(t => t + 1);
  }, [csvMeta, reloadSeq]);

  // Reset edit session state whenever the backing bytes/meta reload.
  useEffect(() => {
    const edited = isEdited(workbook);
    setEditing(null);
    setDirty(edited);
    setConflict(false);
    if (tab.sheet) tab.sheet.dirty = edited;
  }, [bytes, csvMeta, reloadSeq, tab, workbook]);

  // Open & focus search input when Cmd/Ctrl+F is pressed in the pane.
  useEffect(() => {
    if (findRequest <= 0) return;
    setSearchOpen(true);
  }, [findRequest]);

  useEffect(() => {
    if (!searchOpen) return;
    searchInputRef.current?.focus();
    searchInputRef.current?.select();
  }, [searchOpen, findRequest]);

  const virtualizer = useVirtualizer({
    count: totalRows,
    getScrollElement: () => gridRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 12,
  });

  const virtualItems = virtualizer.getVirtualItems();

  const requestPage = useCallback((pageIndex: number) => {
    if (!pagedCsv || !csvMeta || !tab.rel || !P.session) return;
    if (pageIndex < 0 || pageIndex * CSV_PAGE_SIZE >= csvMeta.total_rows) return;
    if (pageCache.current.hasPage(pageIndex) || inFlightPages.current.has(pageIndex)) return;

    const session = P.session;
    const root = tab.root ?? session.cwd;
    const relPath = tab.rel;
    const start = pageIndex * CSV_PAGE_SIZE;
    inFlightPages.current.add(pageIndex);

    void invoke<CsvQueryReply>("agent_csv_query", {
      machineId: session.machine_id,
      root,
      path: relPath,
      op: { Rows: { delimiter: csvMeta.delimiter, start, count: CSV_PAGE_SIZE } },
    }).then(reply => {
      inFlightPages.current.delete(pageIndex);
      if ("Rows" in reply) {
        pageCache.current.setPage(pageIndex, reply.Rows.rows);
        setPageTick(t => t + 1);
      }
    }).catch(() => {
      inFlightPages.current.delete(pageIndex);
    });
  }, [pagedCsv, csvMeta, tab.rel, tab.root]);

  // Lazily fetch visible pages as the user scrolls a large CSV.
  useEffect(() => {
    if (!pagedCsv || !virtualItems.length) return;
    const firstPage = Math.floor(virtualItems[0].index / CSV_PAGE_SIZE);
    const lastPage = Math.floor(virtualItems[virtualItems.length - 1].index / CSV_PAGE_SIZE);
    for (let p = firstPage; p <= lastPage; p++) requestPage(p);
  }, [pagedCsv, virtualItems, requestPage, pageTick]);

  const cellAt = useCallback((row: number, col: number): SheetCell | undefined => {
    if (pagedCsv) {
      const rowData = pageCache.current.getRow(row);
      if (!rowData) return undefined;
      const val = rowData[col] ?? "";
      return val === "" ? undefined : buildCellFromRaw(val, null);
    }
    return sheet?.cells.get(cellKey(row, col));
  }, [pagedCsv, sheet, pageTick]);

  const selectedCell = cellAt(selected.row, selected.col);

  useEffect(() => {
    if (!formulaFocused) {
      setFormulaDraft(editing && editing.row === selected.row && editing.col === selected.col ? editing.value : selectedCell?.raw ?? "");
    }
  }, [selected.row, selected.col, selectedCell, editing, formulaFocused, activeIndex, pageTick]);

  useEffect(() => {
    if (editing && inlineRef.current) {
      inlineRef.current.focus();
      const len = inlineRef.current.value.length;
      inlineRef.current.setSelectionRange(len, len);
    }
  }, [editing?.row, editing?.col]);

  const focusHit = useCallback((hit: SheetSearchHit) => {
    if (!pagedCsv) setActiveIndex(hit.sheetIndex);
    setSelected({ row: hit.row, col: hit.col });
    if (pagedCsv) requestPage(Math.floor(hit.row / CSV_PAGE_SIZE));
    virtualizer.scrollToIndex(hit.row, { align: "center" });
  }, [pagedCsv, requestPage, virtualizer]);

  const runSearch = useCallback(async (query: string, cs: boolean, appendFromRow: number | null = null) => {
    const seq = ++searchSeq.current;
    setSearchError("");

    if (!query) {
      setSearchHits([]);
      setSearchIndex(0);
      setSearchHasMore(false);
      setSearchNextRow(0);
      setSearchRan(false);
      setSearching(false);
      return;
    }

    if (!pagedCsv && workbook) {
      const { hits, hasMore } = searchWorkbook(workbook, query, cs, CSV_SEARCH_LIMIT);
      setSearchHits(hits);
      setSearchHasMore(hasMore);
      setSearchIndex(0);
      setSearchRan(true);
      if (hits.length) focusHit(hits[0]);
      return;
    }

    if (pagedCsv && csvMeta && tab.rel && P.session) {
      const session = P.session;
      const root = tab.root ?? session.cwd;
      setSearching(true);
      try {
        const reply = await invoke<CsvQueryReply>("agent_csv_query", {
          machineId: session.machine_id,
          root,
          path: tab.rel,
          op: {
            Search: {
              delimiter: csvMeta.delimiter,
              query,
              start_row: appendFromRow ?? 0,
              limit: CSV_SEARCH_LIMIT,
              case_sensitive: cs,
            },
          },
        });
        if (searchSeq.current !== seq) return;
        if ("Search" in reply) {
          const nextHits: SheetSearchHit[] = reply.Search.hits.map(h => ({
            sheetIndex: 0,
            row: h.row,
            col: h.col,
            value: h.value,
          }));
          setSearchRan(true);
          setSearchHasMore(reply.Search.has_more);
          setSearchNextRow(reply.Search.next_row);
          if (appendFromRow !== null) {
            setSearchHits(prev => {
              const merged = [...prev, ...nextHits];
              if (nextHits.length) {
                setSearchIndex(prev.length);
                focusHit(nextHits[0]);
              }
              return merged;
            });
          } else {
            setSearchHits(nextHits);
            setSearchIndex(0);
            if (nextHits.length) focusHit(nextHits[0]);
          }
        }
      } catch (error) {
        if (searchSeq.current === seq) setSearchError(readError(error));
      } finally {
        if (searchSeq.current === seq) setSearching(false);
      }
    }
  }, [pagedCsv, workbook, csvMeta, tab.rel, tab.root, focusHit]);

  const stepSearch = useCallback((delta: number) => {
    if (!searchHits.length) return;
    const next = (searchIndex + delta + searchHits.length) % searchHits.length;
    setSearchIndex(next);
    focusHit(searchHits[next]);
  }, [searchHits, searchIndex, focusHit]);

  const closeSearch = useCallback(() => {
    setSearchOpen(false);
    tab.findRequest = 0;
    gridRef.current?.focus();
  }, [tab]);

  const markDirty = useCallback((nextDirty: boolean) => {
    setDirty(nextDirty);
    tab.sheet = { dirty: nextDirty, hash: tab.sheet?.hash ?? null };
    if (nextDirty && tab.note) {
      tab.note = null;
      touchTab(tab);
    }
  }, [tab]);

  const syncDirtyFlag = useCallback((wb: WorkbookData) => {
    markDirty(isEdited(wb));
  }, [markDirty]);

  const applyChanges = useCallback((targetSheetIndex: number, updates: { row: number; col: number; raw: string }[]) => {
    if (!workbook || !editable) return;
    const target = workbook.sheets[targetSheetIndex];
    if (!target || !updates.length) return;

    const deltas: CellDelta[] = [];
    for (const { row, col, raw } of updates) {
      const key = cellKey(row, col);
      const before = target.cells.get(key);
      const prevRaw = before?.raw ?? "";
      if (raw === prevRaw) continue;

      const beforeDirty = target.dirtyCells.get(key);
      const styleIndex = before?.styleIndex ?? null;
      const nextCell = buildCellFromRaw(raw, styleIndex);
      const after = nextCell.kind === "empty" && styleIndex === null ? undefined : nextCell;

      if (after) target.cells.set(key, after);
      else target.cells.delete(key);

      target.dirtyCells.set(key, raw);
      if (before?.kind === "formula" || nextCell.kind === "formula") target.formulasChanged = true;
      if (row + 1 > target.rows) target.rows = row + 1;
      if (col + 1 > target.cols) target.cols = col + 1;

      deltas.push({ row, col, before, beforeDirty, after, afterDirty: raw });
    }

    if (!deltas.length) return;
    source.undo.push({ sheetIndex: targetSheetIndex, deltas });
    if (source.undo.length > MAX_UNDO) source.undo.shift();
    source.redo.length = 0;
    syncDirtyFlag(workbook);
    setRev(r => r + 1);
  }, [source, workbook, editable, syncDirtyFlag]);

  const undoOrRedo = useCallback((direction: "undo" | "redo") => {
    if (!workbook || !editable) return;
    const from = direction === "undo" ? source.undo : source.redo;
    const to = direction === "undo" ? source.redo : source.undo;
    const entry = from.pop();
    if (!entry) return;
    const target = workbook.sheets[entry.sheetIndex];
    if (!target) return;

    for (const d of entry.deltas) {
      const key = cellKey(d.row, d.col);
      if (direction === "undo") {
        if (d.before) target.cells.set(key, d.before);
        else target.cells.delete(key);
        if (d.beforeDirty !== undefined) target.dirtyCells.set(key, d.beforeDirty);
        else target.dirtyCells.delete(key);
      } else {
        if (d.after) target.cells.set(key, d.after);
        else target.cells.delete(key);
        target.dirtyCells.set(key, d.afterDirty);
      }
    }

    to.push(entry);
    setActiveIndex(entry.sheetIndex);
    const focusCell = entry.deltas[0];
    if (focusCell) {
      setSelected({ row: focusCell.row, col: focusCell.col });
      virtualizer.scrollToIndex(focusCell.row, { align: "auto" });
    }
    setEditing(null);
    syncDirtyFlag(workbook);
    setRev(r => r + 1);
  }, [source, workbook, editable, syncDirtyFlag, virtualizer]);

  const commitInline = useCallback((override?: InlineEdit | null) => {
    const current = override !== undefined ? override : editing;
    if (!current) return;
    applyChanges(sheetIndex, [{ row: current.row, col: current.col, raw: current.value }]);
    setEditing(null);
  }, [editing, applyChanges, sheetIndex]);

  /// Takes the keys back to the grid without the field's words, which leaving it would commit.
  const cancelEdit = () => {
    cancelling.current = true;
    gridRef.current?.focus();
    cancelling.current = false;
  };

  const saveSheet = useCallback(async (overwrite = false, pendingEdit?: InlineEdit | null) => {
    const session = P.session;
    if (!session || !workbook || !tab.rel || !editable || source.saving) return;

    if (pendingEdit) {
      applyChanges(sheetIndex, [{ row: pendingEdit.row, col: pendingEdit.col, raw: pendingEdit.value }]);
      setEditing(null);
    }

    const root = tab.root ?? session.cwd;
    source.saving = true;
    noteTab(tab, `Saving ${tab.name}…`);

    try {
      if (!overwrite && tab.sheet?.hash) {
        const currentHash = await invoke<(string | null)[] | null>("agent_file_hashes", {
          machineId: session.machine_id,
          root,
          paths: [tab.rel],
        }).then(list => list?.[0] ?? null, () => null);
        if (currentHash && currentHash !== tab.sheet.hash) {
          setConflict(true);
          noteTab(tab, `${tab.name} changed since you opened it.`);
          return;
        }
      }

      let out: Uint8Array;
      if (isCsv) {
        const text = serializeCsvSheet(workbook.sheets[0], parsed.csvDelimiter, parsed.csvEol);
        out = new TextEncoder().encode(text);
        if (out.byteLength > MAX_EDITABLE_XLSX_BYTES) {
          noteTab(tab, "Saved file exceeds the 3 MB inline edit limit.");
          return;
        }
        await invoke("agent_tree_edit", {
          machineId: session.machine_id,
          root,
          action: { Write: { path: tab.rel, text } },
        });
      } else {
        out = serializeXlsx(workbook);
        if (out.byteLength > MAX_EDITABLE_XLSX_BYTES) {
          noteTab(tab, "Saved workbook exceeds the 3 MB inline edit limit.");
          return;
        }
        await invoke("agent_tree_write_bytes", {
          machineId: session.machine_id,
          root,
          path: tab.rel,
          data: bytesToBase64(out),
        });
      }

      const nextHash = await invoke<(string | null)[] | null>("agent_file_hashes", {
        machineId: session.machine_id,
        root,
        paths: [tab.rel],
      }).then(list => list?.[0] ?? null, () => null);

      const nextBuffer = new ArrayBuffer(out.byteLength);
      new Uint8Array(nextBuffer).set(out);
      tab.bytes = nextBuffer;
      tab.size = out.byteLength;
      tab.sheet = { dirty: false, hash: nextHash };
      setDirty(false);
      setConflict(false);
      noteTab(tab, `Saved ${tab.name}`);
    } catch (error) {
      noteTab(tab, readError(error));
    } finally {
      source.saving = false;
      touchTab(tab);
    }
  }, [source, workbook, tab, editable, applyChanges, sheetIndex, isCsv, parsed.csvDelimiter, parsed.csvEol]);

  const reloadSheet = useCallback(() => {
    const run = () => {
      if (tab.sheet) tab.sheet.dirty = false;
      setDirty(false);
      setConflict(false);
      setEditing(null);
      if (bytes) openSources.delete(bytes);
      setReloadSeq(n => n + 1);
      noteTab(tab, `Reloaded ${tab.name}`);
      void load(tab, true);
    };
    if (dirty && !conflict) discardSheet(tab, run);
    else run();
  }, [tab, bytes, dirty, conflict]);

  const moveSelection = useCallback((dRow: number, dCol: number) => {
    setSelected(prev => {
      const nextRow = Math.max(0, Math.min(totalRows - 1, prev.row + dRow));
      const nextCol = Math.max(0, Math.min(totalCols - 1, prev.col + dCol));
      if (nextRow !== prev.row) virtualizer.scrollToIndex(nextRow, { align: "auto" });
      return { row: nextRow, col: nextCol };
    });
  }, [totalRows, totalCols, virtualizer]);

  const onGridKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (editing || formulaFocused) return;
    const mod = primaryModifier(event);
    const modAllowShift = primaryModifier({ metaKey: event.metaKey, ctrlKey: event.ctrlKey, altKey: event.altKey, shiftKey: false });

    if (mod && event.key.toLowerCase() === "s") {
      event.preventDefault();
      event.stopPropagation();
      if (dirty) void saveSheet();
      return;
    }

    if (modAllowShift && event.key.toLowerCase() === "z") {
      event.preventDefault();
      event.stopPropagation();
      undoOrRedo(event.shiftKey ? "redo" : "undo");
      return;
    }

    if (mod && event.key.toLowerCase() === "y") {
      event.preventDefault();
      event.stopPropagation();
      undoOrRedo("redo");
      return;
    }

    if (mod && event.key.toLowerCase() === "c") {
      const value = cellAt(selected.row, selected.col)?.raw ?? "";
      void navigator.clipboard?.writeText(value).catch(() => {});
      return;
    }

    if (event.key === "ArrowUp") { event.preventDefault(); moveSelection(-1, 0); return; }
    if (event.key === "ArrowDown") { event.preventDefault(); moveSelection(1, 0); return; }
    if (event.key === "ArrowLeft") { event.preventDefault(); moveSelection(0, -1); return; }
    if (event.key === "ArrowRight") { event.preventDefault(); moveSelection(0, 1); return; }
    if (event.key === "Tab") { event.preventDefault(); moveSelection(0, event.shiftKey ? -1 : 1); return; }

    if (!editable) return;

    if (event.key === "Enter" || event.key === "F2") {
      event.preventDefault();
      const raw = cellAt(selected.row, selected.col)?.raw ?? "";
      setEditing({ row: selected.row, col: selected.col, value: raw });
      return;
    }

    if (event.key === "Backspace" || event.key === "Delete") {
      event.preventDefault();
      applyChanges(sheetIndex, [{ row: selected.row, col: selected.col, raw: "" }]);
      return;
    }

    if (event.key.length === 1 && !event.metaKey && !event.ctrlKey && !event.altKey) {
      event.preventDefault();
      setEditing({ row: selected.row, col: selected.col, value: event.key });
    }
  };

  const onGridPaste = (event: ClipboardEvent<HTMLDivElement>) => {
    if (!editable || editing || formulaFocused) return;
    const text = event.clipboardData?.getData("text/plain");
    if (!text) return;
    event.preventDefault();
    const matrix = parseTsv(text);
    const updates: { row: number; col: number; raw: string }[] = [];
    matrix.forEach((cols, rOff) => {
      cols.forEach((val, cOff) => {
        updates.push({ row: selected.row + rOff, col: selected.col + cOff, raw: val });
      });
    });
    applyChanges(sheetIndex, updates);
  };

  const addRow = () => {
    if (!sheet || !editable) return;
    const nextRow = sheet.rows;
    sheet.rows += 1;
    setSelected({ row: nextRow, col: 0 });
    setRev(r => r + 1);
    requestAnimationFrame(() => virtualizer.scrollToIndex(nextRow, { align: "end" }));
    gridRef.current?.focus();
  };

  const addCol = () => {
    if (!sheet || !editable) return;
    const nextCol = sheet.cols;
    sheet.cols += 1;
    setSelected({ row: 0, col: nextCol });
    setRev(r => r + 1);
    gridRef.current?.focus();
  };

  const rel = tab.rel ?? "";

  if (!pagedCsv && (!workbook || !sheet)) {
    return <>
      <div className="agpmsg derr">{parsed.error || "Could not open this spreadsheet."}</div>
      <div className="agpacts">
        <span className="meta mono">{tab.note ?? `${rel || tab.name} · ${fileSize(tab.size)}`}</span>
        <span className="sp" />
        {rel && <IconButton icon="mention" label="Mention" title="Mention it in the message" data-tment="1" onClick={() => addMention(mentioned(tab.root ?? P.session?.cwd ?? "", P.session?.cwd ?? "", rel))} />}
        {rel ? <IconButton icon="save" label="Download" data-tdownload="1" onClick={() => saveWorkFile(rel, text => noteTab(tab, text), tab.root ?? "")} />
          : <FileActions tab={tab} machine={machine} label="Open" />}
      </div>
    </>;
  }

  const addr = cellRef(selected.row, selected.col);
  const readOnlyNote = pagedCsv
    ? " · read-only (paged)"
    : !writable && !phone
      ? (!tab.rel ? " · read-only (outside workspace)" : parsed.lossy ? " · read-only (not UTF-8)" : " · read-only (over 3 MB)")
      : "";
  const rowCountLabel = pagedCsv ? csvMeta!.total_rows.toLocaleString() : totalRows.toLocaleString();
  const meta = `${rel || tab.name} · ${rowCountLabel}×${totalCols} · ${fileSize(tab.size)}${dirty ? " · edited" : ""}${readOnlyNote}`;
  const activeHit = searchHits[searchIndex] ?? null;

  const topPad = virtualItems.length > 0 ? virtualItems[0].start : 0;
  const bottomPad = virtualItems.length > 0
    ? Math.max(0, virtualizer.getTotalSize() - virtualItems[virtualItems.length - 1].end)
    : 0;

  return <>
    <div className="agsheet-bar">
      <span className="agsheet-addr mono" aria-label="Selected cell">{addr}</span>
      <input
        className="agsheet-fx mono"
        aria-label="Formula or cell value"
        value={formulaDraft}
        readOnly={!editable}
        placeholder={editable ? (isCsv ? "Type a value" : "Type a value or =formula") : ""}
        onFocus={() => {
          setFormulaFocused(true);
          if (editing) commitInline();
        }}
        onChange={event => setFormulaDraft(event.target.value)}
        onBlur={() => {
          setFormulaFocused(false);
          if (editable && !cancelling.current) applyChanges(sheetIndex, [{ row: selected.row, col: selected.col, raw: formulaDraft }]);
        }}
        onKeyDown={event => {
          if (event.key === "Enter") {
            event.preventDefault();
            if (editable) applyChanges(sheetIndex, [{ row: selected.row, col: selected.col, raw: formulaDraft }]);
            setFormulaFocused(false);
            gridRef.current?.focus();
          } else if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            setFormulaDraft(selectedCell?.raw ?? "");
            setFormulaFocused(false);
            cancelEdit();
          } else if (primaryModifier(event) && event.key.toLowerCase() === "s") {
            event.preventDefault();
            event.stopPropagation();
            if (editable) {
              applyChanges(sheetIndex, [{ row: selected.row, col: selected.col, raw: formulaDraft }]);
              void saveSheet();
            }
          }
        }}
      />
      <Button
        look="quiet"
        small
        className={searchOpen ? "on" : undefined}
        aria-label="Search cells"
        title="Search cells (Cmd/Ctrl+F)"
        onClick={() => {
          if (searchOpen) closeSearch();
          else {
            setSearchOpen(true);
            requestAnimationFrame(() => searchInputRef.current?.focus());
          }
        }}
      >
        <Icon name="find" size={13} />
      </Button>
      {writable && <>
        <Button look="quiet" small onClick={addRow} title="Add a row at the bottom">+ Row</Button>
        <Button look="quiet" small onClick={addCol} title="Add a column on the right">+ Col</Button>
      </>}
    </div>

    {searchOpen && (
      <div className="agsheet-find" role="search" aria-label="Search spreadsheet">
        <input
          ref={searchInputRef}
          className="agsheet-fx mono"
          aria-label="Search cells"
          placeholder={pagedCsv ? "Search on disk (Enter)…" : "Search cells…"}
          value={searchQuery}
          onChange={event => {
            const next = event.target.value;
            setSearchQuery(next);
            if (!pagedCsv) void runSearch(next, caseSensitive);
            else {
              setSearchRan(false);
              setSearchError("");
              if (!next) void runSearch("", caseSensitive);
            }
          }}
          onKeyDown={event => {
            if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              closeSearch();
            } else if (event.key === "Enter") {
              event.preventDefault();
              if (pagedCsv && !searchRan) {
                void runSearch(searchQuery, caseSensitive);
              } else if (searchHits.length) {
                stepSearch(event.shiftKey ? -1 : 1);
              } else {
                void runSearch(searchQuery, caseSensitive);
              }
            }
          }}
        />
        <ChipToggle
          label="Aa"
          selected={caseSensitive}
          onToggle={() => {
            const next = !caseSensitive;
            setCaseSensitive(next);
            if (searchQuery && (!pagedCsv || searchRan)) void runSearch(searchQuery, next);
          }}
        />
        {pagedCsv && (
          <Button look="quiet" small disabled={searching || !searchQuery} onClick={() => void runSearch(searchQuery, caseSensitive)}>
            {searching ? "Searching…" : "Find"}
          </Button>
        )}
        <span className="agsheet-count mono" aria-live="polite">
          {searchError
            ? searchError
            : searching
              ? "Scanning…"
              : searchHits.length > 0
                ? `${searchIndex + 1} / ${searchHits.length}${searchHasMore ? "+" : ""}`
                : searchRan && searchQuery
                  ? "0 matches"
                  : ""}
        </span>
        <IconButton icon="caretUp" label="Prev" look="quiet" small disabled={!searchHits.length} onClick={() => stepSearch(-1)} title="Previous match (Shift+Enter)" />
        <IconButton icon="caretDown" label="Next" look="quiet" small disabled={!searchHits.length} onClick={() => stepSearch(1)} title="Next match (Enter)" />
        {pagedCsv && searchHasMore && (
          <Button look="quiet" small disabled={searching} onClick={() => void runSearch(searchQuery, caseSensitive, searchNextRow)}>More</Button>
        )}
        <Button look="quiet" small aria-label="Close search" onClick={closeSearch}>
          <Icon name="close" size={12} />
        </Button>
      </div>
    )}

    <div
      ref={gridRef}
      className="agsheet"
      tabIndex={0}
      role="grid"
      aria-label={`${tab.name}: ${pagedCsv ? tab.name : sheet!.name}`}
      onKeyDown={onGridKeyDown}
      onPaste={onGridPaste}
    >
      <table className="agsheet-tbl">
        <thead>
          <tr>
            <th className="agsheet-corner" scope="col" aria-label="Row" />
            {Array.from({ length: totalCols }, (_, col) => (
              <th
                key={col}
                scope="col"
                className={selected.col === col ? "on" : undefined}
                style={sheet?.colWidths.has(col) ? { minWidth: `${sheet.colWidths.get(col)}px` } : undefined}
              >
                {colToLetters(col)}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {topPad > 0 && (
            <tr className="agsheet-pad" aria-hidden="true">
              <td colSpan={totalCols + 1} style={{ height: `${topPad}px` }} />
            </tr>
          )}
          {virtualItems.map(vRow => {
            const row = vRow.index;
            const cachedRow = pagedCsv ? pageCache.current.getRow(row) : null;
            const rowLoading = pagedCsv && cachedRow === null;

            return (
              <tr key={row}>
                <th scope="row" className={selected.row === row ? "on" : undefined}>{row + 1}</th>
                {Array.from({ length: totalCols }, (_, col) => {
                  const cell = pagedCsv
                    ? (cachedRow && cachedRow[col] ? buildCellFromRaw(cachedRow[col], null) : undefined)
                    : sheet!.cells.get(cellKey(row, col));
                  const isSel = selected.row === row && selected.col === col;
                  const isEdit = editing !== null && editing.row === row && editing.col === col;
                  const isDirty = !pagedCsv && sheet!.dirtyCells.has(cellKey(row, col));
                  const isHit = activeHit !== null
                    && activeHit.row === row
                    && activeHit.col === col
                    && (pagedCsv || activeHit.sheetIndex === sheetIndex);
                  const numeric = cell?.kind === "number" || cell?.kind === "date";
                  const classes = [
                    isSel && "sel",
                    isEdit && "ed",
                    isDirty && "mod",
                    isHit && "hit",
                    rowLoading && "loading",
                    numeric && "num",
                    cell?.kind === "error" && "err",
                    cell?.kind === "formula" && "fx",
                  ].filter(Boolean).join(" ") || undefined;

                  return (
                    <td
                      key={col}
                      className={classes}
                      data-cell={cellRef(row, col)}
                      onClick={() => {
                        if (editing && (editing.row !== row || editing.col !== col)) commitInline();
                        setSelected({ row, col });
                        if (!isEdit) gridRef.current?.focus();
                      }}
                      onDoubleClick={() => {
                        if (!editable) return;
                        setSelected({ row, col });
                        setEditing({ row, col, value: cell?.raw ?? "" });
                      }}
                    >
                      {isEdit ? (
                        <input
                          ref={inlineRef}
                          className="agsheet-in"
                          aria-label={`Edit ${cellRef(row, col)}`}
                          value={editing.value}
                          onChange={event => {
                            const value = event.target.value;
                            setEditing({ row, col, value });
                            setFormulaDraft(value);
                          }}
                          onBlur={() => { if (!cancelling.current) commitInline(); }}
                          onKeyDown={event => {
                            if (event.key === "Enter") {
                              event.preventDefault();
                              event.stopPropagation();
                              commitInline();
                              moveSelection(1, 0);
                              gridRef.current?.focus();
                            } else if (event.key === "Tab") {
                              event.preventDefault();
                              event.stopPropagation();
                              commitInline();
                              moveSelection(0, event.shiftKey ? -1 : 1);
                              gridRef.current?.focus();
                            } else if (event.key === "Escape") {
                              event.preventDefault();
                              event.stopPropagation();
                              setEditing(null);
                              cancelEdit();
                            } else if (primaryModifier(event) && event.key.toLowerCase() === "s") {
                              event.preventDefault();
                              event.stopPropagation();
                              void saveSheet(false, editing);
                            }
                          }}
                        />
                      ) : (
                        <span title={cell?.kind === "formula" ? cell.raw : undefined}>
                          {rowLoading && col === 0 ? "…" : (cell?.display ?? "")}
                        </span>
                      )}
                    </td>
                  );
                })}
              </tr>
            );
          })}
          {bottomPad > 0 && (
            <tr className="agsheet-pad" aria-hidden="true">
              <td colSpan={totalCols + 1} style={{ height: `${bottomPad}px` }} />
            </tr>
          )}
        </tbody>
      </table>
    </div>

    {!pagedCsv && workbook && workbook.sheets.length > 1 && (
      <div className="agsheet-tabs" role="tablist" aria-label="Sheets">
        {workbook.sheets.map((s, idx) => (
          <button
            key={`${idx}:${s.name}`}
            type="button"
            role="tab"
            aria-selected={idx === sheetIndex}
            className={`agsheet-tab${idx === sheetIndex ? " on" : ""}${s.dirtyCells.size > 0 ? " dirty" : ""}`}
            onClick={() => {
              if (editing) commitInline();
              setActiveIndex(idx);
              setSelected({ row: 0, col: 0 });
            }}
          >
            {s.name}
          </button>
        ))}
      </div>
    )}

    <div className="agpacts">
      <span className="meta mono" title={rel || tab.name}>{tab.note ?? meta}</span>
      <span className="sp" />
      {writable && (conflict ? <>
        <Button data-sreload="1" disabled={saving} onClick={reloadSheet}>Reload</Button>
        <Button data-soverwrite="1" look="primary" disabled={saving} onClick={() => void saveSheet(true)}>Overwrite</Button>
      </> : <>
        {dirty && <Button data-sdiscard="1" disabled={saving} onClick={reloadSheet}>Discard</Button>}
        <Button data-ssave="1" look="primary" disabled={saving || !dirty} onClick={() => void saveSheet(false)}>Save</Button>
      </>)}
      {rel && <IconButton icon="mention" label="Mention" title="Mention it in the message" data-tment="1" onClick={() => addMention(mentioned(tab.root ?? P.session?.cwd ?? "", P.session?.cwd ?? "", rel))} />}
      {rel ? <>
        {tab.path && machine && nativeFiles() && <IconButton icon="openWindow" label="Open" title="Open in its app" data-mopen="1" onClick={() => void invoke("agent_file_open", { machineId: machine, path: tab.path, session: P.session?.id ?? null }).catch(error => noteTab(tab, readError(error)))} />}
        <IconButton icon="save" label="Download" data-tdownload="1" onClick={() => saveWorkFile(rel, text => noteTab(tab, text), tab.root ?? "")} />
      </> : <FileActions tab={tab} machine={machine} label="Open" />}
    </div>
  </>;
}
