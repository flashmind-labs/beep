// Editable spreadsheet viewer for .xlsx tabs; loaded in its own chunk on first use.
import { useCallback, useEffect, useMemo, useRef, useState, type ClipboardEvent, type KeyboardEvent } from "react";
import { addMention } from "../../stores/agents/mentions.ts";
import { bytesToBase64 } from "../../stores/agentpane/media-state.ts";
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
  type SheetData,
  type SheetUndoEntry,
  type WorkbookData,
} from "../../stores/agentpane/xlsx-state.ts";
import { Button } from "../../ui/kit.tsx";
import { onPhone, primaryModifier } from "../../ui/platform.ts";
import { invoke } from "../../ui/tauri.ts";
import { FileActions } from "./media-view.tsx";
import { fileSize } from "./media.tsx";
import { discardSheet, noteTab, touchTab } from "./pane-tabs.ts";
import { load } from "./read.ts";

const MAX_UNDO = 100;

interface CellPos { row: number; col: number }
interface InlineEdit extends CellPos { value: string }

function parseResult(bytes: ArrayBuffer): { workbook: WorkbookData | null; error: string } {
  if (bytes.byteLength > MAX_VIEWABLE_XLSX_BYTES) {
    return { workbook: null, error: `This workbook is ${fileSize(bytes.byteLength)}, over the 20 MB preview limit. Open or save it instead.` };
  }
  try {
    return { workbook: parseXlsx(new Uint8Array(bytes)), error: "" };
  } catch (error) {
    return { workbook: null, error: error instanceof Error ? error.message : String(error) };
  }
}

