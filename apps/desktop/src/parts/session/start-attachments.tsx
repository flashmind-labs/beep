import { useEffect, useMemo } from "react";
import { fileBase64, type PastedFiles } from "../../stores/chat/pics.ts";
import { draftText } from "./compose.tsx";
import { AttachmentBatch, ImagePreview, RemoveChip } from "./composer-ui.tsx";
import { speedNote } from "./attachments-view.tsx";
import { bindPromptStash } from "./stash.tsx";
import { stashFile } from "../../stores/chat/stash-state.ts";
import type { Attached } from "../../stores/agents/agentqueue.ts";
import { attachPreview, previewsOf } from "./images.tsx";
import { FilePicker } from "./file-picker.tsx";
import type { StartComposer } from "./start-composer.tsx";
import { StartFiles, type PendingFile } from "../../stores/agents/start-files.ts";
import { ProgressBar, Spinner } from "../../ui/kit.tsx";
import type { Reveal } from "../../stores/agents/mentions.ts";
import { stillImages } from "./upload-reveal.ts";
import { UploadTile } from "./upload-tile.tsx";
import { identity } from "../../ui/parts.tsx";

function StartAttachmentChips({ images, files, reveals, progress, remove, landed }: { images: Attached[]; files: PendingFile[]; reveals: Reveal[]; progress: { size: number; done: number } | null; remove(kind: "image" | "file", index: number): void; landed(reveal: Reveal): void }) {
  const loose = (file: File) => !images.some(image => image.original === file);
  const uploaded = progress?.size ? Math.round(progress.done / progress.size * 100) : 0;
  return <>{progress && <ProgressBar pct={uploaded} label="Uploading" />}
    {reveals.length > 0 && <div className="uptiles">{reveals.map(reveal => {
      // A picture waits for its upload only once it has a machine to go to.
      const at = files.findIndex(entry => entry.file === reveal.file), entry = files[at];
      const upload = entry?.at && !entry.path && !entry.error ? { done: entry.done, size: entry.file.size } : null;
      return <UploadTile key={reveal.id} reveal={reveal} upload={upload} cancel={upload && (() => remove("file", at))} landed={() => landed(reveal)} />;
    })}</div>}
    <AttachmentBatch count={images.length + files.filter(({ file }) => loose(file)).length}>{images.map((image, i) => <span className="att" key={identity(image)}><ImagePreview images={previewsOf(images)} index={i} listed /><RemoveChip name={image.name} data="data-startimage" index={i} remove={() => remove("image", i)} /></span>)}
    {files.map((entry, i) => loose(entry.file) && <span className="att" key={identity(entry)} title={entry.error ?? undefined}><LocalFile entry={entry} /><RemoveChip name={entry.file.name || "file"} data="data-startfile" index={i} remove={() => remove("file", i)} /></span>)}</AttachmentBatch></>;
}

function LocalFile({ entry: { file, at, path, done, error, started } }: { entry: PendingFile }) {
  const url = useMemo(() => file.type.startsWith("image/") ? URL.createObjectURL(file) : null, [file]);
  useEffect(() => () => { if (url) URL.revokeObjectURL(url); }, [url]);
  const uploading = at && !path && !error;
  return <>{uploading && <Spinner />}{url ? <ImagePreview images={[{ url, name: file.name, full: null }]} index={0} listed={false} /> : <span className="nm">{file.name || "file"}</span>}{uploading && <small>{file.size ? Math.round(done / file.size * 100) : 0}%{speedNote({ started, done, size: file.size })}</small>}</>;
}

/// What was attached to a composer now showing something else. Its files upload again when sent.
export interface KeptAttachments { images: Attached[]; files: File[] }

