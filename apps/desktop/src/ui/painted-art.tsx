// Scenes painted in short brush strokes, after Monet: a sunrise over a
// harbour ("Impression, Sunrise"), the dawn haze of its sky alone, haystacks at dusk, the lily
// pond under its footbridge and Parliament in the evening fog, and after Friedrich a
// wanderer on a rock above a sea of fog. Each is an SVG file in `scenes/`, drawn in any vector
// editor; the strokes take their colours from it. In a scene's file:
// - `class="glint"`: shown only in the strokes that catch the light.
// - `class="ink"`, on a child of the root: drawn sharp over the strokes as the painting fills in.
// - `class="rise"`, on a child of the root: climbs `data-rise` of the height into the place
//   drawn as the painting fills in, shown only above `data-level`.
// - `data-level` on the root: where water or open ground begins, down the height (0 to 1).
//   Strokes lie level below it and rows sway widest there.
// - `preserveAspectRatio="none"` on the root stretches it to the canvas instead of cropping it.
// A scene paints
// itself once after the app opens. From then on it stays alive while it is on screen: at each
// beat its rows of pixels sway, most on water and open ground, and a few short runs of them take
// a new light, and each has its own life too: the sun's path glitters, its glow breathes, fog
// drifts, flowers breathe on the pond and a bird crosses now and then. A project board's horizon is
// pixel art in `scenes/` that lands pixel by pixel, then its lights flicker, its water ripples,
// its mist drifts, its stars twinkle and its red signal lights blink. The dawn haze lies behind
// lists and stays still, and with Reduce motion on every scene is drawn finished and still.
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { onFocusChange, onShownChange, pageShown, windowFocused } from "./active.ts";
import harbor from "./scenes/harbor.svg";
import haystacks from "./scenes/haystacks.svg";
import haze from "./scenes/haze.svg";
import lilies from "./scenes/lilies.svg";
import observatory from "./scenes/observatory.svg";
import parliament from "./scenes/parliament.svg";
import station from "./scenes/station.svg";
import sunrise from "./scenes/sunrise.svg";
import wanderer from "./scenes/wanderer.svg";

/// The sunrise: it rises once after the app opens, wherever it shows first.
export function SunriseArt() {
  return <PaintedArt scene="sunrise" />;
}

/// The dawn haze, which fills in stroke by stroke the first time it shows.
export function HazeArt() {
  return <PaintedArt scene="haze" />;
}

/// The day's painting: the sunrise, the haystacks, the lily pond and Parliament take a day each.
/// The day is read when the screen opens, so a painting on show never changes.
export function DailyArt() {
  const [scene] = useState(() => DAILY[Math.floor((Date.now() - new Date().getTimezoneOffset() * 60_000) / 86_400_000) % DAILY.length]);
  return <PaintedArt scene={scene} />;
}

/// An empty screen: the day's painting, with what to do next on a card over its quiet side.
export function PaintedEmpty({ children }: { children: ReactNode }) {
  return <div className="painted-empty"><DailyArt /><div className="cc-panel cc-empty">{children}</div></div>;
}

type Scene = "sunrise" | "haze" | "wanderer" | "haystacks" | "lilies" | "parliament";
const DAILY: readonly Scene[] = ["sunrise", "haystacks", "lilies", "parliament"];
const PROJECT_SCENES: readonly Scene[] = ["sunrise", "haystacks", "lilies", "parliament", "wanderer"];
const HORIZON_SCENES = ["harbor", "observatory", "station"] as const;

export type HorizonDensity = "sparse" | "light" | "busy";

function projectHash(project: string): number {
  return [...project].reduce((hash, char) => (hash * 31 + char.charCodeAt(0)) >>> 0, 7);
}

/// A project's own painting, one of the scenes picked by its name, so projects differ and each
/// keeps the same one. Painted once in the rail and kept still so session windows stay idle.
export function ProjectArt({ project }: { project: string }) {
  return <PaintedArt key={project} scene={PROJECT_SCENES[projectHash(project) % PROJECT_SCENES.length]} staticAfterPaint />;
}

/// A project board's pixel-art horizon floor, picked by its name so each project keeps its own scene.
/// The first time it shows after the app opens it lands pixel by pixel, scattered or rising from the
/// bottom, picked at random; then it lives while it is on screen.
export function HorizonArt({ project, density }: { project: string; density: HorizonDensity }) {
  const scene = HORIZON_SCENES[projectHash(project) % HORIZON_SCENES.length];
  const canvas = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => {
    const target = canvas.current, context = target?.getContext("2d");
    if (!target || !context) return;

    // `art` is the scene's pixels, studied once; `life` is what moves in them on this canvas.
    let art: HorizonPixels | null = null, life: HorizonLife | null = null, gone = false;
    const still = reducedMotion(), landing = new ImageData(HORIZON_W, HORIZON_H);
    const loop = sceneLoop(target, !still, now => {
      if (!art) return "rest";
      const begun = horizonBegan.get(scene) ?? beginHorizon(scene, now);
      const done = still ? 1 : Math.min(1, (now - begun.at) / LAND_MS);

      if (done < 1) {
        land(art, landing, begun.landing, done);
        context.putImageData(landing, 0, 0);
        return "paint";
      }
      if (still) {
        context.putImageData(art.base, 0, 0);
        return "rest";
      }
      life ??= liveHorizon(art, now);

      return liveFrame(context, art, life, now);
    });
    void loadHorizon(scene).then(loaded => {
      if (gone || !loaded) return;
      art = loaded;
      loop.wake();
    });

    return () => {
      gone = true;
      loop.dispose();
    };
  }, [scene]);

  return <div className={`horizon-art ${scene}`} data-density={density} aria-hidden="true">
    <canvas ref={canvas} width={HORIZON_W} height={HORIZON_H} />
  </div>;
}

