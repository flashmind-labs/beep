// Scenes painted in short brush strokes, after Monet: a sunrise over a
// harbour ("Impression, Sunrise"), the dawn haze of its sky alone, haystacks at dusk, the lily
// pond under its footbridge and Parliament in the evening fog. Each is an SVG file in `scenes/`,
// drawn in any vector editor; the strokes take their colours from it. In a scene's file:
// - `class="glint"`: shown only in the strokes that catch the light.
// - `class="ink"`, on a child of the root: drawn sharp over the strokes.
// - `class="above"`, on a child of the root: shown only above `data-level`.
// - `data-level` on the root: where water or open ground begins, down the height (0 to 1).
//   Strokes lie level below it and rows sway widest there.
// - `preserveAspectRatio="none"` on the root stretches it to the canvas instead of cropping it.
// A scene lands pixel by pixel once after the app opens. From then on it stays alive while it
// is on screen: at each beat its rows of pixels sway, most on water and open ground, and a
// few short runs of them take a new light, and each has its own life too: the sun's path
// glitters, its glow breathes, fog drifts, flowers breathe on the pond and a bird crosses now
// and then. A project board's horizon is pixel art in `scenes/` that lands pixel by pixel, then its lights flicker, its water ripples,
// its mist drifts, its stars twinkle and its red signal lights blink. The dawn haze lies behind
// lists and stays still, and with Reduce motion on every scene is drawn finished and still.
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { onFocusChange, onShownChange, pageShown, windowFocused } from "./active.ts";
import { useMobileLayout } from "./kit.tsx";
import haystacks from "./scenes/haystacks.svg";
import haze from "./scenes/haze.svg";
import lilies from "./scenes/lilies.svg";
import parliament from "./scenes/parliament.svg";
import sunrise from "./scenes/sunrise.svg";

/// The sunrise, behind the first run.
export function SunriseArt() {
  return <PaintedArt scene="sunrise" />;
}

/// The dawn haze, which lands pixel by pixel the first time it shows.
export function HazeArt() {
  return <PaintedArt scene="haze" />;
}

/// The day's painting: the sunrise, the haystacks, the lily pond and Parliament take a day each.
/// The day is read when the screen opens, so a painting on show never changes. `quick` lands
/// it in a blink, for a screen opened to type in.
export function DailyArt({ quick = false }: { quick?: boolean }) {
  const [scene] = useState(() => ofTheDay(DAILY));
  return <PaintedArt scene={scene} quick={quick} />;
}

/// An empty screen: the day's painting, with what to do next on a card over its quiet side.
export function PaintedEmpty({ children }: { children: ReactNode }) {
  return <div className="painted-empty"><DailyArt /><div className="cc-panel cc-empty">{children}</div></div>;
}

type Scene = "sunrise" | "haze" | "haystacks" | "lilies" | "parliament";
const DAILY: readonly Scene[] = ["sunrise", "haystacks", "lilies", "parliament"];
const RAIL_SCENES = ["sunrise", "haystacks", "lilies", "parliament", "wanderer"] as const;
const HORIZON_SCENES = ["harbor", "observatory", "station", "hut", "cabin", "canal", "desert", "cliff", "windmill", "village", "rooftops", "campfire", "bridge"] as const;

/// One of these scenes a day, by this computer's date.
function ofTheDay<T>(scenes: readonly T[]): T {
  return scenes[Math.floor((Date.now() - new Date().getTimezoneOffset() * 60_000) / 86_400_000) % scenes.length];
}

export type HorizonDensity = "sparse" | "light" | "busy";

function projectHash(project: string): number {
  return [...project].reduce((hash, char) => (hash * 31 + char.charCodeAt(0)) >>> 0, 7);
}

/// The scene a project keeps, on its board and in lists.
const horizonOf = (project: string) => HORIZON_SCENES[projectHash(project) % HORIZON_SCENES.length];

/// A project's own portrait pixel art in the sidebar rail, picked by its name so projects differ
/// and each keeps the same one. Dissolves in once per launch on the GPU and stays still so session
/// windows remain idle.
export function ProjectArt({ project }: { project: string }) {
  const scene = RAIL_SCENES[projectHash(project) % RAIL_SCENES.length];
  const canvas = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => {
    const target = canvas.current;
    if (!target) return;

    let art: ImageData | null = null, uploaded = false, gone = false;
    const still = reducedMotion();
    const glView = initHorizonGl(target);
    const fallback = glView ? null : target.getContext("2d");
    const loop = sceneLoop(target, now => {
      if (!art) return "rest";
      if (!glView) {
        fallback?.putImageData(art, 0, 0);
        return "rest";
      }
      if (!uploaded) {
        uploadHorizon(glView, art, null);
        uploaded = true;
      }
      const begun = railBegan.get(scene) ?? beginRail(scene, now);
      const done = still ? 1 : Math.min(1, (now - begun) / RAIL_LAND_MS);
      const reach = done < 1 ? landed(done) : 3;
      drawHorizonGl(glView, art.width, art.height, 9999, now, reach, null);

      return done < 1 ? "paint" : "rest";
    });
    void loadRail(scene).then(loaded => {
      if (gone || !loaded) return;
      art = loaded;
      loop.restart();
    });

    return () => {
      gone = true;
      loop.dispose();
      glView?.dispose();
    };
  }, [scene]);

  return <canvas ref={canvas} className={`painted-art ${scene}`} width={RAIL_W} height={RAIL_H} aria-hidden="true" />;
}