export function startAttachments(c: StartComposer, error: (text: string) => void, changed: () => void) {
  const images: Attached[] = [];
  // The pictures landing above the field; with Reduce Motion their chips count the bytes instead.
  let reveals: Reveal[] = [];
  const files = new StartFiles(() => draw(), error);
  let reading = 0, starting = false, stashing = false;
  const locked = () => starting || stashing;
  let serial = Promise.resolve();
  const remove = (kind: "image" | "file", index: number) => {
    if (locked()) return;
    if (kind === "image") {
      const [image] = images.splice(index, 1);
      const at = files.pending.findIndex(entry => entry.file === image.original);
      if (at >= 0) files.remove(at);
    } else files.remove(index);
    reveals = reveals.filter(reveal => files.pending.some(entry => entry.file === reveal.file));
    draw();
    c.input.focus();
  };
  const draw = () => {
    c.update({ attachmentView: images.length || files.pending.length || reveals.length
      ? <StartAttachmentChips images={[...images]} files={[...files.pending]} reveals={reveals} progress={files.progress} remove={remove} landed={landed} />
      : null });
  };
  const landed = (reveal: Reveal) => {
    reveals = reveals.filter(r => r !== reveal);
    draw();
  };
  /// Attaches `input` once it is read; false when the field went to another task first.
  const add = (input: PastedFiles): Promise<boolean> => {
    if (locked()) return Promise.resolve(false);
    let taken = false;
    const field = c.input;
    error("");
    reading++;
    changed();
    serial = serial.then(async () => {
      const dropped = await input;
      if (!field.isConnected || !dropped.length) return;
      if (!stillImages()) reveals = [...reveals, ...dropped.filter(file => file.type.startsWith("image/")).map(file => ({ id: crypto.randomUUID(), file }))];
      files.add(dropped);
      taken = true;
      for (const file of dropped) if (file.type.startsWith("image/") && files.pending.some(entry => entry.file === file)) await attachPreview(images, file, file);
      // Taken off while its preview was made, as when the bar went to another project.
      const gone = images.findLastIndex(image => image.original instanceof File && !files.pending.some(entry => entry.file === image.original));
      if (gone >= 0) images.splice(gone, 1);
      draw();
    }).catch(e => error(String(e))).finally(() => { reading--; changed(); });
    return serial.then(() => taken);
  };
  // A start waits for its attachments to be read. The form may show another project by then,
  // with a field of its own: that one is not sent.
  const sendWith = async (picked: File[]) => {
    const field = c.input, taken = await add(picked);
    if (taken && field.isConnected) c.form.requestSubmit();
    return taken;
  };
  const drawPicker = () => c.update({ uploadPicker: <FilePicker attach={add} send={sendWith} disabled={locked()} /> });
  drawPicker();
  return {
    add, images, files,
    /// Files pasted or dropped on the composer, which keeps the focus.
    take(dropped: PastedFiles) {
      const field = c.input;
      void add(dropped).then(() => { if (field.isConnected) field.focus(); });
    },
    /// Takes the last chip off the composer.
    removeLast() {
      const loose = files.pending.findLastIndex(entry => !images.some(image => image.original === entry.file));
      if (loose >= 0) remove("file", loose);
      else if (images.length) remove("image", images.length - 1);
    },
    get reading() { return reading > 0; },
    get count() { return images.length + files.pending.length; },
    setBusy(value: boolean) { starting = value; drawPicker(); },
    /// After a start: the agent reads the uploaded files, so they stay.
    clear() { images.length = 0; reveals = []; files.forget(); draw(); },
    /// Takes everything off, to `restore` when what it was attached to shows again.
    hold(): KeptAttachments {
      const kept = { images: [...images], files: files.pending.map(entry => entry.file) };
      this.discard();
      return kept;
    },
    restore(kept: KeptAttachments) { images.push(...kept.images); files.add(kept.files); draw(); },
    /// The draft is abandoned: its uploads are deleted.
    discard() { images.length = 0; reveals = []; files.discardAll(); draw(); },
    bindStash(project: () => string | null) {
      bindPromptStash(c.input, {
        canUse: () => !starting,
        project,
        hasAttachments: () => !!images.length || !!files.pending.length,
        lock: value => {
          stashing = value; drawPicker();
          c.update({ stashLocked: value });
        },
        capture: async () => {
          if (reading) throw new Error("Wait for the attachments to finish loading");
          return { text: draftText(c.input.value), images: images.filter(image => image.original === null).map(({ name, mime, size, data }) => ({ name, mime, size, data })), paths: [], files: await Promise.all(files.pending.map(async ({ file }) => ({ name: file.name, mime: file.type, size: file.size, data: await fileBase64(file) }))) };
        },
        clear: () => { c.setText(""); images.length = 0; reveals = []; files.discardAll(); draw(); c.input.dispatchEvent(new Event("input", { bubbles: true })); },
        prepare: async message => {
          const restoredFiles = message.files.map(stashFile);
          message.images.forEach(stashFile);
          const restored: Attached[] = message.images.map(file => ({ ...file, url: `data:${file.mime};base64,${file.data}`, original: null }));
          for (const file of restoredFiles) if (file.type.startsWith("image/")) await attachPreview(restored, file, file);

          return () => {
            c.setText([message.text, ...message.paths.map(path => `@${path}`)].filter(Boolean).join("\n"));
            images.splice(0, images.length, ...restored);
            files.discardAll();
            files.add(restoredFiles);
            draw(); c.input.dispatchEvent(new Event("input", { bubbles: true }));
          };
        },
      });
    },
  };
}
