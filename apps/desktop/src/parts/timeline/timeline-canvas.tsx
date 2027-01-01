// The canvas of the Timeline screen and the Agents view: a fixed column of row
// labels beside a ruler and a horizontally scrolled time canvas with breaks for
// quiet stretches. Ctrl or Command + scroll and a pinch zoom around the
// pointer; scrolling and dragging pan. With `keyboard`, the focused canvas
// takes + and - to zoom, 0 to fit and the left and right arrows to pan.

import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { anchorAt, anchorX, ROW_HEIGHT, visibleRows, type AxisAnchor, type AxisBand, type AxisGap, type AxisTick } from "../../stores/timeline/timeline-state.ts";
import { APPLE } from "../../ui/platform.ts";

/// A drag is a pan from this many pixels on; less is a click.
const DRAG_PX = 4;
/// The most of one wheel event that zooms, so a mouse notch does not jump.
const ZOOM_DELTA_PX = 50;
/// What one key press zooms by and pans.
const KEY_ZOOM = 1.5, KEY_PAN_PX = 80;

interface TimelineCanvasProps<Row> {
  axis: { totalWidth: number; nowX: number | null; bands: readonly AxisBand[]; gaps: readonly AxisGap[]; ticks: readonly AxisTick[] };
  rows: readonly Row[];
  corner: ReactNode;
  /// A row's cell in the left column, `ROW_HEIGHT` high, with its key.
  label(row: Row): ReactNode;
  /// A row's track on the canvas, with its key.
  track(row: Row): ReactNode;
  /// Drawn over all tracks, in the canvas's own pixels.
  overlay?: ReactNode;
  /// The element that scrolls.
  wrapRef: RefObject<HTMLDivElement | null>;
  zoom: { pxPerMin: number; min: number; max: number; set(pxPerMin: number): void };
  onScroll?(wrap: HTMLDivElement): void;
  /// The canvas's visible width, now and when it changes.
  onWidth?(width: number): void;
  /// Makes the canvas focusable, under this name.
  keyboard?: string;
}