/// When each scene began to paint itself. A scene drawn again, on another
/// screen or after a resize, goes on from there instead of starting over.
const began = new Map<Scene, number>();

function PaintedArt({ scene, staticAfterPaint = false }: { scene: Scene; staticAfterPaint?: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => {
    const target = canvas.current;
    if (!target) return;

    // `life` is the finished painting, kept to move it; it is dropped when the strokes are laid again.
    // `picture` is the scene's SVG drawn at the canvas's size; nothing is painted before it.
    let strokes: Stroke[] = [], last = 0, life: Life | null = null, glLife: GlLife | null = null, picture: Picture | null = null, gone = false;
    const still = reducedMotion();
    const alive = !still && scene !== "haze" && !staticAfterPaint;
    const glView = alive ? initGl(target) : null;
    const stage = glView ? document.createElement("canvas") : target;
    const loop = sceneLoop(target, alive, now => {
      if (!picture) return "rest";
      if (!began.has(scene)) began.set(scene, now);
      const done = still ? 1 : Math.min(1, (now - (began.get(scene) ?? now)) / PLAY_MS[scene]);

      if (glLife) {
        beatGl(glLife, now);
        return "beat";
      }
      if (life) {
        beat(target, life, now);
        return "beat";
      }
      if (done === 1 || now - last >= FRAME_MS) {
        last = now;
        draw(stage, strokes, done, picture, target.clientWidth, target.clientHeight);
        if (glView) {
          if (done === 1) {
            glLife = holdGl(glView, stage, scene, picture, now);
            if (glLife) beatGl(glLife, now);
            else presentGl(glView, stage);
          } else {
            presentGl(glView, stage);
          }
        } else if (done === 1 && alive) {
          life = hold(target, scene, picture);
        }
      }

      if (glLife || life) return "beat";
      return done < 1 ? "paint" : "rest";
    });

    const resized = new ResizeObserver(() => {
      const width = target.clientWidth, height = target.clientHeight;
      life = null;
      glLife = null;
      picture = null;
      void load(scene).then(layers => {
        if (gone || !layers || width !== target.clientWidth || height !== target.clientHeight) return;
        picture = rasterize(layers, width, height);
        strokes = layStrokes(width, height, scene, picture);
        loop.restart();
      });
    });
    resized.observe(target);

    return () => {
      gone = true;
      resized.disconnect();
      loop.dispose();
      glView?.dispose();
    };
  }, [scene]);

  return <canvas ref={canvas} className={`painted-art ${scene}`} aria-hidden="true" />;
}

