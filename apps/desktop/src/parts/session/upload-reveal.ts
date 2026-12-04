// The picture of an upload coming in: 1-bit dots in the skin's own colors, then
// gray, then color, the cells shrinking as the bytes arrive. Drawn once per
// progress push; nothing here runs between pushes.

/// Whether pictures show whole at once: with Reduce Motion a tile only counts the bytes.
export const stillImages = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/// The size a tile's canvas is drawn at, twice its CSS size for sharp dots.
export const TILE_WIDTH = 316;
export const TILE_HEIGHT = 200;

type Rgb = readonly [number, number, number];

/// A 4x4 ordered-dither matrix.
const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];

const scratch = document.createElement("canvas");

/// The color a skin token holds on `el`, as the canvas reads it.
function skinColor(el: Element, token: string): Rgb {
  const g = scratch.getContext("2d", { willReadFrequently: true });
  if (!g) return [0, 0, 0];
  scratch.width = scratch.height = 1;
  g.clearRect(0, 0, 1, 1);
  g.fillStyle = getComputedStyle(el).getPropertyValue(token).trim() || "#000";
  g.fillRect(0, 0, 1, 1);
  const [r, green, b] = g.getImageData(0, 0, 1, 1).data;

  return [r, green, b];
}

/// The paper the dots print on and the ink they print with: the skin's raised
/// surface and its text color.
export const revealColors = (el: Element) => ({ paper: skinColor(el, "--elev"), ink: skinColor(el, "--fg") });

/// Draws `img` on `ctx` as far as `p` (0 to 1) of its bytes came; the whole
/// picture at 1.
export function drawReveal(ctx: CanvasRenderingContext2D, img: ImageBitmap, p: number, { paper, ink }: ReturnType<typeof revealColors>) {
  const W = ctx.canvas.width, H = ctx.canvas.height;

  if (p >= 1) {
    ctx.imageSmoothingEnabled = true;
    ctx.drawImage(img, 0, 0, W, H);
    return;
  }

  const cell = Math.max(2, Math.round(16 * (1 - p) ** 1.5));
  const w = Math.ceil(W / cell), h = Math.ceil(H / cell);
  const small = document.createElement("canvas");
  small.width = w;
  small.height = h;
  const s = small.getContext("2d", { willReadFrequently: true });
  if (!s) return;
  s.drawImage(img, 0, 0, w, h);
  const d = s.getImageData(0, 0, w, h), px = d.data;
  const color = Math.min(1, Math.max(0, (p - 0.45) / 0.4));
  const levels = p < 0.3 ? 1 : p < 0.6 ? 4 : 32;
  const front = h * Math.min(1, p * 1.2);

  for (let i = 0; i < px.length; i += 4) {
    const x = (i >> 2) % w, y = Math.floor((i >> 2) / w);

    if (y > front + (BAYER[x & 15] ?? 0) / 4) {
      [px[i], px[i + 1], px[i + 2]] = paper;
      continue;
    }

    const t = ((BAYER[(y & 3) * 4 + (x & 3)] ?? 0) + 0.5) / 16;
    const r = px[i] ?? 0, g = px[i + 1] ?? 0, b = px[i + 2] ?? 0;
    const l = (0.299 * r + 0.587 * g + 0.114 * b) / 255;
    const q = Math.min(1, Math.floor(l * levels + t) / levels);
    const dot = (k: 0 | 1 | 2) => paper[k] + (ink[k] - paper[k]) * q;
    px[i] = dot(0) + (r - dot(0)) * color;
    px[i + 1] = dot(1) + (g - dot(1)) * color;
    px[i + 2] = dot(2) + (b - dot(2)) * color;
  }

  s.putImageData(d, 0, 0);
  ctx.imageSmoothingEnabled = false;
  ctx.fillStyle = `rgb(${paper.join(",")})`;
  ctx.fillRect(0, 0, W, H);
  ctx.drawImage(small, 0, 0, w * cell, h * cell);
}
