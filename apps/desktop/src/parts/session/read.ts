// Reading a tab's file from the session's machine, a part at a time, and
// starting a terminal tab.
import { viewKey } from "../../stores/agentpane/view-memory.ts";
import { bindTermSession, dropTerm, followTerm, forgetTerm, killTerm, openTerm } from "./terminal.ts";
import { openTabs } from "./media-layout.ts";
import { rememberPane, rememberTerminal } from "./pane-memory.ts";
import { type TreeText, type MediaTab, P, newFileEdit, redraw, refollow } from "../../stores/agentpane/pane-state.ts";
import { closeTab, leavePane, touchTab } from "./pane-tabs.ts";
import { onPhone } from "../../ui/platform.ts";
import { isCsvPath, resolvePath } from "../../stores/agentpane/media-state.ts";
import { CSV_PAGE_SIZE, type CsvQueryReply } from "../../stores/agentpane/csv-state.ts";
import { MAX_EDITABLE_XLSX_BYTES } from "../../stores/agentpane/xlsx-state.ts";
import { invoke, listen } from "../../ui/tauri.ts";
import { paneShown } from "../../ui/active.ts";
import { RETRY_MS } from "../../stores/agents/reconnect-state.ts";
import { errorText, fileError, isMissing, readError, readFile, readWorkBytes, tooOld } from "../../stores/agentpane/read-file.ts";

/// Reads the start of a text tab's file.
export async function loadText(t: MediaTab) {
  const s = P.session;
  if (!s || !t.rel) return;

  try {
    t.text = await invoke<TreeText>("agent_tree_text", { machineId: s.machine_id, root: t.root ?? s.cwd, path: t.rel });
    t.size = t.text.size;
    t.tries = 0;
  } catch (e) {
    if (isMissing(errorText(e)) && lookElsewhere(t)) return loadText(t);
    t.error = fileError(e, t.rel);
    readLater(t, e);
  }

  if (openTabs().includes(t)) {
    if (t.editAt && t.text) {
      const at = t.editAt;
      t.editAt = null;
      if (t.text.editable && !onPhone() && !t.edit) t.edit = newFileEdit(t.text.text, at);
    }
    touchTab(t);
    if (t.previewQueued && t.text) {
      t.previewQueued = false;
      if (!t.text.binary) void togglePreview(t);
    }
  }
}

/// Reads `t` again every `RETRY_MS` while its read fails with an error that
/// may pass, as over a link that dropped, and the pane shows. A reconnect
/// reads it at once.
function readLater(t: MediaTab, e: unknown) {
  const text = errorText(e);
  if (isMissing(text) || tooOld(text)) return;
  t.tries = (t.tries ?? 0) + 1;
  readSoon(t);
}

function readSoon(t: MediaTab) {
  clearTimeout(t.retry);
  t.retry = setTimeout(() => { if (paneShown()) readAgain(t); else readSoon(t); }, RETRY_MS);
}

function readAgain(t: MediaTab) {
  clearTimeout(t.retry);
  if (!openTabs().includes(t) || !t.error || !t.tries) return;
  Object.assign(t, { error: "", started: Date.now(), done: 0 });
  touchTab(t);
  if (t.kind === "text") void loadText(t);
  else void load(t);
}

listen("reconnected", () => {
  for (const t of openTabs()) if (t.error && t.tries) readAgain(t);
});

/// Points `t` at the next place the file may be; false when there is
/// nowhere else to look.
function lookElsewhere(t: MediaTab) {
  const there = t.elsewhere?.shift();
  if (!there) return false;

  if (t.kind === "text" || (t.kind === "sheet" && t.rel)) {
    t.root = there.root;
    t.rel = there.rel;
    if (t.kind === "sheet") t.path = resolvePath(there.root, there.rel);
  } else {
    t.path = resolvePath(there.root, there.rel);
  }

  refollow();
  return true;
}