export function TimelineCanvas<Row>({ axis, rows, corner, label, track, overlay, wrapRef, zoom, onScroll, onWidth, keyboard }: TimelineCanvasProps<Row>) {
  const areaRef = useRef<HTMLDivElement | null>(null);
  const rulerRef = useRef<HTMLDivElement | null>(null);
  const leftRowsRef = useRef<HTMLDivElement | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(320);
  /// What the gesture listeners read: the newest render's, ahead of it by the zooms not drawn yet.
  const latest = useRef({ axis, zoom, onWidth });
  latest.current = { axis, zoom, onWidth };
  /// The place under the pointer, to keep there once the zoomed axis is drawn.
  const held = useRef<{ anchor: AxisAnchor; offset: number } | null>(null);
  const slice = visibleRows(rows, ROW_HEIGHT, scrollTop, viewportHeight);
  const height = rows.length * ROW_HEIGHT;

  useLayoutEffect(() => {
    const wrap = wrapRef.current;
    if (!wrap || !held.current) return;
    wrap.scrollLeft = anchorX(axis.bands, held.current.anchor) - held.current.offset;
    if (rulerRef.current) rulerRef.current.scrollLeft = wrap.scrollLeft;
    held.current = null;
  }, [axis.bands, wrapRef]);

  useLayoutEffect(() => {
    const wrap = wrapRef.current;
    if (!wrap) return;
    const measure = () => {
      setViewportHeight(wrap.clientHeight || 320);
      if (wrap.clientWidth) latest.current.onWidth?.(wrap.clientWidth);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(wrap);
    return () => observer.disconnect();
  }, [wrapRef]);

  const keys = keyboard !== undefined;

  useEffect(() => {
    const area = areaRef.current, wrap = wrapRef.current;
    if (!area || !wrap) return;

    const zoomBy = (factor: number, clientX: number) => {
      const { pxPerMin, min, max, set } = latest.current.zoom;
      const next = Math.min(max, Math.max(min, pxPerMin * factor));
      if (next === pxPerMin) return;
      const offset = clientX - wrap.getBoundingClientRect().left;
      held.current ??= { anchor: anchorAt(latest.current.axis.bands, wrap.scrollLeft + offset), offset };
      latest.current.zoom = { ...latest.current.zoom, pxPerMin: next };
      set(next);
    };
    const wheel = (event: WheelEvent) => {
      // A trackpad pinch arrives as Ctrl + wheel outside WebKit.
      if (!event.ctrlKey && !(APPLE && event.metaKey)) return;
      event.preventDefault();
      const delta = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? event.deltaY * 16 : event.deltaY;
      zoomBy(Math.exp(-Math.min(ZOOM_DELTA_PX, Math.max(-ZOOM_DELTA_PX, delta)) * 0.01), event.clientX);
    };

    // WebKit's pinch.
    let pinch = 1;
    const gestureStart = (event: Event) => { event.preventDefault(); pinch = 1; };
    const gestureChange = (event: Event) => {
      event.preventDefault();
      const gesture = event as Event & { scale: number; clientX: number };
      zoomBy(gesture.scale / pinch, gesture.clientX);
      pinch = gesture.scale;
    };

    let drag: { pointer: number; x: number; scrollLeft: number; moved: boolean } | null = null;
    let dragged = false;
    const down = (event: PointerEvent) => {
      dragged = false;
      if (event.button !== 0 || event.pointerType === "touch" || wrap.scrollWidth <= wrap.clientWidth) return;
      drag = { pointer: event.pointerId, x: event.clientX, scrollLeft: wrap.scrollLeft, moved: false };
    };
    const move = (event: PointerEvent) => {
      if (drag?.pointer !== event.pointerId) return;
      if (!(event.buttons & 1)) { drag = null; return; }
      const travel = event.clientX - drag.x;
      if (!drag.moved && Math.abs(travel) < DRAG_PX) return;
      if (!drag.moved) wrap.setPointerCapture(event.pointerId);
      drag.moved = true;
      wrap.scrollLeft = drag.scrollLeft - travel;
    };
    const up = () => { dragged = drag?.moved ?? false; drag = null; };
    // The click that ends a drag opens nothing.
    const click = (event: MouseEvent) => {
      if (!dragged) return;
      dragged = false;
      event.preventDefault();
      event.stopPropagation();
    };

    const key = (event: KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      const box = wrap.getBoundingClientRect(), middle = box.left + box.width / 2;
      if (event.key === "+" || event.key === "=") zoomBy(KEY_ZOOM, middle);
      else if (event.key === "-") zoomBy(1 / KEY_ZOOM, middle);
      else if (event.key === "0") zoomBy(0, middle);
      else if (event.key === "ArrowLeft") wrap.scrollLeft -= KEY_PAN_PX;
      else if (event.key === "ArrowRight") wrap.scrollLeft += KEY_PAN_PX;
      else return;
      event.preventDefault();
    };

    if (keys) wrap.addEventListener("keydown", key);
    area.addEventListener("wheel", wheel, { passive: false });
    area.addEventListener("gesturestart", gestureStart); area.addEventListener("gesturechange", gestureChange);
    wrap.addEventListener("pointerdown", down); wrap.addEventListener("pointermove", move);
    wrap.addEventListener("pointerup", up); wrap.addEventListener("pointercancel", up);
    wrap.addEventListener("click", click, true);
    return () => {
      wrap.removeEventListener("keydown", key);
      area.removeEventListener("wheel", wheel);
      area.removeEventListener("gesturestart", gestureStart); area.removeEventListener("gesturechange", gestureChange);
      wrap.removeEventListener("pointerdown", down); wrap.removeEventListener("pointermove", move);
      wrap.removeEventListener("pointerup", up); wrap.removeEventListener("pointercancel", up);
      wrap.removeEventListener("click", click, true);
    };
  }, [wrapRef, keys]);

  const scrolled = () => {
    const wrap = wrapRef.current;
    if (!wrap) return;
    if (leftRowsRef.current) leftRowsRef.current.scrollTop = wrap.scrollTop;
    if (rulerRef.current) rulerRef.current.scrollLeft = wrap.scrollLeft;
    setScrollTop(wrap.scrollTop);
    onScroll?.(wrap);
  };

  return (
    <div className="htl-body">
      {/* Fixed non-scrolling left column, synced vertically with the canvas */}
      <div className="htl-left" onWheel={e => { if (wrapRef.current) wrapRef.current.scrollTop += e.deltaY; }}>
        <div className="htl-corner">{corner}</div>
        <div className="htl-left-rows" ref={leftRowsRef}>
          <div className="htl-left-inner" style={{ height }}>
            <div style={{ transform: `translateY(${slice.offsetTop}px)` }}>{slice.rows.map(label)}</div>
          </div>
        </div>
      </div>

      <div className="htl-right" ref={areaRef}>
        <div className="htl-ruler-wrap" ref={rulerRef} aria-hidden="true">
          <div className="htl-ruler" style={{ width: axis.totalWidth }}>
            {axis.ticks.map(t => (
              <span key={t.key} className="htl-tick" style={{ left: t.x }}>
                {t.day ? `${t.day} ${t.label}` : t.label}
              </span>
            ))}
            {axis.gaps.map(g => g.label && (
              <span key={g.key} className="htl-gap-pill" style={{ left: g.x + g.width / 2 }}>
                {g.label}
              </span>
            ))}
            {axis.nowX !== null && (
              <span className="htl-now-pill" style={{ left: axis.nowX }}>
                Now
              </span>
            )}
          </div>
        </div>

        <div className="htl-canvas-wrap" ref={wrapRef} onScroll={scrolled} {...(keys ? { tabIndex: 0, role: "region", "aria-label": keyboard } : {})}>
          <div className="htl-canvas" style={{ width: axis.totalWidth, height }}>
            {axis.ticks.map(t => (
              <div key={t.key} className="htl-gridv" style={{ left: t.x }} />
            ))}
            {axis.gaps.map(g => (
              <div key={g.key} className="htl-gapband" style={{ left: g.x, width: g.width }} />
            ))}
            {axis.nowX !== null && <div className="htl-nowline" style={{ left: axis.nowX }} />}
            <div style={{ transform: `translateY(${slice.offsetTop}px)` }}>{slice.rows.map(track)}</div>
            {overlay}
          </div>
        </div>
      </div>
    </div>
  );
}
