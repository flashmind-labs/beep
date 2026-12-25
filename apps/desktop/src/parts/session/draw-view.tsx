// The page a drawing is made on: white paper, pens, and the ways into a message.
import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent } from "react";
import { useStore } from "zustand";
import { bytesOf } from "../../stores/agentpane/media-state.ts";
import { windowHistory } from "../../stores/center/window-router.ts";
import { addStroke, clearDrawing, COLORS, drawing, fitScale, forgetDrawing, outline, PAPER, redo, sentArea, SIZES, undo, type Point, type Size, type Stroke, type Tool } from "../../stores/chat/draw-state.ts";
import { Icon } from "../../ui/icons.tsx";
import { Button, IconButton } from "../../ui/kit.tsx";
import { openSheet } from "../../ui/parts.tsx";
import { commandKey } from "../../ui/platform.ts";

/// The longest side of the picture sent, in pixels.
const PICTURE_SIDE = 1536;

/// Opens the drawing page over a composer. `attach` puts the picture in its message;
/// `send` sends the message with it at once. Either answers false when it did not take it.
export function openDrawing(attach: (files: File[]) => unknown, send: (files: File[]) => unknown) {
  const give = async (to: (files: File[]) => unknown) => {
    const made = drawing.getState(), picture = drawingFile(made.strokes);
    if (!picture) return;
    sheet.close();
    forgetDrawing();
    if (await to([picture]) === false && !drawing.getState().strokes.length) drawing.setState(made);
  };

  const sheet = openSheet("Draw", "dw-sheet", {
    scrim: "dw-scrim",
    onKey: event => {
      if (!commandKey(event)) return;
      const key = event.key.toLowerCase();
      if (key === "z") { if (event.shiftKey) redo(); else undo(); }
      else if (key === "enter") void give(send);
      else return;
      event.preventDefault();
      event.stopImmediatePropagation();
      return true;
    },
    onClose: () => unfollow(),
  });
  // Another page has another message field: a drawing never goes to a session opened under it.
  const unfollow = windowHistory.history.subscribe(sheet.close);
  sheet.render(<DrawPage close={sheet.close} add={() => void give(attach)} send={() => void give(send)} />);
}

