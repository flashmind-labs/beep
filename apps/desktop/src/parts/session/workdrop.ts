// Paths mentioned in a coding agent session's next message, and files dropped
// or pasted on the session: they upload at once into its host's temporary
// cache, and the next message mentions them by absolute path.

import { attachPreview, staysInline } from "./images.tsx";
import { stillImages } from "./upload-reveal.ts";
import { ERROR_SHOWN_MS, MAX_ATTACH_BYTES, MN, currentMentions, endReveal, followUpload, startReveal, mentionImages, redrawUploads, unfollowUpload, uploadProgressed, type MentionState, type Upload, type UploadBatch, type UploadProgress } from "../../stores/agents/mentions.ts";
import { joinPath, uploadParts } from "../../stores/agentpane/files-state.ts";
import { fileBase64, type PastedFiles } from "../../stores/chat/pics.ts";
import { reloadFolder } from "./files.ts";
import { paneSession } from "../../stores/agentpane/pane-state.ts";
import { mentioned } from "../../stores/agentpane/worktree-state.ts";
import { invoke, listen } from "../../ui/tauri.ts";
import { reason } from "../../ui/format.ts";

void listen<UploadProgress>("agent-upload-progress", event => uploadProgressed(event.payload));

export function answerUpload(choice: "there" | "default" | "cancel") {
  const ask = MN.ask;
  MN.ask = null;
  MN.redraw();
  if (ask && choice !== "cancel") void uploadDropped(ask.files, choice === "there" ? ask.folder : null, ask.root);
}

/// Files dropped or pasted on the session: uploaded to the session's cache
/// for the next message, which waits for them, or into `folder` when that is chosen.
export async function uploadDropped(files: PastedFiles, folder: string | null = null, root = paneSession()?.cwd ?? "", preview = false) {
  const state = currentMentions(), session = paneSession();
  const pending = state.pending;
  const batch: UploadBatch = { local: folder === null, paths: [], images: [], ready: Promise.resolve(), failed: "", size: 0, done: 0 };
  pending.add(batch);
  const attach = (dropped: File[]) => {
    batch.size = dropped.reduce((n, f) => n + f.size, 0);
    return folder === null ? attachFiles(dropped, preview, batch, state, session) : uploadFiles(dropped, folder, root, batch, state, session);
  };
  const work = Array.isArray(files) ? attach(files) : files.then(attach);
  batch.ready = work.then(() => {});

  try { await work; }
  finally {
    pending.delete(batch);
    redrawUploads(state);
  }
}

/// Attaches `files` to the next message. A picture that goes inline as it is
/// crosses the link once, in the message; the others upload now.
async function attachFiles(files: File[], preview: boolean, batch: UploadBatch, state: MentionState, session: ReturnType<typeof paneSession>) {
  state.error = "";

  for (const f of files) {
    const start = batch.done;
    // A picture lands pixel by pixel above the field while it attaches. With Reduce Motion only
    // an upload shows its tile, for its progress.
    const inline = preview && staysInline(f);
    const reveal = f.type.startsWith("image/") && !(inline && stillImages()) ? startReveal(state, f) : null;

    try {
      state.reading++;
      if (inline) {
        const added = await attachPreview(mentionImages(state), f, null);
        if (added) { batch.images.push(added); continue; }
      }

      if (!session) { endReveal(state, reveal); continue; }

      if (f.size > MAX_ATTACH_BYTES) {
        // Not attached: the app refuses it too, and it would only cross the window as one text.
        const message = `${f.name || "That file"} is larger than ${MAX_ATTACH_BYTES / 1024 / 1024} MiB, the most a message uploads.`;
        state.error = message;
        if (state === currentMentions()) MN.error(message);
        setTimeout(() => { if (state.error === message) state.error = ""; }, ERROR_SHOWN_MS);
        endReveal(state, reveal);
        continue;
      }

      const path = await uploadOne(f, { attachment: { agent: session.agent, session: session.id } }, session, state, batch);
      if (!path) { endReveal(state, reveal); continue; }
      state.paths.push(path);
      state.files.set(path, { name: f.name || "file", mime: f.type || "application/octet-stream", size: f.size, preview: f.type.startsWith("image/") ? URL.createObjectURL(f) : null });
      batch.paths.push(path);

      if (preview && f.type.startsWith("image/")) {
        const added = await attachPreview(mentionImages(state), f, path);
        if (added) batch.images.push(added);
      }
    } catch (e) {
      const message = `${f.name || "That file"} did not upload: ${reason(e)}`;
      // The message waiting on this batch goes back to the field rather than without the file.
      batch.failed ||= message;
      endReveal(state, reveal);
      state.error = message;
      if (state === currentMentions()) MN.error(message);
      setTimeout(() => { if (state.error === message) state.error = ""; }, ERROR_SHOWN_MS);
    } finally {
      state.reading--;
      batch.done = start + f.size;
      // Only a tile on screen ends its landing: one in a conversation left meanwhile is done now.
      if (state !== currentMentions()) endReveal(state, reveal);
      redrawUploads(state);
    }
  }
}