/// Starts a terminal tab's shell; when it exits the tab goes.
export async function startTerminal(t: MediaTab) {
  const session = P.session;
  const key = session ? viewKey(session.machine_id, session.id) : null;
  const hooks = {
    onEnd: () => {
      if (t.term) forgetTerm(t.term);
      t.term = undefined;
      if (openTabs().includes(t)) closeTab(t.id);
    },
    onLink: () => drawTermStatus(t),
    onEscape: leavePane,
  };

  try {
    // One that runs already is followed; a new one starts where the tab was opened.
    const term = await (t.existing ? followTerm(t.existing, hooks) : openTerm({ ...t.at!, name: t.name }, hooks));

    const active = P.session;
    const activeId = active && active.id && !active.id.startsWith("start:") ? active.id : null;
    if (!t.existing && active && activeId && openTabs().includes(t) && term.row.session_id !== activeId) {
      term.row = { ...term.row, session_id: activeId };
      void bindTermSession(term.row.id, activeId).catch(e => console.warn("binding terminal to session:", e));
    }

    const saveKey = active && openTabs().includes(t) ? viewKey(active.machine_id, active.id) : key;
    if (saveKey) rememberTerminal(saveKey, t, term.row);

    if (!openTabs().includes(t)) {
      // Only an explicit tab close stops a shell that was still starting.
      if (t.closed) {
        dropTerm(term);
        return killTerm(term).catch(e => console.warn("stopping a terminal whose tab closed:", e));
      }

      return dropTerm(term);
    }

    if (openTabs().some(other => other !== t && (other.term?.row.id === term.row.id || other.existing?.id === term.row.id))) {
      dropTerm(term);
      closeTab(t.id);
      return;
    }

    t.term = term;
  } catch (e) {
    if (!openTabs().includes(t)) return;
    t.error = readError(e);
  }

  // Its screen fits the view and takes the keys the pane has.
  touchTab(t);
  redraw();
}

/// A terminal tab's footer says how its terminal stands again, in place of a note.
function drawTermStatus(t: MediaTab) {
  t.note = null;
  touchTab(t);
}

/// Reads a media tab's file. `again` reads it after it changed: what the tab
/// shows stays until the new bytes are here, and stays when they cannot be read.
export async function load(t: MediaTab, again = false) {
  const s = P.session;
  if (!s || (!t.path && !(t.kind === "sheet" && t.rel))) return;
  if (!again) t.started = Date.now();

  try {
    const progress = (done: number, size: number) => {
      if (again) return;
      t.done = done;
      t.size = size;
      touchTab(t);
    };
    const root = t.root ?? s.cwd;
    const isCsv = t.kind === "sheet" && isCsvPath(t.rel ?? t.path ?? t.name);

    if (isCsv && t.rel) {
      try {
        const reply = await invoke<CsvQueryReply>("agent_csv_query", {
          machineId: s.machine_id,
          root,
          path: t.rel,
          op: { Meta: { delimiter: null, preview_rows: CSV_PAGE_SIZE } },
        });
        if (!openTabs().includes(t)) return;
        if ("Meta" in reply) {
          const meta = reply.Meta;
          t.size = meta.size;
          t.tries = 0;
          if (!meta.editable) {
            // Large CSV (> 3 MB): keep on disk, never pull full bytes into webview RAM.
            t.bytes = undefined;
            t.csvMeta = meta;
            t.url = null;
            t.sheet = { dirty: false, hash: null };
            touchTab(t);
            return;
          }
          // Small CSV (<= 3 MB): read full UTF-8 bytes so every row is editable in memory.
          const { bytes } = await readWorkBytes(s.machine_id, root, t.rel, progress);
          if (!openTabs().includes(t)) return;
          t.csvMeta = null;
          t.bytes = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
          t.url = null;
          const hash = await invoke<(string | null)[] | null>("agent_file_hashes", { machineId: s.machine_id, root, paths: [t.rel] })
            .then(list => list?.[0] ?? null, () => null);
          if (openTabs().includes(t)) t.sheet = { dirty: false, hash };
          touchTab(t);
          return;
        }
      } catch (e) {
        if (!openTabs().includes(t)) return;
        if (isMissing(errorText(e)) && lookElsewhere(t)) return load(t);
        if (!tooOld(errorText(e))) throw e;
        // Older node without `Csv` RPC: fall through to `readWorkBytes` for small files.
      }
    }

    const { bytes, mime } = t.kind === "sheet" && t.rel
      ? await readWorkBytes(s.machine_id, root, t.rel, progress)
      : await readFile(s.machine_id, t.path!, s.id, progress);
    if (!openTabs().includes(t)) return;
    if (isCsv && bytes.byteLength > MAX_EDITABLE_XLSX_BYTES) {
      throw new Error("This CSV is over 3 MB. Update beep-node on this machine for lazy viewing.");
    }
    if (again) replacing(t);
    const was = t.url;
    t.size = bytes.length;
    t.csvMeta = null;
    t.bytes = t.kind === "model" || t.kind === "pdf" || t.kind === "sheet"
      ? bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength)
      : undefined;
    t.url = t.kind === "pdf" || t.kind === "sheet" ? null : URL.createObjectURL(new Blob([bytes as BlobPart], { type: mime || "application/octet-stream" }));
    if (was?.startsWith("blob:")) URL.revokeObjectURL(was);
    t.tries = 0;

    if (t.kind === "sheet" && t.rel) {
      const hash = await invoke<(string | null)[] | null>("agent_file_hashes", { machineId: s.machine_id, root, paths: [t.rel] })
        .then(list => list?.[0] ?? null, () => null);
      if (openTabs().includes(t)) {
        t.sheet = { dirty: false, hash };
      }
    }
  } catch (e) {
    if (!openTabs().includes(t) || again) return;
    if (isMissing(errorText(e)) && lookElsewhere(t)) return load(t);
    t.error = fileError(e, t.path ?? t.rel ?? t.name);
    readLater(t, e);
  }

  // Drawn again now its bytes are here.
  touchTab(t);
}

