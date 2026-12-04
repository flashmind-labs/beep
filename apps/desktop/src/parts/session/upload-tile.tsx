import { useEffect, useRef, useState } from "react";
import type { Reveal } from "../../stores/agents/mentions.ts";
import { RemoveChip } from "./composer-ui.tsx";
import { drawReveal, revealColors, stillImages, TILE_HEIGHT, TILE_WIDTH } from "./upload-reveal.ts";

/// The shortest a picture takes to land, so one that attaches at once is still seen landing.
const LAND_MS = 1400;

/// A picture just attached, landing pixel by pixel. It never runs ahead of its
/// upload: it draws on display frames only while it catches up with what the
/// machine pushed, then waits for the next push. Under Reduce Motion it shows the
/// whole picture and only the percentage moves. `upload` is the bytes it waits
/// for, null when there are none to wait for, and `cancel` stops them. `landed`
/// is called once it is whole and uploaded.
export function UploadTile({ reveal, upload, cancel, landed }: { reveal: Reveal; upload: { done: number; size: number } | null; cancel: (() => void) | null; landed(): void }) {
  const canvas = useRef<HTMLCanvasElement>(null), began = useRef(0), land = useRef(landed);
  land.current = landed;
  // The picture to draw; "unreadable" when the browser cannot decode it, and it lands as soon as it uploads.
  const [bitmap, setBitmap] = useState<ImageBitmap | "unreadable" | null>(null);
  // How far the bytes came: all of them once the upload is done, or when there was none.
  const came = upload ? upload.size ? Math.min(1, upload.done / upload.size) : 0 : 1, waiting = upload !== null;

  useEffect(() => {
    if (typeof createImageBitmap !== "function") { setBitmap("unreadable"); return; }
    let made: ImageBitmap | null = null, stale = false;
    createImageBitmap(reveal.file).then(image => { if (stale) image.close(); else setBitmap(made = image); }, () => { if (!stale) setBitmap("unreadable"); });

    return () => { stale = true; made?.close(); };
  }, [reveal.file]);

  useEffect(() => {
    const el = canvas.current, ctx = el?.getContext("2d");
    if (bitmap === "unreadable" || !ctx) {
      if (bitmap && !waiting) land.current();
      return;
    }
    if (!el || !bitmap) return;
    const still = stillImages(), colors = revealColors(el);
    began.current ||= performance.now();
    let frame = 0;
    const draw = (now: number) => {
      const shown = still ? came : Math.min(came, (now - began.current) / LAND_MS);
      drawReveal(ctx, bitmap, still ? 1 : shown, colors);
      if (shown < came) frame = requestAnimationFrame(draw);
      else if (shown >= 1 && !waiting) land.current();
    };
    frame = requestAnimationFrame(draw);

    return () => cancelAnimationFrame(frame);
  }, [bitmap, came, waiting]);

  const pct = Math.round(came * 100);
  return <span className="uptile" role="progressbar" aria-label={`Uploading ${reveal.file.name || "picture"}`} aria-valuenow={pct}>
    <canvas ref={canvas} width={TILE_WIDTH} height={TILE_HEIGHT} />
    <span className="meta"><span className="nm">{reveal.file.name || "picture"}</span><small>{!upload ? "attached" : upload.done ? `${pct}%` : "uploading"}</small></span>
    {cancel && <RemoveChip name={reveal.file.name || "picture"} data="data-agupload" index={0} remove={cancel} />}
  </span>;
}