function reducedMotion() {
  return typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/// What a scene asks for after a frame: the next display frame while it paints, a short meteor
/// step, a beat later while it lives, or nothing.
type Next = "paint" | "meteor" | "beat" | "rest";

/// Runs a scene's frames on its canvas. It paints while the page shows it. A living scene beats on
/// a timer, so the page wakes once a beat instead of on every display frame, and only while it is
/// on screen in a focused window.
function sceneLoop(target: HTMLCanvasElement, alive: boolean, step: (now: number) => Next) {
  let frame = 0, timer = 0, seen = false, focused = windowFocused(), living = false;
  const concealed = () => !pageShown() || !!target.closest("[inert], [hidden]");
  const mayBeat = () => seen && focused && !concealed();
  const stop = () => {
    if (frame) { cancelAnimationFrame(frame); frame = 0; }
    if (timer) { window.clearTimeout(timer); timer = 0; }
  };
  const run = (now: number) => {
    frame = 0;
    if (!focused || (living && !mayBeat())) return;
    const next = step(now);
    living = next === "beat" || next === "meteor";

    if (next === "paint" && focused && !concealed()) frame = requestAnimationFrame(run);
    else if (living && mayBeat()) timer = window.setTimeout(wake, next === "meteor" ? METEOR_FRAME_MS : BEAT_MS);
  };
  function wake() {
    window.clearTimeout(timer);
    timer = 0;
    if (!frame && focused && (living ? mayBeat() : !concealed())) frame = requestAnimationFrame(run);
  }
  const rest = () => { if (living) stop(); };

  // A canvas that only touches the edge of its scroller is reported as crossing it with no area:
  // the second threshold tells that apart from one that comes into view.
  const watch = alive && typeof IntersectionObserver !== "undefined" ? new IntersectionObserver(entries => {
    seen = entries[entries.length - 1].intersectionRatio > 0;
    if (seen) wake();
    else rest();
  }, { threshold: [0, 0.001] }) : null;
  seen = watch === null;
  const unwatchFocus = onFocusChange(on => { focused = on; if (on) wake(); else stop(); });
  const unwatchShown = onShownChange(shown => { if (shown) wake(); else stop(); });
  // Rail and sidebar hide via `inert` / `visibility: hidden` without unmounting; pause while concealed.
  const parent = target.parentElement;
  const attrs = alive && typeof MutationObserver !== "undefined" ? new MutationObserver(() => {
    if (mayBeat()) wake();
    else rest();
  }) : null;
  if (parent) attrs?.observe(parent, { attributes: true, attributeFilter: ["inert", "hidden"] });
  if (alive) {
    watch?.observe(target);
  }

  return {
    wake,
    /// Paints again from the start of the loop, as when a resize drops the finished picture.
    restart() {
      living = false;
      stop();
      wake();
    },
    dispose() {
      watch?.disconnect();
      attrs?.disconnect();
      unwatchFocus();
      unwatchShown();
      stop();
    },
  };
}

/// How long each scene takes to paint itself, and the time between two painted frames.
const PLAY_MS: Record<Scene, number> = { sunrise: 9000, haze: 2600, wanderer: 4200, haystacks: 4200, lilies: 4200, parliament: 4200 }, FRAME_MS = 33;
/// A living painting: the time between two beats, the share of its pixels that take a new light at
/// each, the longest run that changes together and how far its light moves either way.
const BEAT_MS = 1000, METEOR_FRAME_MS = 100, BEAT_SHARE = 0.03, RUN = 4, SWING = 0.13;
/// How far a row sways to either side, in painted pixels: everywhere, and at the near edge of water
/// and open ground, where the waves are widest.
const SWAY = 1.1, SWAY_NEAR = 3;
/// The brush of each scene. The haze is a narrow picture and the others have small shapes: they take a finer one.
const BRUSH: Record<Scene, number> = { sunrise: 1, haze: 0.55, wanderer: 0.7, haystacks: 0.65, lilies: 0.7, parliament: 0.65 };
/// The side of one painted pixel in CSS pixels: the scenes are painted in blocks.
const PIXEL = 4;
const FILES: Record<Scene, string> = { sunrise, haze, wanderer, haystacks, lilies, parliament };

type Rgb = readonly [number, number, number];
/// One brush stroke: its middle, size and tilt, and the chance values that
/// shift its colour (`tint`) and decide whether it catches the light (`glint`).
interface Stroke { x: number; y: number; length: number; width: number; tilt: number; tint: number; glint: number }

/// A scene's file decoded once in each of its layers: with its glints and without, what rises
/// and what is drawn sharp, and the root's settings.
interface Layers { lit: HTMLImageElement; plain: HTMLImageElement; rise: HTMLImageElement | null; ink: HTMLImageElement | null; stretch: boolean; level: number; climb: number }
/// The layers drawn at a canvas's size.
interface Picture { lit: ImageData; plain: ImageData; rise: ImageData | null; ink: HTMLCanvasElement | null; level: number; climb: number }

const loaded = new Map<Scene, Promise<Layers | null>>();

/// A scene's layers, decoded on first use. Null when the browser cannot draw its file.
function load(scene: Scene): Promise<Layers | null> {
  const known = loaded.get(scene);
  if (known) return known;

  const layers = decode(FILES[scene]).catch(() => null);
  loaded.set(scene, layers);
  return layers;
}

async function decode(svg: string): Promise<Layers> {
  const root = svgRoot(svg);
  const [lit, plain, rise, ink] = await Promise.all([
    variant(root, ".ink, .rise { display: none }"),
    variant(root, ".ink, .rise, .glint { display: none }"),
    only(root, "rise"),
    only(root, "ink"),
  ]);
  return { lit, plain, rise, ink, stretch: root.getAttribute("preserveAspectRatio") === "none", level: numberOf(root, "data-level", 1), climb: numberOf(root, "data-rise", 0) };
}

function svgRoot(svg: string) {
  return new DOMParser().parseFromString(svg, "image/svg+xml").documentElement;
}

function numberOf(root: Element, name: string, missing: number) {
  const value = Number(root.getAttribute(name) ?? missing);
  return Number.isFinite(value) ? value : missing;
}

/// A scene's file drawn with this CSS added.
function variant(root: Element, css: string) {
  const copy = root.cloneNode(true);
  if (!(copy instanceof Element)) throw new Error("not an SVG element");
  const style = copy.ownerDocument.createElementNS("http://www.w3.org/2000/svg", "style");
  style.textContent = css;
  copy.prepend(style);
  const image = new Image();
  image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(new XMLSerializer().serializeToString(copy))}`;
  return image.decode().then(() => image);
}

/// Only the children of a scene's root with this class, drawn; null when it has none.
function only(root: Element, name: string) {
  return root.querySelector(`:scope > .${name}`) !== null ? variant(root, `:scope > :not(defs, style, .${name}) { display: none }`) : null;
}

/// The layers drawn to fill a canvas of this size: stretched, or cropped to the middle like a cover.
function rasterize(layers: Layers, width: number, height: number): Picture {
  // Sampled at half the canvas's size: the strokes are wider than that.
  const w = Math.max(1, Math.round(width / 2)), h = Math.max(1, Math.round(height / 2));
  const { naturalWidth, naturalHeight } = layers.lit;
  const scale = Math.max(w / naturalWidth, h / naturalHeight);
  const [sx, sy, sw, sh] = layers.stretch ? [0, 0, naturalWidth, naturalHeight] : [(naturalWidth - w / scale) / 2, (naturalHeight - h / scale) / 2, w / scale, h / scale];
  const canvasOf = (image: HTMLImageElement) => {
    const canvas = document.createElement("canvas");
    canvas.width = w;
    canvas.height = h;
    canvas.getContext("2d", { willReadFrequently: true })?.drawImage(image, sx, sy, sw, sh, 0, 0, w, h);
    return canvas;
  };
  const pixels = (image: HTMLImageElement) => canvasOf(image).getContext("2d", { willReadFrequently: true })?.getImageData(0, 0, w, h) ?? new ImageData(w, h);

  return {
    lit: pixels(layers.lit),
    plain: pixels(layers.plain),
    rise: layers.rise && pixels(layers.rise),
    ink: layers.ink && canvasOf(layers.ink),
    level: layers.level,
    climb: layers.climb,
  };
}

/// A repeatable sequence of numbers from 0 to 1, so the painting is the same each time.
function sequence(seed: number) {
  return () => {
    seed = seed + 0x6d2b79f5 | 0;
    let t = Math.imul(seed ^ seed >>> 15, 1 | seed);
    t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t;
    return ((t ^ t >>> 14) >>> 0) / 4294967296;
  };
}

/// The strokes for a canvas of this size: broad ones that cover it, then finer ones over them.
/// They lie level on water and open ground.
function layStrokes(width: number, height: number, scene: Scene, picture: Picture): Stroke[] {
  const next = sequence(7), strokes: Stroke[] = [], brush = BRUSH[scene];
  const add = (x: number, y: number, length: number, thick: number) => {
    strokes.push({ x, y, length: length * brush * (0.7 + next() * 0.6), width: thick * brush * (0.7 + next() * 0.6), tilt: (next() - 0.5) * (y / height > picture.level ? 0.12 : 0.5), tint: next(), glint: next() });
  };

  for (let y = 0; y < height + 10; y += 10 * brush) {
    for (let x = 0; x < width + 26; x += 26 * brush) add(x + (next() - 0.5) * 20 * brush, y + (next() - 0.5) * 8 * brush, 40, 13);
  }
  for (let i = Math.round(width * height / (260 * brush * brush)); i > 0; i--) add(next() * width, next() * height, 18, 5);

  return strokes;
}

/// The colour of a picture at a point (both from 0 to 1), with what rises `lift` of the height
/// below its place.
function colourAt(picture: Picture, u: number, v: number, glint: number, lift: number): Rgb {
  const base = glint > 0.5 ? picture.lit : picture.plain, i = at(base, u, v);
  const colour: Rgb = [base.data[i], base.data[i + 1], base.data[i + 2]];
  if (!picture.rise || v >= picture.level) return colour;

  const j = at(picture.rise, u, v - lift), over = picture.rise.data, a = over[j + 3] / 255;
  return [colour[0] + (over[j] - colour[0]) * a, colour[1] + (over[j + 1] - colour[1]) * a, colour[2] + (over[j + 2] - colour[2]) * a];
}

/// Where a point (both from 0 to 1) is in the pixels of an image.
function at(data: ImageData, u: number, v: number): number {
  const x = Math.min(data.width - 1, Math.max(0, Math.floor(u * data.width))), y = Math.min(data.height - 1, Math.max(0, Math.floor(v * data.height)));
  return (y * data.width + x) * 4;
}

function draw(target: HTMLCanvasElement, strokes: Stroke[], done: number, picture: Picture, width = target.clientWidth, height = target.clientHeight) {
  const context = target.getContext("2d");
  if (!context || !width || !height) return;

  const scale = 1 / PIXEL;
  if (target.width !== Math.round(width * scale) || target.height !== Math.round(height * scale)) {
    target.width = Math.round(width * scale);
    target.height = Math.round(height * scale);
  }
  context.setTransform(scale, 0, 0, scale, 0, 0);
  context.lineCap = "round";

  // What rises slows as it climbs and the light comes up with it; other scenes are lit evenly.
  const rise = 1 - (1 - done) ** 3, light = picture.rise ? 0.5 + 0.5 * rise : 0.95, lift = picture.climb * (1 - rise);
  const paint = (colour: Rgb, shade: number) => `rgb(${Math.round(colour[0] * shade)},${Math.round(colour[1] * shade)},${Math.round(colour[2] * shade)})`;

  // An underpainting, so no gap between strokes shows the page.
  for (let y = 0; y < height; y += 6) {
    context.fillStyle = paint(colourAt(picture, 0.05, y / height, 0, lift), light * 0.8);
    context.fillRect(0, y, width, 6);
  }

  // A scene with something rising is repainted whole as it moves; the others fill in stroke by stroke.
  const shown = picture.rise ? strokes.length : Math.round(strokes.length * done);
  for (let i = 0; i < shown; i++) {
    const s = strokes[i], dx = Math.cos(s.tilt) * s.length / 2, dy = Math.sin(s.tilt) * s.length / 2;
    context.strokeStyle = paint(colourAt(picture, s.x / width, s.y / height, s.glint, lift), light * (0.86 + s.tint * 0.28));
    context.lineWidth = s.width;
    context.beginPath();
    context.moveTo(s.x - dx, s.y - dy);
    context.lineTo(s.x + dx, s.y + dy);
    context.stroke();
  }

  if (picture.ink) {
    context.globalAlpha = done;
    context.drawImage(picture.ink, 0, 0, width, height);
    context.globalAlpha = 1;
  }
}

/// A finished painting kept to move it: its own pixels, the ones on the canvas, each pixel's light
/// (128 is its own) and how far each row sways.
interface Life { base: Uint8ClampedArray; live: ImageData; glow: Uint8Array; reach: Float32Array }

function hold(target: HTMLCanvasElement, scene: Scene, picture: Picture): Life | null {
  const context = target.getContext("2d"), width = target.width, height = target.height;
  if (!context || !width || !height) return null;

  const base = context.getImageData(0, 0, width, height).data;
  // Waves widen toward the viewer from where the water or the ground begins. The wanderer stands
  // in his fog, so it only sways as the rest does.
  let shore = height;
  if (scene !== "wanderer") for (let y = height - 1; y >= 0 && y / height > picture.level; y--) shore = y;

  return {
    base,
    live: new ImageData(new Uint8ClampedArray(base), width, height),
    glow: new Uint8Array(width * height).fill(128),
    reach: Float32Array.from({ length: height }, (_, y) => y < shore ? SWAY : SWAY + (SWAY_NEAR - SWAY) * Math.min(1, (y - shore) / (height * 0.3))),
  };
}

/// One beat: a few runs of pixels take a new light, then every row is laid where it has swayed to.
function beat(target: HTMLCanvasElement, { base, live, glow, reach }: Life, now: number) {
  const width = live.width, height = live.height, pixels = live.data, count = width * height, time = now / 1000;
  for (let runs = Math.round(count * BEAT_SHARE / (RUN / 2 + 0.5)); runs > 0; runs--) {
    const from = Math.floor(Math.random() * count), to = Math.min(count, from + 1 + Math.floor(Math.random() * RUN));
    glow.fill(128 * (1 + (Math.random() * 2 - 1) * SWING), from, to);
  }

  // Short waves on the water, a long slow one over everything.
  for (let y = 0, i = 0; y < height; y++) {
    const shift = Math.round((reach[y] - SWAY) * Math.sin(y * 0.6 + time * 2.6) + SWAY * Math.sin(y * 0.11 - time * 0.9));
    for (let x = 0; x < width; x++, i++) {
      const from = (y * width + Math.min(width - 1, Math.max(0, x + shift))) * 4, light = glow[i] / 128, to = i * 4;
      pixels[to] = base[from] * light;
      pixels[to + 1] = base[from + 1] * light;
      pixels[to + 2] = base[from + 2] * light;
    }
  }

  target.getContext("2d")?.putImageData(live, 0, 0);
}

interface GlView {
  canvas: HTMLCanvasElement;
  gl: WebGLRenderingContext;
  program: WebGLProgram;
  texture: WebGLTexture;
  buffer: WebGLBuffer;
  uSize: WebGLUniformLocation | null;
  uShore: WebGLUniformLocation | null;
  uTime: WebGLUniformLocation | null;
  uLive: WebGLUniformLocation | null;
  uMotion: WebGLUniformLocation | null;
  uBird: WebGLUniformLocation | null;
  dispose(): void;
}

/// A living painting on the GPU: its size, the row its water or open ground begins at, how many
/// rows of sky it has, what moves in it and the bird crossing it, if one is.
interface GlLife {
  view: GlView;
  width: number;
  height: number;
  shore: number;
  sky: number;
  motion: Motion;
  bird: Bird | null;
  nextBird: number;
}

/// A bird crossing a painting: where it is, which way it flies and whether its wings are up.
interface Bird { x: number; y: number; step: number; up: boolean }

/// What else moves in a living painting, beyond the sway and light every one has: flecks of light on
/// the sun's path over the water, a breathing glow around the sun, drifting fog, flowers breathing on
/// the pond and a bird crossing the sky now and then.
interface Motion { glitter: boolean; glow: boolean; fog: boolean; bloom: boolean; birds: boolean }
const MOTION: Record<Scene, Motion> = {
  sunrise: { glitter: true, glow: true, fog: false, bloom: false, birds: true },
  haze: { glitter: false, glow: false, fog: false, bloom: false, birds: false },
  wanderer: { glitter: false, glow: false, fog: true, bloom: false, birds: true },
  haystacks: { glitter: false, glow: true, fog: false, bloom: false, birds: true },
  lilies: { glitter: false, glow: false, fog: false, bloom: true, birds: false },
  parliament: { glitter: true, glow: true, fog: false, bloom: false, birds: true },
};
/// How far a bird flies at each beat, in painted pixels.
const BIRD_STEP = 2;

const VERT_SRC = `
attribute vec2 a_pos;
varying vec2 v_uv;
void main() {
  v_uv = vec2((a_pos.x + 1.0) * 0.5, (1.0 - a_pos.y) * 0.5);
  gl_Position = vec4(a_pos, 0.0, 1.0);
}`;

const FRAG_SRC = `
precision mediump float;
varying vec2 v_uv;
uniform sampler2D u_tex;
uniform vec2 u_size;
uniform float u_shore;
uniform float u_time;
uniform float u_live;
uniform vec4 u_motion;
uniform vec3 u_bird;

float hash(vec2 p) {
  return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453);
}