export default function SheetView({ tab, bytes, machine }: { tab: MediaTab; bytes: ArrayBuffer; machine: string | null }) {
  const [reloadSeq, setReloadSeq] = useState(0);
  const parsed = useMemo(() => parseResult(bytes), [bytes, reloadSeq]);
  const workbook = parsed.workbook;
  const [activeIndex, setActiveIndex] = useState(0);
  const [selected, setSelected] = useState<CellPos>({ row: 0, col: 0 });
  const [editing, setEditing] = useState<InlineEdit | null>(null);
  const [formulaDraft, setFormulaDraft] = useState("");
  const [formulaFocused, setFormulaFocused] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [saving, setSaving] = useState(false);
  const [conflict, setConflict] = useState(false);
  const [, setRev] = useState(0);
  const undoStack = useRef<SheetUndoEntry[]>([]);
  const redoStack = useRef<SheetUndoEntry[]>([]);
  const gridRef = useRef<HTMLDivElement>(null);
  const inlineRef = useRef<HTMLInputElement>(null);

  const phone = onPhone();
  const editable = !!tab.rel && !phone && bytes.byteLength <= MAX_EDITABLE_XLSX_BYTES;
  const sheetIndex = workbook ? Math.min(activeIndex, workbook.sheets.length - 1) : 0;
  const sheet: SheetData | null = workbook ? workbook.sheets[sheetIndex] ?? null : null;

  // Reset edit session state whenever the backing bytes are freshly loaded or reloaded.
  useEffect(() => {
    undoStack.current = [];
    redoStack.current = [];
    setEditing(null);
    setDirty(false);
    setConflict(false);
    if (tab.sheet) tab.sheet.dirty = false;
  }, [bytes, reloadSeq, tab]);

  // Keep formula bar synced with the currently selected cell.
  const selectedCell = sheet?.cells.get(cellKey(selected.row, selected.col));
  useEffect(() => {
    if (!formulaFocused) {
      setFormulaDraft(editing && editing.row === selected.row && editing.col === selected.col ? editing.value : selectedCell?.raw ?? "");
    }
  }, [selected.row, selected.col, selectedCell, editing, formulaFocused, activeIndex]);

  useEffect(() => {
    if (editing && inlineRef.current) {
      inlineRef.current.focus();
      const len = inlineRef.current.value.length;
      inlineRef.current.setSelectionRange(len, len);
    }
  }, [editing?.row, editing?.col]);

  const markDirty = useCallback((nextDirty: boolean) => {
    setDirty(nextDirty);
    tab.sheet = { dirty: nextDirty, hash: tab.sheet?.hash ?? null };
    if (nextDirty && tab.note) {
      tab.note = null;
      touchTab(tab);
    }
  }, [tab]);

  const syncDirtyFlag = useCallback((wb: WorkbookData) => {
    const anyDirty = wb.sheets.some(s => s.dirtyCells.size > 0);
    markDirty(anyDirty);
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
    undoStack.current.push({ sheetIndex: targetSheetIndex, deltas });
    if (undoStack.current.length > MAX_UNDO) undoStack.current.shift();
    redoStack.current = [];
    syncDirtyFlag(workbook);
    setRev(r => r + 1);
  }, [workbook, editable, syncDirtyFlag]);

  const undoOrRedo = useCallback((direction: "undo" | "redo") => {
    if (!workbook || !editable) return;
    const from = direction === "undo" ? undoStack.current : redoStack.current;
    const to = direction === "undo" ? redoStack.current : undoStack.current;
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
    if (focusCell) setSelected({ row: focusCell.row, col: focusCell.col });
    setEditing(null);
    syncDirtyFlag(workbook);
    setRev(r => r + 1);
  }, [workbook, editable, syncDirtyFlag]);

  const commitInline = useCallback((override?: InlineEdit | null) => {
    const current = override !== undefined ? override : editing;
    if (!current) return;
    applyChanges(sheetIndex, [{ row: current.row, col: current.col, raw: current.value }]);
    setEditing(null);
  }, [editing, applyChanges, sheetIndex]);

  const saveSheet = useCallback(async (overwrite = false, pendingEdit?: InlineEdit | null) => {
    const session = P.session;
    if (!session || !workbook || !tab.rel || !editable || saving) return;

    if (pendingEdit) {
      applyChanges(sheetIndex, [{ row: pendingEdit.row, col: pendingEdit.col, raw: pendingEdit.value }]);
      setEditing(null);
    }

    const root = tab.root ?? session.cwd;
    setSaving(true);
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

      const out = serializeXlsx(workbook);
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
      undoStack.current = [];
      redoStack.current = [];
      noteTab(tab, `Saved ${tab.name}`);
    } catch (error) {
      noteTab(tab, readError(error));
    } finally {
      setSaving(false);
      touchTab(tab);
    }
  }, [workbook, tab, editable, saving, applyChanges, sheetIndex]);

  const reloadSheet = useCallback(() => {
    const run = () => {
      if (tab.sheet) tab.sheet.dirty = false;
      setDirty(false);
      setConflict(false);
      setEditing(null);
      setReloadSeq(n => n + 1);
      noteTab(tab, `Reloaded ${tab.name}`);
      void load(tab, true);
    };
    if (dirty && !conflict) discardSheet(tab, run);
    else run();
  }, [tab, dirty, conflict]);

  const moveSelection = useCallback((dRow: number, dCol: number) => {
    if (!sheet) return;
    setSelected(prev => ({
      row: Math.max(0, Math.min(sheet.rows - 1, prev.row + dRow)),
      col: Math.max(0, Math.min(sheet.cols - 1, prev.col + dCol)),
    }));
  }, [sheet]);

  const onGridKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (!sheet || editing || formulaFocused) return;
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
      const value = sheet.cells.get(cellKey(selected.row, selected.col))?.raw ?? "";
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
      const raw = sheet.cells.get(cellKey(selected.row, selected.col))?.raw ?? "";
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

  if (!workbook || !sheet) {
    return <>
      <div className="agpmsg derr">{parsed.error || "Could not open this spreadsheet."}</div>
      <div className="agpacts">
        <span className="meta mono">{tab.note ?? `${tab.rel ?? tab.name} · ${fileSize(tab.size)}`}</span>
        <span className="sp" />
        {tab.rel && <Button data-tment="1" onClick={() => addMention(mentioned(tab.root ?? P.session?.cwd ?? "", P.session?.cwd ?? "", tab.rel!))}>Mention</Button>}
        {tab.rel && <Button data-tdownload="1" onClick={() => saveWorkFile(tab.rel!, text => noteTab(tab, text), tab.root ?? "")}>Download</Button>}
        {!tab.rel && <FileActions tab={tab} machine={machine} label="Open" />}
      </div>
    </>;
  }

  const addr = cellRef(selected.row, selected.col);
  const rel = tab.rel ?? "";
  const readOnlyNote = !editable && !phone
    ? (!tab.rel ? " · read-only (outside workspace)" : " · read-only (over 3 MB)")
    : "";
  const meta = `${rel || tab.name} · ${sheet.rows}×${sheet.cols} · ${fileSize(tab.size)}${dirty ? " · edited" : ""}${readOnlyNote}`;

  return <>
    <div className="agsheet-bar">
      <span className="agsheet-addr mono" aria-label="Selected cell">{addr}</span>
      <input
        className="agsheet-fx mono"
        aria-label="Formula or cell value"
        value={formulaDraft}
        readOnly={!editable}
        placeholder={editable ? "Type a value or =formula" : ""}
        onFocus={() => {
          setFormulaFocused(true);
          if (editing) commitInline();
        }}
        onChange={event => setFormulaDraft(event.target.value)}
        onBlur={() => {
          setFormulaFocused(false);
          if (editable) applyChanges(sheetIndex, [{ row: selected.row, col: selected.col, raw: formulaDraft }]);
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
            gridRef.current?.focus();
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
      {editable && <>
        <Button look="quiet" small onClick={addRow} title="Add a row at the bottom">+ Row</Button>
        <Button look="quiet" small onClick={addCol} title="Add a column on the right">+ Col</Button>
      </>}
    </div>

    <div
      ref={gridRef}
      className="agsheet"
      tabIndex={0}
      role="grid"
      aria-label={`${tab.name}: ${sheet.name}`}
      onKeyDown={onGridKeyDown}
      onPaste={onGridPaste}
    >
      <table className="agsheet-tbl">
        <thead>
          <tr>
            <th className="agsheet-corner" scope="col" aria-label="Row" />
            {Array.from({ length: sheet.cols }, (_, col) => (
              <th
                key={col}
                scope="col"
                className={selected.col === col ? "on" : undefined}
                style={sheet.colWidths.has(col) ? { minWidth: `${sheet.colWidths.get(col)}px` } : undefined}
              >
                {colToLetters(col)}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {Array.from({ length: sheet.rows }, (_, row) => (
            <tr key={row}>
              <th scope="row" className={selected.row === row ? "on" : undefined}>{row + 1}</th>
              {Array.from({ length: sheet.cols }, (_, col) => {
                const cell = sheet.cells.get(cellKey(row, col));
                const isSel = selected.row === row && selected.col === col;
                const isEdit = editing !== null && editing.row === row && editing.col === col;
                const isDirty = sheet.dirtyCells.has(cellKey(row, col));
                const numeric = cell?.kind === "number" || cell?.kind === "date";
                const classes = [
                  isSel && "sel",
                  isEdit && "ed",
                  isDirty && "mod",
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
                        onBlur={() => commitInline()}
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
                            gridRef.current?.focus();
                          } else if (primaryModifier(event) && event.key.toLowerCase() === "s") {
                            event.preventDefault();
                            event.stopPropagation();
                            void saveSheet(false, editing);
                          }
                        }}
                      />
                    ) : (
                      <span title={cell?.kind === "formula" ? cell.raw : undefined}>{cell?.display ?? ""}</span>
                    )}
                  </td>
                );
              })}
            </tr>
          ))}
        </tbody>
      </table>
    </div>

    {workbook.sheets.length > 1 && (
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
      {editable && (conflict ? <>
        <Button data-sreload="1" onClick={reloadSheet}>Reload</Button>
        <Button data-soverwrite="1" look="primary" disabled={saving} onClick={() => void saveSheet(true)}>Overwrite</Button>
      </> : <>
        {dirty && <Button data-sdiscard="1" onClick={reloadSheet}>Discard</Button>}
        <Button data-ssave="1" look="primary" disabled={saving || !dirty} onClick={() => void saveSheet(false)}>Save</Button>
      </>)}
      {rel && <Button data-tment="1" onClick={() => addMention(mentioned(tab.root ?? P.session?.cwd ?? "", P.session?.cwd ?? "", rel))}>Mention</Button>}
      {rel ? <>
        {tab.path && machine && <Button data-mopen="1" onClick={() => void invoke("agent_file_open", { machineId: machine, path: tab.path, session: P.session?.id ?? null }).catch(error => noteTab(tab, readError(error)))}>Open</Button>}
        <Button data-tdownload="1" onClick={() => saveWorkFile(rel, text => noteTab(tab, text), tab.root ?? "")}>Download</Button>
      </> : <FileActions tab={tab} machine={machine} label="Open" />}
    </div>
  </>;
}