/// Before a tab takes its file's new bytes: a player goes on from where it
/// stands, playing if it played, and a model is drawn again from them.
function replacing(t: MediaTab) {
  const player = t.player;

  if (player) {
    t.playerAt = player.currentTime;
    if (!player.paused) player.addEventListener("loadedmetadata", () => void player.play().catch(() => {}), { once: true });
  }

  t.model?.dispose();
  t.model = null;
}

/// Shows an HTML or Markdown file's preview in its tab, reading it the first time, or its source again.
export async function togglePreview(tab: MediaTab) {
  const session = P.session;
  if (!session || !tab.rel) return;
  const preview = tab.preview ??= { active: false, loading: false, src: "", html: "", error: "" };
  tab.findRequest = 0;
  preview.active = !preview.active;
  rememberPane();
  if (!preview.active || preview.src || preview.html || preview.loading) { touchTab(tab); return; }
  preview.loading = true; preview.error = ""; touchTab(tab);

  try {
    Object.assign(preview, await readPreview(session, tab.root ?? session.cwd, tab.rel));
  } catch (error) {
    preview.error = fileError(error, tab.rel);
  } finally {
    preview.loading = false; touchTab(tab);
  }
}

/// Reads a tab's preview again after its file or one beside it changed,
/// keeping the one shown until the new one is read. One not shown is read
/// when it next shows.
export async function refreshPreview(tab: MediaTab) {
  const session = P.session, preview = tab.preview;
  if (!session || !tab.rel || !preview) return true;

  if (!preview.active) {
    Object.assign(preview, { src: "", html: "" });
    return true;
  }

  try {
    Object.assign(preview, await readPreview(session, tab.root ?? session.cwd, tab.rel), { error: "" });
    touchTab(tab);
    return true;
  } catch {
    // Keep the old stamp so the next check retries the preview.
    return false;
  }
}

/// An HTML file's page URL, fresh at each read, or a Markdown file's HTML.
async function readPreview(session: { machine_id: string }, root: string, path: string) {
  const result = await invoke<{ kind: string; src?: string; html?: string }>("agent_artifact", { machineId: session.machine_id, root, path, preview: true });
  if (result.kind === "html" && result.src) return { src: result.src, html: "" };
  if (result.kind === "md" && result.html !== undefined) return { src: "", html: result.html };
  throw new Error("This file cannot be previewed.");
}