void main() {
  if (u_live < 0.5) {
    gl_FragColor = texture2D(u_tex, v_uv);
    return;
  }
  float y = floor(v_uv.y * u_size.y);
  float reach = y < u_shore ? ${SWAY.toFixed(1)} : ${SWAY.toFixed(1)} + ${(SWAY_NEAR - SWAY).toFixed(1)} * clamp((y - u_shore) / (u_size.y * 0.3), 0.0, 1.0);
  float shift = floor((reach - ${SWAY.toFixed(1)}) * sin(y * 0.6 + u_time * 2.6) + ${SWAY.toFixed(1)} * sin(y * 0.11 - u_time * 0.9) + 0.5);
  float u = clamp((floor(v_uv.x * u_size.x) + shift + 0.5) / u_size.x, 0.0, 1.0);
  vec4 base = texture2D(u_tex, vec2(u, (y + 0.5) / u_size.y));
  vec2 run = vec2(floor(v_uv.x * u_size.x / 3.0), y);
  float seed = hash(run);
  float stepT = floor(u_time * 3.0 + seed * 16.0);
  float light = 1.0 + (hash(run + stepT * 0.17) * 2.0 - 1.0) * ${SWING};
  vec3 colour = base.rgb * light;
  float px = floor(v_uv.x * u_size.x);
  float warm = base.r - base.b;
  float lum = dot(base.rgb, vec3(0.3, 0.59, 0.11));
  if (y >= u_shore) {
    // The sun's path on the water breaks into flecks of light.
    if (u_motion.x > 0.5 && warm > 0.25 && lum > 0.45) {
      float fleck = hash(vec2(floor(px / 2.0), y) + floor(u_time * 4.0));
      colour *= fleck > 0.82 ? 1.3 : (fleck < 0.12 ? 0.78 : 1.0);
    }
    // Each flower on the pond breathes at its own pace.
    if (u_motion.w > 0.5 && lum > 0.6) colour *= 1.0 + 0.1 * sin(u_time * 1.2 + hash(floor(vec2(px, y) / 6.0)) * 6.28);
  } else if (u_motion.y > 0.5 && warm > 0.1) {
    // The sun and the light around it breathe.
    colour *= 1.0 + 0.07 * sin(u_time * 0.9) * clamp(warm * 2.0, 0.0, 1.0);
  }
  // Fog drifts in slow bands.
  float spread = max(max(base.r, base.g), base.b) - min(min(base.r, base.g), base.b);
  if (u_motion.z > 0.5 && spread < 0.12 && lum > 0.45) colour *= 1.0 + 0.08 * sin(px * 0.05 - u_time * 0.3 + sin(y * 0.12 + u_time * 0.2) * 2.0) * sin(px * 0.013 + y * 0.04 + u_time * 0.18);
  // A bird: a body and two wings, up or down.
  float bx = px - u_bird.x, by = y - u_bird.y;
  if (u_bird.x > -50.0 && abs(bx) <= 2.0 && ((abs(bx) <= 1.0 && by == 0.0) || (abs(bx) == 2.0 && by == (u_bird.z > 0.5 ? -1.0 : 1.0)))) colour = mix(colour, vec3(0.1, 0.09, 0.12), 0.85);
  gl_FragColor = vec4(clamp(colour, 0.0, 1.0), base.a);
}`;

/// GPU quad for living paintings; null when WebGL is unavailable (e.g. headless DOM tests).
function initGl(canvas: HTMLCanvasElement): GlView | null {
  let gl: WebGLRenderingContext | null = null;
  try {
    gl = canvas.getContext("webgl", { alpha: true, antialias: false, depth: false, stencil: false, premultipliedAlpha: false });
  } catch {
    return null;
  }
  if (!gl) return null;

  const compile = (type: number, source: string) => {
    const shader = gl.createShader(type);
    if (!shader) return null;
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (gl.getShaderParameter(shader, gl.COMPILE_STATUS)) return shader;
    gl.deleteShader(shader);
    return null;
  };
  const vert = compile(gl.VERTEX_SHADER, VERT_SRC), frag = compile(gl.FRAGMENT_SHADER, FRAG_SRC);
  const program = vert && frag ? gl.createProgram() : null;
  if (!vert || !frag || !program) return null;
  gl.attachShader(program, vert);
  gl.attachShader(program, frag);
  gl.linkProgram(program);
  gl.deleteShader(vert);
  gl.deleteShader(frag);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    gl.deleteProgram(program);
    return null;
  }

  const buffer = gl.createBuffer(), texture = gl.createTexture();
  if (!buffer || !texture) {
    gl.deleteProgram(program);
    return null;
  }

  gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  gl.useProgram(program);
  const pos = gl.getAttribLocation(program, "a_pos");
  gl.enableVertexAttribArray(pos);
  gl.vertexAttribPointer(pos, 2, gl.FLOAT, false, 0, 0);

  gl.bindTexture(gl.TEXTURE_2D, texture);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);

  return {
    canvas, gl, program, texture, buffer,
    uSize: gl.getUniformLocation(program, "u_size"),
    uShore: gl.getUniformLocation(program, "u_shore"),
    uTime: gl.getUniformLocation(program, "u_time"),
    uLive: gl.getUniformLocation(program, "u_live"),
    uMotion: gl.getUniformLocation(program, "u_motion"),
    uBird: gl.getUniformLocation(program, "u_bird"),
    dispose() {
      gl.deleteTexture(texture);
      gl.deleteBuffer(buffer);
      gl.deleteProgram(program);
    },
  };
}

function uploadStage(view: GlView, stage: HTMLCanvasElement) {
  const { canvas, gl, texture } = view;
  if (canvas.width !== stage.width || canvas.height !== stage.height) {
    canvas.width = stage.width;
    canvas.height = stage.height;
  }
  gl.viewport(0, 0, canvas.width, canvas.height);
  gl.bindTexture(gl.TEXTURE_2D, texture);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, stage);
}

function presentGl(view: GlView, stage: HTMLCanvasElement) {
  if (!stage.width || !stage.height) return;
  uploadStage(view, stage);
  view.gl.useProgram(view.program);
  view.gl.uniform1f(view.uLive, 0);
  view.gl.drawArrays(view.gl.TRIANGLES, 0, 3);
}

function holdGl(view: GlView, stage: HTMLCanvasElement, scene: Scene, picture: Picture, now: number): GlLife | null {
  const width = stage.width, height = stage.height;
  if (!width || !height) return null;
  uploadStage(view, stage);
  let shore = height;
  if (scene !== "wanderer") for (let y = height - 1; y >= 0 && y / height > picture.level; y--) shore = y;
  return { view, width, height, shore, sky: Math.round(height * picture.level), motion: MOTION[scene], bird: null, nextBird: now + 6000 + Math.random() * 14_000 };
}

function beatGl(life: GlLife, now: number) {
  const { view, width, height, shore, motion } = life, { gl, program, uSize, uShore, uTime, uLive, uMotion, uBird } = view;
  if (gl.isContextLost()) return;
  if (motion.birds) fly(life, now);
  gl.useProgram(program);
  gl.uniform2f(uSize, width, height);
  gl.uniform1f(uShore, shore);
  // Kept small, where a phone's mediump floats stay exact.
  gl.uniform1f(uTime, now / 1000 % 3600);
  gl.uniform1f(uLive, 1);
  gl.uniform4f(uMotion, Number(motion.glitter), Number(motion.glow), Number(motion.fog), Number(motion.bloom));
  gl.uniform3f(uBird, life.bird?.x ?? -100, life.bird?.y ?? 0, Number(life.bird?.up ?? false));
  gl.drawArrays(gl.TRIANGLES, 0, 3);
}

/// A bird now and then sets off from one side, high in the sky, and beats its wings across.
function fly(life: GlLife, now: number) {
  const bird = life.bird;
  if (!bird) {
    if (now < life.nextBird) return;
    const east = Math.random() < 0.5;
    life.bird = { x: east ? -3 : life.width + 3, y: Math.round(life.sky * (0.2 + Math.random() * 0.45)), step: east ? BIRD_STEP : -BIRD_STEP, up: false };
    return;
  }

  bird.x += bird.step;
  bird.up = !bird.up;
  if (bird.x >= -4 && bird.x <= life.width + 4) return;
  life.bird = null;
  life.nextBird = now + 20_000 + Math.random() * 40_000;
}

type Horizon = (typeof HORIZON_SCENES)[number];
/// How a horizon lands: its pixels scattered, or row by row from the bottom.
type Landing = "dissolve" | "rise";

/// A horizon's size in pixels, and how long it takes to land.
const HORIZON_W = 320, HORIZON_H = 180, LAND_MS = 2600;
const HORIZON_FILES: Record<Horizon, string> = { harbor, observatory, station };

/// When each horizon began to land and how, so it lands once after the app opens.
const horizonBegan = new Map<Horizon, { at: number; landing: Landing }>();

function beginHorizon(scene: Horizon, now: number) {
  const begun = { at: now, landing: Math.random() < 0.5 ? "dissolve" : "rise" } as const;
  horizonBegan.set(scene, begun);
  return begun;
}

/// A horizon's pixels and what moves in them, from its file's classes: the lamp each pixel belongs
/// to (-1 for none) and how many there are, its stars, its signal lights, which pixels are mist,
/// when each pixel lands, its rows of sky and the row its water begins at.
interface HorizonPixels { base: ImageData; group: Int32Array; groups: number; stars: Star[]; signals: number[]; mist: Uint8Array; order: Float32Array; sky: number; water: number | null }
interface Star { at: number; speed: number; phase: number }

const horizons = new Map<Horizon, Promise<HorizonPixels | null>>();

/// A horizon's pixels, studied on first use. Null when the browser cannot draw its file.
function loadHorizon(scene: Horizon): Promise<HorizonPixels | null> {
  const known = horizons.get(scene);
  if (known) return known;

  const pixels = studyHorizon(HORIZON_FILES[scene]).catch(() => null);
  horizons.set(scene, pixels);
  return pixels;
}

async function studyHorizon(svg: string): Promise<HorizonPixels | null> {
  const root = svgRoot(svg), canvas = document.createElement("canvas");
  canvas.width = HORIZON_W;
  canvas.height = HORIZON_H;
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) return null;
  const pixelsOf = (image: HTMLImageElement | null) => {
    context.clearRect(0, 0, HORIZON_W, HORIZON_H);
    if (image) context.drawImage(image, 0, 0, HORIZON_W, HORIZON_H);
    return context.getImageData(0, 0, HORIZON_W, HORIZON_H);
  };
  const [whole, lamps, stars, signals, mists] = (await Promise.all([variant(root, ""), only(root, "lamp"), only(root, "star"), only(root, "signal"), only(root, "mist")])).map(pixelsOf);

  const count = HORIZON_W * HORIZON_H, lamp = (p: number) => lamps.data[p * 4 + 3] > 0;
  // Each patch of touching lamp pixels flickers as one.
  const group = new Int32Array(count).fill(-1);
  let groups = 0;
  for (let p = 0; p < count; p++) {
    if (group[p] !== -1 || !lamp(p)) continue;
    group[p] = groups;
    const stack = [p];
    for (let q = stack.pop(); q !== undefined; q = stack.pop()) {
      const x = q % HORIZON_W, y = (q - x) / HORIZON_W;
      for (let dy = -1; dy <= 1; dy++) for (let dx = -1; dx <= 1; dx++) {
        const nx = x + dx, ny = y + dy, n = ny * HORIZON_W + nx;
        if (nx < 0 || ny < 0 || nx >= HORIZON_W || ny >= HORIZON_H || group[n] !== -1 || !lamp(n)) continue;
        group[n] = groups;
        stack.push(n);
      }
    }
    groups++;
  }

  const next = sequence(1332), twinkles: Star[] = [], blinks: number[] = [], mist = new Uint8Array(count), order = new Float32Array(count);
  for (let p = 0; p < count; p++) {
    if (stars.data[p * 4 + 3]) twinkles.push({ at: p, speed: 0.6 + next() * 1.8, phase: next() * 6.28 });
    if (signals.data[p * 4 + 3]) blinks.push(p);
    if (mists.data[p * 4 + 3]) mist[p] = 1;
    // Scattered, a little bottom first so the ground lands before the sky.
    order[p] = 0.72 * next() + 0.28 * (1 - Math.floor(p / HORIZON_W) / HORIZON_H);
  }
  const water = numberOf(root, "data-water", -1);

  return { base: whole, group, groups, stars: twinkles, signals: blinks, mist, order, sky: numberOf(root, "data-sky", HORIZON_H / 2), water: water < 0 ? null : water };
}

/// One frame of a horizon landing: each pixel lights up as it lands, then settles.
function land({ base, order }: HorizonPixels, out: ImageData, landing: Landing, done: number) {
  const d = base.data, o = out.data, reach = landing === "dissolve" ? done * done * (3 - 2 * done) : 1 - (1 - done) ** 2;
  for (let p = 0, i = 0; p < order.length; p++, i += 4) {
    const at = landing === "dissolve" ? order[p] : (1 - Math.floor(p / HORIZON_W) / HORIZON_H) * 0.85 + order[p] * 0.15;
    if (at > reach) continue;
    const fresh = reach - at < 0.035 ? 1.7 : 1;
    o[i] = d[i] * fresh;
    o[i + 1] = d[i + 1] * fresh;
    o[i + 2] = d[i + 2] * fresh;
    o[i + 3] = d[i + 3];
  }
}

/// A living horizon: each light group's light and where it is heading, the glints on the water,
/// the frame of the last beat, and a shooting star while one crosses.
interface HorizonLife { lights: Float32Array; aims: Float32Array; glints: Float32Array; frame: ImageData; beaten: number; meteor: { x: number; y: number; since: number } | null; nextMeteor: number }

function liveHorizon(art: HorizonPixels, now: number): HorizonLife {
  return {
    lights: new Float32Array(art.groups).fill(1),
    aims: new Float32Array(art.groups).fill(1),
    glints: new Float32Array(HORIZON_W * HORIZON_H).fill(1),
    frame: new ImageData(HORIZON_W, HORIZON_H),
    beaten: -Infinity,
    meteor: null,
    nextMeteor: now + 5000 + Math.random() * 10_000,
  };
}

/// How fast a shooting star crosses, in pixels a second, how long its tail is and how long it lasts.
const METEOR_SPEED = 26, METEOR_TAIL = 6, METEOR_MS = 1600;

/// A living horizon's frame: a new beat when one is due, and a shooting star drawn over it on every
/// display frame while one crosses. A star keeps crossing after the window loses focus or the board
/// scrolls away, then the horizon rests.
function liveFrame(context: CanvasRenderingContext2D, art: HorizonPixels, life: HorizonLife, now: number): Next {
  // A beat's frame can start a little before its timer was due: some slack keeps it from skipping.
  if (now - life.beaten >= BEAT_MS * 0.8) {
    beatHorizon(art, life, now);
    life.beaten = now;
  }
  if (!life.meteor && now >= life.nextMeteor) life.meteor = { x: 60 + Math.random() * 220, y: 4 + Math.random() * art.sky * 0.4, since: now };
  const meteor = life.meteor;
  if (!meteor) {
    context.putImageData(life.frame, 0, 0);
    return "beat";
  }

  const age = now - meteor.since, d = art.base.data;
  context.putImageData(life.frame, 0, 0);
  for (let k = 0; k < METEOR_TAIL; k++) {
    const run = age / 1000 * METEOR_SPEED - k, x = Math.round(meteor.x - run), y = Math.round(meteor.y + run * 0.4);
    if (run < 0 || x < 0 || x >= HORIZON_W || y < 0 || y >= art.sky || d[(y * HORIZON_W + x) * 4 + 3]) continue;
    context.fillStyle = `rgba(220, 226, 240, ${(1 - k / METEOR_TAIL) * Math.max(0, Math.min(1, (METEOR_MS - age) / 400))})`;
    context.fillRect(x, y, 1, 1);
  }
  if (age < METEOR_MS) return "meteor";

  life.meteor = null;
  life.nextMeteor = now + 12_000 + Math.random() * 18_000;
  return "beat";
}

/// One beat: lights drift and now and then flicker, the water ripples and glints, mist drifts,
/// stars twinkle and signal lights blink.
function beatHorizon({ base, group, stars, signals, mist, water }: HorizonPixels, { lights, aims, glints, frame }: HorizonLife, now: number) {
  const d = base.data, o = frame.data, t = now / 1000, count = HORIZON_W * HORIZON_H;
  for (let g = 0; g < lights.length; g++) {
    if (Math.random() < 0.024) { lights[g] = 0.45; aims[g] = 1; }
    else if (Math.random() < 0.14) aims[g] = 0.8 + Math.random() * 0.3;
    lights[g] += (aims[g] - lights[g]) * 0.5;
  }
  if (water !== null) {
    for (let p = water * HORIZON_W; p < count; p++) glints[p] += (1 - glints[p]) * 0.5;
    for (let runs = Math.round((count - water * HORIZON_W) * 0.012); runs > 0; runs--) {
      const from = water * HORIZON_W + Math.floor(Math.random() * (count - water * HORIZON_W));
      glints.fill(0.8 + Math.random() * 0.45, from, Math.min(count, from + 1 + Math.floor(Math.random() * 4)));
    }
  }

  for (let y = 0, p = 0; y < HORIZON_H; y++) {
    // Short waves, widest toward the viewer.
    const shift = water !== null && y >= water ? Math.round((0.6 + 1.6 * Math.min(1, (y - water) / 30)) * Math.sin(y * 0.9 + t * 2.4) + 0.5 * Math.sin(y * 0.3 - t * 1.1)) : 0;
    for (let x = 0; x < HORIZON_W; x++, p++) {
      const from = y * HORIZON_W + Math.min(HORIZON_W - 1, Math.max(0, x + shift)), i = p * 4, s = from * 4;
      let light = glints[p];
      if (group[from] !== -1) light *= lights[group[from]];
      if (mist[from]) light *= 1 + Math.round(4 * Math.sin(x * 0.045 - t * 0.35 + Math.sin(y * 0.15 + t * 0.2) * 2) * Math.sin(x * 0.013 + y * 0.05 + t * 0.22)) * 0.035;
      o[i] = d[s] * light;
      o[i + 1] = d[s + 1] * light;
      o[i + 2] = d[s + 2] * light;
      o[i + 3] = d[s + 3];
    }
  }

  for (const star of stars) {
    const level = STAR_LEVELS[Math.floor((Math.sin(t * star.speed + star.phase) + 1) * 1.99)], i = star.at * 4;
    o[i] = d[i] * level;
    o[i + 1] = d[i + 1] * level;
    o[i + 2] = d[i + 2] * level;
  }
  for (const p of signals) {
    const level = (t * 0.7 + p * 0.37) % 1 < 0.3 ? 1 : 0.2, i = p * 4;
    o[i] = d[i] * level;
    o[i + 1] = d[i + 1] * level;
    o[i + 2] = d[i + 2] * level;
  }
}

/// The few lights a star twinkles between, as pixel art does.
const STAR_LEVELS = [0.3, 0.65, 1, 1];