async function uploadFiles(files: File[], folder: string, root: string, batch: UploadBatch, state: MentionState, session: ReturnType<typeof paneSession>) {
  state.error = "";

  for (const f of files) {
    const start = batch.done;

    const reveal = f.type.startsWith("image/") ? startReveal(state, f) : null;

    try {
      state.reading++;
      const path = await uploadOne(f, { folder, root }, session, state, batch);
      if (path && !state.paths.includes(path)) state.paths.push(path);
      if (!path) endReveal(state, reveal);
    } catch (e) {
      const message = `${f.name || "That file"} did not upload: ${reason(e)}`;
      endReveal(state, reveal);
      state.error = message;
      if (state === currentMentions()) MN.error(message);
      // The field shows it for a few seconds; the conversation forgets it then too, so it does not come back.
      setTimeout(() => { if (state.error === message) state.error = ""; }, ERROR_SHOWN_MS);
    } finally {
      state.reading--;
      batch.done = start + f.size;
      if (state !== currentMentions()) endReveal(state, reveal);
    }

    redrawUploads(state);
  }

  if (state === currentMentions()) reloadFolder(folder);
}

/// Where an upload goes: a folder of the session's, or its attachment cache.
type Target = { folder: string; root: string } | { attachment: { agent: string; session: string } };

/// Uploads `file` to `target` as the app sends it, and its path there; with a
/// folder, the path as the message mentions it. "" when the session went away.
/// The file crosses to the app in parts, then the app has the machine fetch it.
async function uploadOne(file: File, target: Target, s = paneSession(), state = currentMentions(), batch: UploadBatch | null = null) {
  if (!s) return "";
  const up: Upload = { id: crypto.randomUUID(), name: file.name || "file", file, started: Date.now(), size: file.size, done: 0, cancelled: false };
  const before = batch?.done ?? 0;
  state.uploads.push(up);
  followUpload(up.id, ({ done }) => {
    up.done = done;
    if (batch) batch.done = before + done;
    redrawUploads(state);
  });
  redrawUploads(state);

  try {
    for (const part of uploadParts(file.size)) {
      if (up.cancelled) return "";
      let data: string;

      try { data = await fileBase64(file.slice(part.offset, part.offset + part.len)); }
      catch { throw new Error("it could not be read; folders do not upload, drop the files in them"); }

      await invoke("agent_upload_stage", { id: up.id, offset: part.offset, size: file.size, data });
    }

    if (up.cancelled) return "";
    const to = "folder" in target
      ? { root: target.root, path: joinPath(target.folder, up.name), agent: "" }
      : { root: s.cwd, path: up.name, agent: target.attachment.agent };
    const path = await invoke<string>("agent_upload_send", { id: up.id, machineId: s.machine_id, ...to, session: s.id });

    // Cancelled while the machine fetched it: the file is there, but it is not attached.
    if (up.cancelled) return "";

    return "folder" in target ? mentioned(target.root, s.cwd, path) : path;
  } catch (e) {
    void invoke("agent_upload_cancel", { id: up.id }).catch(() => {});
    if (up.cancelled) return "";
    throw e;
  } finally {
    // A cancel that landed while a part was in flight leaves its staged file: clear it again.
    if (up.cancelled) void invoke("agent_upload_cancel", { id: up.id }).catch(() => {});
    unfollowUpload(up.id);
    state.uploads = state.uploads.filter(u => u !== up);
  }
}

/// Stops `upload` on the user's say; the file is not attached and nothing fails.
export function cancelUpload(upload: Upload) {
  upload.cancelled = true;
  void invoke("agent_upload_cancel", { id: upload.id }).catch(() => {});
}
