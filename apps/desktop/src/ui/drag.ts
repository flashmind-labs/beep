// Pointer drags on a grip, shared by every resizer.

/// What a drag does: `move` runs at most once a frame with the latest pointer
/// event, `end` once on release or cancel, after the last move is applied.
export type Drag = { move: (ev: PointerEvent) => void; end: (cancelled: boolean) => void };

/// Wires `el` as a grip. `start` runs on a primary-button press and returns
/// the drag, or nothing to ignore the press. Extra touch points are ignored.
export function dragHandle(el: HTMLElement, start: (e: PointerEvent) => Drag | void) {
  let activeId: number | null = null;
  el.addEventListener("pointerdown", e => {
    if (e.button !== 0 || activeId !== null || (e.pointerType === "touch" && !e.isPrimary)) return;
    e.preventDefault();
    const drag = start(e);
    if (!drag) return;
    activeId = e.pointerId;
    el.setPointerCapture?.(e.pointerId);
    let last = e, frame = 0;
    const flush = () => { frame = 0; drag.move(last); };
    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== activeId) return;
      last = ev;
      if (!frame) frame = requestAnimationFrame(flush);
    };
    const up = (ev: PointerEvent) => {
      if (ev.pointerId !== activeId) return;
      activeId = null;
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("pointercancel", up);
      el.removeEventListener("lostpointercapture", up);
      if (frame) { cancelAnimationFrame(frame); flush(); }
      drag.end(ev.type !== "pointerup");
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", up);
    el.addEventListener("lostpointercapture", up);
  });
}