/// A project board's pixel-art horizon floor, picked by its name so each project keeps its own scene.
/// The first time it shows after the app opens it dissolves in pixel by pixel; then it lives on the
/// GPU while it is on screen.
export function HorizonArt({ project, density }: { project: string; density: HorizonDensity }) {
  const scene = horizonOf(project);
  const canvas = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => {
    const target = canvas.current;
    if (!target) return;

    let art: HorizonScene | null = null, uploaded = false, life: HorizonLife | null = null, gone = false;
    const still = reducedMotion();
    const glView = initHorizonGl(target);
    const fallback = glView ? null : target.getContext("2d");
    const loop = sceneLoop(target, now => {
      if (!art) return "rest";
      if (!glView) {
        fallback?.putImageData(art.base, 0, 0);
        return "rest";
      }
      if (!uploaded) {
        uploadHorizon(glView, art.base, art.mask);
        uploaded = true;
      }
      const begun = horizonBegan.get(scene) ?? beginHorizon(scene, now);
      const done = still ? 1 : Math.min(1, (now - begun) / LAND_MS);

      if (done < 1) {
        drawHorizonGl(glView, HORIZON_W, HORIZON_H, art.water, now, landed(done), null);
        return "paint";
      }
      if (still) {
        drawHorizonGl(glView, HORIZON_W, HORIZON_H, art.water, now, 3, null);
        return "rest";
      }
      life ??= liveHorizon(now);

      return liveHorizonFrame(glView, art, life, now);
    });
    void loadHorizon(scene).then(loaded => {
      if (gone || !loaded) return;
      art = loaded;
      loop.restart();
    });

    return () => {
      gone = true;
      loop.dispose();
      glView?.dispose();
    };
  }, [scene]);

  return <div className={`horizon-art ${scene}`} data-density={density} aria-hidden="true">
    <canvas ref={canvas} width={HORIZON_W} height={HORIZON_H} />
  </div>;
}

/// The same scene, still and small, for a list of projects.
export function ProjectScene({ project }: { project: string }) {
  return <StillScene scene={horizonOf(project)} className="pj-scene" />;
}

/// A still scene along the foot of a desktop's page, behind what it lists: the project's own, or the day's.
export function SceneFloor({ project }: { project: string | null }) {
  return useMobileLayout() ? null : <div className="scene-floor"><StillScene scene={project === null ? ofTheDay(HORIZON_SCENES) : horizonOf(project)} className="floor-scene" /></div>;
}

function StillScene({ scene, className }: { scene: Horizon; className: string }) {
  const [picture, setPicture] = useState<{ scene: Horizon; url: string } | null>(null);
  useLayoutEffect(() => {
    let gone = false;
    void loadPicture(scene).then(url => { if (!gone && url) setPicture({ scene, url }); });
    return () => { gone = true; };
  }, [scene]);

  return picture?.scene === scene ? <img className={`${className} ${scene}`} src={picture.url} alt="" aria-hidden="true" draggable={false} /> : null;
}

/// When each scene began to land and how long it takes. A scene drawn again, on another
/// screen or after a resize, goes on from there instead of starting over; once shown `quick`, it
/// keeps that pace.
const began = new Map<Scene, { at: number; ms: number }>();