/// The drawing as a picture, cropped to what is drawn; null when nothing is.
function drawingFile(strokes: readonly Stroke[]): File | null {
  const area = sentArea(strokes);
  if (!area) return null;
  const scale = Math.min(2, PICTURE_SIDE / Math.max(area.width, area.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(area.width * scale);
  canvas.height = Math.round(area.height * scale);
  const cx = canvas.getContext("2d");
  if (!cx) return null;

  cx.fillStyle = PAPER;
  cx.fillRect(0, 0, canvas.width, canvas.height);
  cx.setTransform(scale, 0, 0, scale, -area.x * scale, -area.y * scale);
  for (const stroke of strokes) paintStroke(cx, stroke);

  return new File([bytesOf(canvas.toDataURL("image/png").split(",")[1])], "Drawing.png", { type: "image/png" });
}

function DrawPage({ close, add, send }: { close(): void; add(): void; send(): void }) {
  const { strokes, past, future } = useStore(drawing);
  const [tool, setTool] = useState<Tool>("pen");
  const [color, setColor] = useState<string>(COLORS[0].value);
  const [size, setSize] = useState<number>(SIZES[1].value);
  const drawn = strokes.some(stroke => stroke.tool === "pen");

  return <>
    <header className="dw-head">
      <b>Draw</b>
      <IconButton icon="undo" label="Undo" look="quiet" disabled={!past.length} onClick={undo} />
      <IconButton icon="redo" label="Redo" look="quiet" disabled={!future.length} onClick={redo} />
      <IconButton icon="remove" label="Clear" look="quiet" disabled={!strokes.length} onClick={clearDrawing} />
      <IconButton icon="close" label="Close" look="quiet" onClick={close} />
    </header>
    <Paper strokes={strokes} pen={{ tool, color, size }} />
    <div className="dw-pens">
      <div role="group" aria-label="Color">
        {COLORS.map(({ name, value }) => <Button key={value} look="plain" className="dw-pen" aria-label={name} title={name} aria-pressed={tool === "pen" && color === value} onClick={() => { setTool("pen"); setColor(value); }}><i style={{ background: value }} /></Button>)}
        <Button look="plain" className="dw-pen" aria-label="Eraser" title="Eraser" aria-pressed={tool === "eraser"} onClick={() => setTool("eraser")}><Icon name="eraser" /></Button>
      </div>
      <div role="group" aria-label="Size">{SIZES.map(({ name, value }) => <Button key={value} look="plain" className="dw-pen" aria-label={name} title={name} aria-pressed={size === value} onClick={() => setSize(value)}><i className="dot" style={{ width: value, height: value }} /></Button>)}</div>
    </div>
    <footer className="dw-foot">
      <Button disabled={!drawn} onClick={add}>Add to message</Button>
      <Button look="primary" disabled={!drawn} onClick={send}>Send</Button>
    </footer>
  </>;
}

/// The paper. The strokes made are painted once under the one being drawn.
function Paper({ strokes, pen }: { strokes: readonly Stroke[]; pen: Pick<Stroke, "tool" | "color" | "size"> }) {
  const paper = useRef<HTMLDivElement>(null), made = useRef<HTMLCanvasElement>(null), top = useRef<HTMLCanvasElement>(null);
  const current = useRef<{ pointer: number; stroke: Stroke } | null>(null);
  const [area, setArea] = useState<Size | null>(null);
  // Only a new paper size changes the scale, so a stroke never moves what is drawn.
  const [scale, setScale] = useState(1);
  const blank = !strokes.length;

  useEffect(() => {
    const el = paper.current;
    if (!el) return;
    const resized = new ResizeObserver(() => {
      const size = { width: el.clientWidth, height: el.clientHeight };
      setArea(size);
      // With what undo and redo can bring back.
      const { strokes, past, future } = drawing.getState();
      setScale(fitScale([strokes, ...past, ...future].flat(), size));
    });
    resized.observe(el);
    // A stroke is no swipe back and no long press, which the window hears on the document, and
    // no fling, which would swallow the next tap. React's own touch events are passive.
    const keep = (event: Event) => { event.stopPropagation(); event.preventDefault(); };
    el.addEventListener("touchstart", keep, { passive: false });
    return () => { resized.disconnect(); el.removeEventListener("touchstart", keep); };
  }, []);

  // Keys typed over the page must not reach the message field behind it.
  useEffect(() => { paper.current?.focus({ preventScroll: true }); }, []);
  useLayoutEffect(() => {
    if (!area) return;
    for (const canvas of [made.current, top.current]) if (canvas) { canvas.width = Math.round(area.width * devicePixelRatio); canvas.height = Math.round(area.height * devicePixelRatio); }
    const cx = context(made.current, scale);
    if (cx) for (const stroke of strokes) paintStroke(cx, stroke);
  }, [strokes, area, scale]);

  const at = (event: globalThis.PointerEvent, box: DOMRect): Point => {
    const x = Math.min(Math.max(event.clientX - box.left, 0), box.width), y = Math.min(Math.max(event.clientY - box.top, 0), box.height);
    return [x / scale, y / scale, event.pressure];
  };

  const begin = (event: PointerEvent<HTMLDivElement>) => {
    // One pen at a time: a second finger or a resting palm draws nothing.
    if (current.current || event.button !== 0) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    current.current = { pointer: event.pointerId, stroke: { ...pen, pressed: event.pointerType === "pen", points: [at(event.nativeEvent, event.currentTarget.getBoundingClientRect())] } };
    paintCurrent();
  };
  const move = (event: PointerEvent<HTMLDivElement>) => {
    const drawn = current.current;
    if (drawn?.pointer !== event.pointerId) return;
    const box = event.currentTarget.getBoundingClientRect(), steps = event.nativeEvent.getCoalescedEvents?.() ?? [];
    const points = (steps.length ? steps : [event.nativeEvent]).map(step => at(step, box));
    drawn.stroke = { ...drawn.stroke, points: [...drawn.stroke.points, ...points] };
    paintCurrent();
  };
  const end = (event: PointerEvent<HTMLDivElement>) => {
    const drawn = current.current;
    if (drawn?.pointer !== event.pointerId) return;
    current.current = null;
    addStroke(drawn.stroke);
  };
  // The phone took the touch for a gesture of its own, such as Back.
  const cancel = (event: PointerEvent<HTMLDivElement>) => {
    if (current.current?.pointer !== event.pointerId) return;
    current.current = null;
    context(top.current, scale);
  };
  const paintCurrent = () => {
    const cx = context(top.current, scale);
    if (cx && current.current) paintStroke(cx, current.current.stroke);
  };

  return <div className="dw-paper" ref={paper} role="img" aria-label="Paper to draw on" tabIndex={-1} onPointerDown={begin} onPointerMove={move} onPointerUp={end} onPointerCancel={cancel}>
    <canvas ref={made} /><canvas ref={top} />
    {blank && <span className="dw-hint">Draw here</span>}
  </div>;
}

/// `canvas`'s context, wiped, in the paper's units.
function context(canvas: HTMLCanvasElement | null, scale: number) {
  const cx = canvas?.getContext("2d") ?? null;
  if (!canvas || !cx) return null;
  cx.setTransform(1, 0, 0, 1, 0, 0);
  cx.clearRect(0, 0, canvas.width, canvas.height);
  // The ratio it was sized with: the window may have moved to another display since.
  const ratio = canvas.width / (canvas.clientWidth || 1) * scale;
  cx.setTransform(ratio, 0, 0, ratio, 0, 0);
  return cx;
}

function paintStroke(cx: CanvasRenderingContext2D, stroke: Stroke) {
  const [first, ...rest] = outline(stroke);
  if (!first) return;
  cx.fillStyle = stroke.tool === "eraser" ? PAPER : stroke.color;
  cx.beginPath();
  cx.moveTo(first[0], first[1]);
  // Curves through the middles, so the edge shows no corners.
  rest.forEach(([x, y], at) => {
    const [nextX, nextY] = rest[at + 1] ?? first;
    cx.quadraticCurveTo(x, y, (x + nextX) / 2, (y + nextY) / 2);
  });
  cx.closePath();
  cx.fill();
}
