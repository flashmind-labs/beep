// A drawing in progress: its strokes, undo and the area they cover. No DOM here.
import { getStroke } from "perfect-freehand";
import { createStore } from "zustand";

/// Where a pen was, in the paper's units, and how hard it pressed, 0 to 1.
export type Point = readonly [x: number, y: number, pressure: number];
export type Tool = "pen" | "eraser";

export interface Stroke {
  tool: Tool;
  color: string;
  size: number;
  /// Whether the pen measured its pressure; a finger and a mouse do not.
  pressed: boolean;
  points: readonly Point[];
}

export interface Size { width: number; height: number }
export interface Box extends Size { x: number; y: number }

export const PAPER = "#ffffff";
export const COLORS = [
  { name: "Black", value: "#1b1f1d" }, { name: "Red", value: "#e03131" }, { name: "Blue", value: "#1971c2" }, { name: "Green", value: "#2f9e44" }, { name: "Orange", value: "#f08c00" },
] as const;
export const SIZES = [{ name: "Thin", value: 4 }, { name: "Medium", value: 8 }, { name: "Thick", value: 16 }] as const;
/// An eraser is wider than the pen it replaces.
const ERASER_SCALE = 4;

type Strokes = readonly Stroke[];
interface Drawing {
  strokes: Strokes;
  /// What the drawing was before each change, and what each undo took back.
  past: readonly Strokes[];
  future: readonly Strokes[];
}

const EMPTY: Drawing = { strokes: [], past: [], future: [] };

/// The drawing, kept while its page is closed until it is sent or cleared.
export const drawing = createStore<Drawing>(() => EMPTY);

const change = (strokes: Strokes) => drawing.setState(was => ({ strokes, past: [...was.past, was.strokes], future: [] }));
export const addStroke = (stroke: Stroke) => change([...drawing.getState().strokes, stroke]);
export const clearDrawing = () => { if (drawing.getState().strokes.length) change([]); };
export const forgetDrawing = () => drawing.setState(EMPTY);

export function undo() {
  const { strokes, past, future } = drawing.getState(), before = past.at(-1);
  if (before) drawing.setState({ strokes: before, past: past.slice(0, -1), future: [strokes, ...future] });
}

export function redo() {
  const { strokes, past, future } = drawing.getState(), [after, ...rest] = future;
  if (after) drawing.setState({ strokes: after, past: [...past, strokes], future: rest });
}

const strokeWidth = ({ tool, size }: Stroke) => tool === "eraser" ? size * ERASER_SCALE : size;

/// The outline of `stroke`, to fill.
export function outline(stroke: Stroke): number[][] {
  return getStroke(stroke.points.map(point => [...point]), {
    size: strokeWidth(stroke), thinning: stroke.tool === "eraser" ? 0 : .5, smoothing: .5, streamline: .4, simulatePressure: !stroke.pressed, last: true,
  });
}

/// The area the pen covered, or null when nothing is drawn.
export function inkBounds(strokes: Strokes): Box | null {
  let left = Infinity, top = Infinity, right = -Infinity, bottom = -Infinity;
  for (const stroke of strokes) {
    if (stroke.tool === "eraser") continue;
    const half = strokeWidth(stroke) / 2;
    for (const [x, y] of stroke.points) {
      left = Math.min(left, x - half); right = Math.max(right, x + half);
      top = Math.min(top, y - half); bottom = Math.max(bottom, y + half);
    }
  }
  return left === Infinity ? null : { x: left, y: top, width: right - left, height: bottom - top };
}

/// How much smaller the drawing shows so that all of it fits `paper`, which
/// shrinks when a phone folds or a window narrows.
export function fitScale(strokes: Strokes, paper: Size): number {
  const ink = inkBounds(strokes);
  if (!ink) return 1;
  return Math.min(1, paper.width / Math.max(1, ink.x + ink.width), paper.height / Math.max(1, ink.y + ink.height));
}

const MARGIN = 24;
/// A small sketch keeps some paper around it rather than filling the picture.
const LEAST = 240;

/// The part of the paper to send: what is drawn, with a margin.
export function sentArea(strokes: Strokes): Box | null {
  const ink = inkBounds(strokes);
  if (!ink) return null;
  const width = Math.max(LEAST, ink.width + 2 * MARGIN), height = Math.max(LEAST, ink.height + 2 * MARGIN);
  return { x: ink.x + ink.width / 2 - width / 2, y: ink.y + ink.height / 2 - height / 2, width, height };
}