function PaintedArt({ scene, quick = false }: { scene: Scene; quick?: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => {
    const target = canvas.current;
    if (!target) return;

    // `life` is the finished painting, kept to move it; it is dropped when the strokes are laid again.
    // `picture` is the scene's SVG drawn at the canvas's size; nothing is painted before it.
    // `landing` is the painting whole, while its pixels land.
    let strokes: Stroke[] = [], landing: Landing | null = null, last = 0, life: Life | null = null, glLife: GlLife | null = null, picture: Picture | null = null, gone = false;
    const still = reducedMotion();
    const alive = !still && scene !== "haze";
    const glView = alive ? initGl(target) : null;
    const stage = glView ? document.createElement("canvas") : target;
    const loop = sceneLoop(target, now => {
      if (!picture) return "rest";
      const start = began.get(scene) ?? { at: now, ms: LAND_MS };
      if (quick) start.ms = QUICK_LAND_MS;
      began.set(scene, start);
      const done = still ? 1 : Math.min(1, (now - start.at) / start.ms);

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
        if (!landing) {
          draw(stage, strokes, picture, target.clientWidth, target.clientHeight);
          landing = holdLanding(stage);
        }
        if (landing) land(stage, landing, done);
        if (done === 1) landing = null;
        if (glView) {
          if (done === 1) {
            glLife = holdGl(glView, stage, scene, picture, now);
            if (glLife) beatGl(glLife, now);
            else presentGl(glView, stage);
          } else {
            presentGl(glView, stage);
          }
        } else if (done === 1 && alive) {
          life = hold(target, picture);
        }
      }

      if (glLife || life) return "beat";
      return done < 1 ? "paint" : "rest";
    });

    const resized = new ResizeObserver(() => {
      const width = target.clientWidth, height = target.clientHeight;
      life = null;
      glLife = null;
      landing = null;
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
  }, [scene, quick]);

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
function sceneLoop(target: HTMLCanvasElement, step: (now: number) => Next) {
  let frame = 0, timer = 0, seen = false, pending = false;
  const canDraw = () => pending && seen && windowFocused() && pageShown() && !target.closest("[inert], [hidden]");
  const stop = () => {
    if (frame) { cancelAnimationFrame(frame); frame = 0; }
    if (timer) { window.clearTimeout(timer); timer = 0; }
  };
  const run = (now: number) => {
    frame = 0;
    if (!canDraw()) return;
    const next = step(now);
    pending = next !== "rest";

    if (next === "paint") frame = requestAnimationFrame(run);
    else if (pending) timer = window.setTimeout(() => {
      timer = 0;
      sync();
    }, next === "meteor" ? METEOR_FRAME_MS : BEAT_MS);
  };
  function sync() {
    if (!canDraw()) stop();
    else if (!frame && !timer) frame = requestAnimationFrame(run);
  }

  // A canvas touching the scroller's edge can intersect with zero area.
  const watch = typeof IntersectionObserver !== "undefined" ? new IntersectionObserver(entries => {
    seen = entries[entries.length - 1].intersectionRatio > 0;
    sync();
  }, { threshold: [0, 0.001] }) : null;
  seen = watch === null;
  watch?.observe(target);
  const unwatchFocus = onFocusChange(sync);
  const unwatchShown = onShownChange(sync);
  // A rail can become inert without changing its size or intersection.
  const attrs = typeof MutationObserver !== "undefined" ? new MutationObserver(sync) : null;
  for (let parent = target.parentElement; parent; parent = parent.parentElement) {
    attrs?.observe(parent, { attributes: true, attributeFilter: ["inert", "hidden"] });
  }

  return {
    restart() {
      pending = true;
      stop();
      sync();
    },
    dispose() {
      pending = false;
      watch?.disconnect();
      attrs?.disconnect();
      unwatchFocus();
      unwatchShown();
      stop();
    },
  };
}

/// How long a scene takes to land, how long behind a new conversation, and the time between two painted frames.
const LAND_MS = 2600, QUICK_LAND_MS = 600, FRAME_MS = 33;
/// A living painting: the time between two beats, the share of its pixels that take a new light at
/// each, the longest run that changes together and how far its light moves either way.
const BEAT_MS = 1000, METEOR_FRAME_MS = 100, BEAT_SHARE = 0.03, RUN = 4, SWING = 0.13;
/// How far a row sways to either side, in painted pixels: everywhere, and at the near edge of water
/// and open ground, where the waves are widest.
const SWAY = 1.1, SWAY_NEAR = 3;
/// The brush of each scene. The haze is a narrow picture and the others have small shapes: they take a finer one.
const BRUSH: Record<Scene, number> = { sunrise: 1, haze: 0.55, haystacks: 0.65, lilies: 0.7, parliament: 0.65 };
/// The side of one painted pixel in CSS pixels: the scenes are painted in blocks.
const PIXEL = 4;
const FILES: Record<Scene, string> = { sunrise, haze, haystacks, lilies, parliament };

type Rgb = readonly [number, number, number];
/// One brush stroke: its middle, size and tilt, and the chance values that
/// shift its colour (`tint`) and decide whether it catches the light (`glint`).
interface Stroke { x: number; y: number; length: number; width: number; tilt: number; tint: number; glint: number }

/// A scene's file decoded once in each of its layers: with its glints and without, what shows
/// only above the level and what is drawn sharp, and the root's settings.
interface Layers { lit: HTMLImageElement; plain: HTMLImageElement; above: HTMLImageElement | null; ink: HTMLImageElement | null; stretch: boolean; level: number }
/// The layers drawn at a canvas's size.
interface Picture { lit: ImageData; plain: ImageData; above: ImageData | null; ink: HTMLCanvasElement | null; level: number }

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
  const [lit, plain, above, ink] = await Promise.all([
    variant(root, ".ink, .above { display: none }"),
    variant(root, ".ink, .above, .glint { display: none }"),
    only(root, "above"),
    only(root, "ink"),
  ]);
  return { lit, plain, above, ink, stretch: root.getAttribute("preserveAspectRatio") === "none", level: numberOf(root, "data-level", 1) };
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
    above: layers.above && pixels(layers.above),
    ink: layers.ink && canvasOf(layers.ink),
    level: layers.level,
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

/// The colour of a picture at a point (both from 0 to 1).
function colourAt(picture: Picture, u: number, v: number, glint: number): Rgb {
  const base = glint > 0.5 ? picture.lit : picture.plain, i = at(base, u, v);
  const colour: Rgb = [base.data[i], base.data[i + 1], base.data[i + 2]];
  if (!picture.above || v >= picture.level) return colour;

  const j = at(picture.above, u, v), over = picture.above.data, a = over[j + 3] / 255;
  return [colour[0] + (over[j] - colour[0]) * a, colour[1] + (over[j + 1] - colour[1]) * a, colour[2] + (over[j + 2] - colour[2]) * a];
}

/// Where a point (both from 0 to 1) is in the pixels of an image.
function at(data: ImageData, u: number, v: number): number {
  const x = Math.min(data.width - 1, Math.max(0, Math.floor(u * data.width))), y = Math.min(data.height - 1, Math.max(0, Math.floor(v * data.height)));
  return (y * data.width + x) * 4;
}

function draw(target: HTMLCanvasElement, strokes: Stroke[], picture: Picture, width: number, height: number) {
  const context = target.getContext("2d");
  if (!context || !width || !height) return;

  const scale = 1 / PIXEL;
  if (target.width !== Math.round(width * scale) || target.height !== Math.round(height * scale)) {
    target.width = Math.round(width * scale);
    target.height = Math.round(height * scale);
  }
  context.setTransform(scale, 0, 0, scale, 0, 0);
  context.lineCap = "round";

  const light = picture.above ? 1 : 0.95;
  const paint = (colour: Rgb, shade: number) => `rgb(${Math.round(colour[0] * shade)},${Math.round(colour[1] * shade)},${Math.round(colour[2] * shade)})`;

  // An underpainting, so no gap between strokes shows the page.
  for (let y = 0; y < height; y += 6) {
    context.fillStyle = paint(colourAt(picture, 0.05, y / height, 0), light * 0.8);
    context.fillRect(0, y, width, 6);
  }

  for (const s of strokes) {
    const dx = Math.cos(s.tilt) * s.length / 2, dy = Math.sin(s.tilt) * s.length / 2;
    context.strokeStyle = paint(colourAt(picture, s.x / width, s.y / height, s.glint), light * (0.86 + s.tint * 0.28));
    context.lineWidth = s.width;
    context.beginPath();
    context.moveTo(s.x - dx, s.y - dy);
    context.lineTo(s.x + dx, s.y + dy);
    context.stroke();
  }

  if (picture.ink) context.drawImage(picture.ink, 0, 0, width, height);
}

/// How much of a scene has landed when `done` of its time has passed: slow, then fast, then slow.
const landed = (done: number) => done * done * (3 - 2 * done);

/// A whole painting while its pixels land: its pixels and when each lands (0 to 1), by chance and
/// slightly bottom first, as the horizon's shader has it.
interface Landing { whole: ImageData; at: Float32Array }

function holdLanding(target: HTMLCanvasElement): Landing | null {
  const { width, height } = target;
  const whole = width && height ? target.getContext("2d")?.getImageData(0, 0, width, height) : null;
  if (!whole) return null;

  const next = sequence(7);
  return { whole, at: Float32Array.from({ length: width * height }, (_, i) => 0.72 * next() + 0.28 * (1 - Math.floor(i / width) / height)) };
}

/// Shows the pixels that have landed, each flashing bright as it does.
function land(target: HTMLCanvasElement, { whole, at }: Landing, done: number) {
  const context = target.getContext("2d");
  if (!context || done === 1) {
    context?.putImageData(whole, 0, 0);
    return;
  }

  const frame = new ImageData(whole.width, whole.height), reach = landed(done);
  for (let p = 0; p < at.length; p++) {
    if (at[p] > reach) continue;
    const i = p * 4, light = reach - at[p] < 0.035 ? 1.7 : 1;
    frame.data[i] = whole.data[i] * light;
    frame.data[i + 1] = whole.data[i + 1] * light;
    frame.data[i + 2] = whole.data[i + 2] * light;
    frame.data[i + 3] = whole.data[i + 3];
  }
  context.putImageData(frame, 0, 0);
}

/// A finished painting kept to move it: its own pixels, the ones on the canvas, each pixel's light
/// (128 is its own) and how far each row sways.
interface Life { base: Uint8ClampedArray; live: ImageData; glow: Uint8Array; reach: Float32Array }

function hold(target: HTMLCanvasElement, picture: Picture): Life | null {
  const context = target.getContext("2d"), width = target.width, height = target.height;
  if (!context || !width || !height) return null;

  const base = context.getImageData(0, 0, width, height).data;
  // Waves widen toward the viewer from where the water or the ground begins.
  let shore = height;
  for (let y = height - 1; y >= 0 && y / height > picture.level; y--) shore = y;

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

/// Compiles a full-screen quad program and prepares its vertex buffer.
function createQuadProgram(canvas: HTMLCanvasElement, fragSrc: string): { gl: WebGLRenderingContext; program: WebGLProgram; buffer: WebGLBuffer } | null {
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
  const vert = compile(gl.VERTEX_SHADER, VERT_SRC), frag = compile(gl.FRAGMENT_SHADER, fragSrc);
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

  const buffer = gl.createBuffer();
  if (!buffer) {
    gl.deleteProgram(program);
    return null;
  }
  gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  gl.useProgram(program);
  const pos = gl.getAttribLocation(program, "a_pos");
  gl.enableVertexAttribArray(pos);
  gl.vertexAttribPointer(pos, 2, gl.FLOAT, false, 0, 0);

  return { gl, program, buffer };
}

function makeNearestTexture(gl: WebGLRenderingContext): WebGLTexture | null {
  const texture = gl.createTexture();
  if (!texture) return null;
  gl.bindTexture(gl.TEXTURE_2D, texture);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
  return texture;
}

/// GPU quad for living paintings; null when WebGL is unavailable (e.g. headless DOM tests).
function initGl(canvas: HTMLCanvasElement): GlView | null {
  const quad = createQuadProgram(canvas, FRAG_SRC);
  if (!quad) return null;
  const { gl, program, buffer } = quad;
  const texture = makeNearestTexture(gl);
  if (!texture) {
    gl.deleteBuffer(buffer);
    gl.deleteProgram(program);
    return null;
  }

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
  for (let y = height - 1; y >= 0 && y / height > picture.level; y--) shore = y;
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

/// A horizon's native pixel-art size, how long it takes to dissolve in, and shooting star parameters.
const HORIZON_W = 640, HORIZON_H = 360;
const METEOR_SPEED = 52, METEOR_TAIL = 12, METEOR_MS = 1600;

/// Each horizon SVG loads in its own lazy bundle chunk on first use.
const HORIZON_LOADERS: Record<Horizon, () => Promise<{ default: string }>> = {
  harbor: () => import("./scenes/harbor.svg"),
  observatory: () => import("./scenes/observatory.svg"),
  station: () => import("./scenes/station.svg"),
  hut: () => import("./scenes/hut.svg"),
  cabin: () => import("./scenes/cabin.svg"),
  canal: () => import("./scenes/canal.svg"),
  desert: () => import("./scenes/desert.svg"),
  cliff: () => import("./scenes/cliff.svg"),
  windmill: () => import("./scenes/windmill.svg"),
  village: () => import("./scenes/village.svg"),
  rooftops: () => import("./scenes/rooftops.svg"),
  campfire: () => import("./scenes/campfire.svg"),
  bridge: () => import("./scenes/bridge.svg"),
};

/// When each horizon began to land, so it dissolves in once after the app opens.
const horizonBegan = new Map<Horizon, number>();

function beginHorizon(scene: Horizon, now: number) {
  horizonBegan.set(scene, now);
  return now;
}

/// A studied horizon SVG: its RGBA base pixels, packed animation mask (R=lamp group, G=star seed,
/// B=bit flags for water/mist/signal/open-sky), rows of sky, and shoreline row (9999 when none).
interface HorizonScene { base: ImageData; mask: ImageData; sky: number; water: number }

const horizons = new Map<Horizon, Promise<HorizonScene | null>>();

/// Loads and studies a horizon SVG on first use. Null when the browser cannot draw its file.
function loadHorizon(scene: Horizon): Promise<HorizonScene | null> {
  const known = horizons.get(scene);
  if (known) return known;

  const studied = HORIZON_LOADERS[scene]().then(mod => studyHorizon(mod.default)).catch(() => null);
  horizons.set(scene, studied);
  return studied;
}

async function studyHorizon(svg: string): Promise<HorizonScene | null> {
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
  const [whole, lamps, stars, signals, mists] = (await Promise.all([
    variant(root, ""),
    only(root, "lamp"),
    only(root, "star"),
    only(root, "signal"),
    only(root, "mist"),
  ])).map(pixelsOf);

  const count = HORIZON_W * HORIZON_H, lampAt = (p: number) => lamps.data[p * 4 + 3] > 0;
  // Connected lamp patches flicker together as one light source.
  const group = new Int32Array(count).fill(-1);
  let groups = 0;
  for (let p = 0; p < count; p++) {
    if (group[p] !== -1 || !lampAt(p)) continue;
    group[p] = groups;
    const stack = [p];
    for (let q = stack.pop(); q !== undefined; q = stack.pop()) {
      const x = q % HORIZON_W, y = (q - x) / HORIZON_W;
      for (let dy = -1; dy <= 1; dy++) for (let dx = -1; dx <= 1; dx++) {
        const nx = x + dx, ny = y + dy, n = ny * HORIZON_W + nx;
        if (nx < 0 || ny < 0 || nx >= HORIZON_W || ny >= HORIZON_H || group[n] !== -1 || !lampAt(n)) continue;
        group[n] = groups;
        stack.push(n);
      }
    }
    groups++;
  }

  const sky = numberOf(root, "data-sky", HORIZON_H / 2);
  const waterAttr = numberOf(root, "data-water", -1);
  const water = waterAttr < 0 ? 9999 : waterAttr;
  const mask = new ImageData(HORIZON_W, HORIZON_H), md = mask.data, wd = whole.data;
  let starCount = 0;
  for (let y = 0, p = 0; y < HORIZON_H; y++) {
    for (let x = 0; x < HORIZON_W; x++, p++) {
      const i = p * 4;
      md[i] = group[p] !== -1 ? ((group[p] * 37) % 253) + 1 : 0;
      md[i + 1] = stars.data[i + 3] > 0 ? ((++starCount * 53) % 253) + 1 : 0;
      let flags = 0;
      if (y >= water) flags |= 128;
      if (mists.data[i + 3] > 0) flags |= 64;
      if (signals.data[i + 3] > 0) flags |= 32;
      if (y < sky && wd[i + 3] === 0) flags |= 16;
      md[i + 2] = flags;
      md[i + 3] = 255;
    }
  }

  return { base: whole, mask, sky, water };
}

interface HorizonGlView {
  gl: WebGLRenderingContext;
  program: WebGLProgram;
  baseTex: WebGLTexture;
  maskTex: WebGLTexture;
  buffer: WebGLBuffer;
  uTex: WebGLUniformLocation | null;
  uMask: WebGLUniformLocation | null;
  uSize: WebGLUniformLocation | null;
  uWater: WebGLUniformLocation | null;
  uTime: WebGLUniformLocation | null;
  uLand: WebGLUniformLocation | null;
  uMeteor: WebGLUniformLocation | null;
  dispose(): void;
}

const HORIZON_FRAG_SRC = `
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
varying vec2 v_uv;
uniform sampler2D u_tex;
uniform sampler2D u_mask;
uniform vec2 u_size;
uniform float u_water;
uniform float u_time;
uniform float u_land;
uniform vec4 u_meteor;

float hash(vec2 p) {
  return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453);
}

void main() {
  vec2 px = floor(v_uv * u_size);
  vec2 sampleUv = (px + 0.5) / u_size;

  // Still / reduced motion: draw exact pixel art unchanged.
  if (u_land > 2.5) {
    gl_FragColor = texture2D(u_tex, sampleUv);
    return;
  }

  // Landing animation: each pixel dissolves in (slightly bottom-first), flashing bright as it lands.
  if (u_land < 1.5) {
    float at = 0.72 * hash(px) + 0.28 * (1.0 - px.y / u_size.y);
    if (at > u_land) {
      gl_FragColor = vec4(0.0);
      return;
    }
    vec4 base = texture2D(u_tex, sampleUv);
    float fresh = (u_land - at) < 0.035 ? 1.7 : 1.0;
    gl_FragColor = vec4(clamp(base.rgb * fresh, 0.0, 1.0), base.a);
    return;
  }

  vec4 mask = texture2D(u_mask, sampleUv);
  float b = floor(mask.b * 255.0 + 0.5);
  bool isWater = b >= 128.0; if (isWater) b -= 128.0;
  bool isMist  = b >= 64.0;  if (isMist)  b -= 64.0;
  bool isSig   = b >= 32.0;  if (isSig)   b -= 32.0;
  bool isSky   = b >= 16.0;

  float light = 1.0;
  if (isWater) {
    float depth = clamp((px.y - u_water) / 60.0, 0.0, 1.0);
    float shift = floor((1.0 + 2.6 * depth) * sin(px.y * 0.45 + u_time * 2.4) + 0.8 * sin(px.y * 0.15 - u_time * 1.1) + 0.5);
    float sx = clamp(px.x + shift, 0.0, u_size.x - 1.0);
    vec2 suv = vec2((sx + 0.5) / u_size.x, (px.y + 0.5) / u_size.y);
    sampleUv = suv;
    mask = texture2D(u_mask, suv);
    float sb = floor(mask.b * 255.0 + 0.5);
    if (sb >= 128.0) sb -= 128.0;
    isMist = sb >= 64.0; if (isMist) sb -= 64.0;
    isSig  = sb >= 32.0; if (isSig)  sb -= 32.0;
    isSky  = sb >= 16.0;
    vec2 gcell = vec2(floor(px.x / 5.0), px.y);
    float gtick = floor(u_time + hash(gcell) * 16.0);
    float gval = hash(gcell + gtick * 0.31);
    if (gval > 0.965) light *= 1.24;
    else if (gval < 0.04) light *= 0.86;
  }

  vec4 base = texture2D(u_tex, sampleUv);

  // Connected lamp patches breathe gently and occasionally dip as one.
  if (mask.r > 0.002) {
    float groupId = floor(mask.r * 255.0 + 0.5);
    float gseed = hash(vec2(groupId, 13.7));
    float stepT = floor(u_time + gseed * 12.0);
    float dip = hash(vec2(groupId, stepT)) < 0.03 ? 0.65 : 1.0;
    float drift = 0.92 + 0.14 * sin(u_time * (0.9 + gseed * 1.1) + gseed * 6.28318);
    light *= dip * drift;
  }

  // Valley mist drifts in soft stepped luminance waves.
  if (isMist) {
    float wave = sin(px.x * 0.022 - u_time * 0.35 + sin(px.y * 0.075 + u_time * 0.2) * 2.0)
               * sin(px.x * 0.007 + px.y * 0.025 + u_time * 0.22);
    light *= 1.0 + floor(wave * 4.0 + 0.5) * 0.035;
  }

  // Stars twinkle through crisp pixel-art steps.
  if (mask.g > 0.002) {
    float sseed = hash(vec2(floor(mask.g * 255.0 + 0.5), 7.3));
    float speed = 0.6 + sseed * 1.8;
    float phase = fract(sseed * 17.3) * 6.28318;
    float slot = floor((sin(u_time * speed + phase) + 1.0) * 1.99);
    light *= slot < 0.5 ? 0.35 : (slot < 1.5 ? 0.7 : 1.0);
  }

  // Warning and railway signal beacons blink cleanly.
  if (isSig) {
    light *= fract(u_time * 0.7) < 0.32 ? 1.12 : 0.22;
  }

  vec3 colour = clamp(base.rgb * light, 0.0, 1.0);
  float alpha = base.a;

  // Shooting star glides across open transparent sky behind silhouettes.
  if (u_meteor.w > 0.5 && isSky) {
    vec2 mp = px - u_meteor.xy;
    vec2 dir = normalize(vec2(1.0, -0.4));
    float along = dot(mp, dir);
    float perp = abs(mp.x * dir.y - mp.y * dir.x);
    if (along >= 0.0 && along < ${METEOR_TAIL.toFixed(1)} && perp < 0.75) {
      float m = clamp((1.0 - along / ${METEOR_TAIL.toFixed(1)}) * u_meteor.z, 0.0, 1.0);
      colour = mix(colour, vec3(0.86, 0.90, 0.96), m);
      alpha = max(alpha, m);
    }
  }

  gl_FragColor = vec4(colour, alpha);
}`;

function initHorizonGl(canvas: HTMLCanvasElement): HorizonGlView | null {
  const quad = createQuadProgram(canvas, HORIZON_FRAG_SRC);
  if (!quad) return null;
  const { gl, program, buffer } = quad;
  const baseTex = makeNearestTexture(gl), maskTex = makeNearestTexture(gl);
  if (!baseTex || !maskTex) {
    if (baseTex) gl.deleteTexture(baseTex);
    if (maskTex) gl.deleteTexture(maskTex);
    gl.deleteBuffer(buffer);
    gl.deleteProgram(program);
    return null;
  }

  return {
    gl, program, baseTex, maskTex, buffer,
    uTex: gl.getUniformLocation(program, "u_tex"),
    uMask: gl.getUniformLocation(program, "u_mask"),
    uSize: gl.getUniformLocation(program, "u_size"),
    uWater: gl.getUniformLocation(program, "u_water"),
    uTime: gl.getUniformLocation(program, "u_time"),
    uLand: gl.getUniformLocation(program, "u_land"),
    uMeteor: gl.getUniformLocation(program, "u_meteor"),
    dispose() {
      gl.deleteTexture(baseTex);
      gl.deleteTexture(maskTex);
      gl.deleteBuffer(buffer);
      gl.deleteProgram(program);
    },
  };
}

type RailScene = (typeof RAIL_SCENES)[number];
const RAIL_W = 240, RAIL_H = 426, RAIL_LAND_MS = 2200;

/// Each rail portrait pixel-art SVG loads in its own lazy bundle chunk on first use.
const RAIL_LOADERS: Record<RailScene, () => Promise<{ default: string }>> = {
  sunrise: () => import("./scenes/rail-sunrise.svg"),
  haystacks: () => import("./scenes/rail-haystacks.svg"),
  lilies: () => import("./scenes/rail-lilies.svg"),
  parliament: () => import("./scenes/rail-parliament.svg"),
  wanderer: () => import("./scenes/rail-wanderer.svg"),
};

const railBegan = new Map<RailScene, number>();
function beginRail(scene: RailScene, now: number) {
  railBegan.set(scene, now);
  return now;
}

const railCache = new Map<RailScene, Promise<ImageData | null>>();

function loadRail(scene: RailScene): Promise<ImageData | null> {
  const known = railCache.get(scene);
  if (known) return known;

  const decoded = RAIL_LOADERS[scene]().then(async ({ default: svg }) =>
    (await drawn(svg, RAIL_W, RAIL_H)).getContext("2d")?.getImageData(0, 0, RAIL_W, RAIL_H) ?? null).catch(() => null);
  railCache.set(scene, decoded);
  return decoded;
}

/// An SVG file drawn whole on a canvas of this size.
async function drawn(svg: string, width: number, height: number) {
  const image = new Image(), canvas = document.createElement("canvas");
  image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
  await image.decode();
  canvas.width = width;
  canvas.height = height;
  canvas.getContext("2d", { willReadFrequently: true })?.drawImage(image, 0, 0, width, height);
  return canvas;
}

/// Each horizon as one picture, which every card that shows it shares.
const pictures = new Map<Horizon, Promise<string | null>>();

function loadPicture(scene: Horizon): Promise<string | null> {
  const known = pictures.get(scene);
  if (known) return known;

  const picture = HORIZON_LOADERS[scene]().then(async ({ default: svg }) => {
    const canvas = await drawn(svg, HORIZON_W, HORIZON_H);
    const blob = await new Promise<Blob | null>(done => canvas.toBlob(done));
    return blob && URL.createObjectURL(blob);
  }).catch(() => null);
  pictures.set(scene, picture);
  return picture;
}

const BLANK_PIXEL = new Uint8Array(4);

function uploadHorizon(view: HorizonGlView, base: ImageData, mask: ImageData | null) {
  const { gl, baseTex, maskTex } = view;
  gl.viewport(0, 0, base.width, base.height);
  gl.activeTexture(gl.TEXTURE0);
  gl.bindTexture(gl.TEXTURE_2D, baseTex);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, base);
  gl.activeTexture(gl.TEXTURE1);
  gl.bindTexture(gl.TEXTURE_2D, maskTex);
  if (mask) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, mask);
  else gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, BLANK_PIXEL);
}

interface MeteorState { x: number; y: number; since: number }
interface HorizonLife { beatTime: number; beaten: number; meteor: MeteorState | null; nextMeteor: number }

function liveHorizon(now: number): HorizonLife {
  return { beatTime: now, beaten: -Infinity, meteor: null, nextMeteor: now + 5000 + Math.random() * 10_000 };
}

function drawHorizonGl(
  view: HorizonGlView,
  width: number,
  height: number,
  water: number,
  timeMs: number,
  landReach: number,
  meteor: { x: number; y: number; fade: number } | null,
) {
  const { gl, program, baseTex, maskTex, uTex, uMask, uSize, uWater, uTime, uLand, uMeteor } = view;
  if (gl.isContextLost()) return;
  gl.useProgram(program);
  gl.activeTexture(gl.TEXTURE0);
  gl.bindTexture(gl.TEXTURE_2D, baseTex);
  gl.uniform1i(uTex, 0);
  gl.activeTexture(gl.TEXTURE1);
  gl.bindTexture(gl.TEXTURE_2D, maskTex);
  gl.uniform1i(uMask, 1);
  gl.uniform2f(uSize, width, height);
  gl.uniform1f(uWater, water);
  gl.uniform1f(uTime, timeMs / 1000 % 3600);
  gl.uniform1f(uLand, landReach);
  if (meteor) gl.uniform4f(uMeteor, meteor.x, meteor.y, meteor.fade, 1);
  else gl.uniform4f(uMeteor, 0, 0, 0, 0);
  gl.drawArrays(gl.TRIANGLES, 0, 3);
}

/// A living horizon's frame: advances beat time once per beat, and updates the shooting star at 10Hz while crossing.
function liveHorizonFrame(view: HorizonGlView, art: HorizonScene, life: HorizonLife, now: number): Next {
  if (now - life.beaten >= BEAT_MS * 0.8) {
    life.beatTime = now;
    life.beaten = now;
  }
  if (!life.meteor && now >= life.nextMeteor) {
    life.meteor = { x: 120 + Math.random() * 440, y: 8 + Math.random() * art.sky * 0.42, since: now };
  }
  const meteor = life.meteor;
  if (!meteor) {
    drawHorizonGl(view, HORIZON_W, HORIZON_H, art.water, life.beatTime, 2, null);
    return "beat";
  }

  const age = now - meteor.since;
  const run = age / 1000 * METEOR_SPEED;
  const fade = Math.max(0, Math.min(1, (METEOR_MS - age) / 400));
  drawHorizonGl(view, HORIZON_W, HORIZON_H, art.water, life.beatTime, 2, { x: meteor.x - run, y: meteor.y + run * 0.4, fade });
  if (age < METEOR_MS) return "meteor";

  life.meteor = null;
  life.nextMeteor = now + 12_000 + Math.random() * 18_000;
  return "beat";
}
