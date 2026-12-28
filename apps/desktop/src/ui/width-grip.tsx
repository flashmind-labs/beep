// A resizable column's width: dragged on its grip, moved with the arrow keys
// there, reset by a double-click, and kept between launches.
import { onStorageChange } from "./storage.ts";
import { readWindowPreference, windowPreferenceKey, writeWindowPreference } from "./window-layout.ts";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { dragHandle } from "./drag.ts";
import { onPhone } from "./platform.ts";

/// A column the grip resizes: the custom property it sets on the grip's parent, where the
/// width is kept, its bounds and the grip's label.
interface Column {
  property: `--${string}`;
  key: string;
  min: number;
  max: number;
  initial: number;
  label: string;
}

const STEP = 16;

/// The command center's sidebar, narrower to start on an unfolded phone.
export const SIDEBAR: Column = { property: "--side-w", key: "beep.sideWidth", min: 180, max: 420, initial: onPhone() ? 180 : 300, label: "Resize the sidebar" };

/// The grip on a column's right edge. It sets the column's property on the element it sits in.
export function WidthGrip({ column, id = null }: { column: Column; id?: string | null }) {
  const grip = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(() => keptWidth(column));
  const current = useRef(width);
  current.current = width;

  useLayoutEffect(() => { grip.current?.parentElement?.style.setProperty(column.property, `${width}px`); }, [width, column]);

  // The first launch after an update draws before the kept width is read from disk.
  useEffect(() => onStorageChange(key => {
    if (key === null || key === column.key || key === windowPreferenceKey(column.key)) setWidth(keptWidth(column));
  }), [column]);

  useEffect(() => {
    const el = grip.current, parent = el?.parentElement;
    if (!el || !parent) return;
    dragHandle(el, e => {
      const from = e.clientX, start = current.current;
      let last = start;
      parent.classList.add("resizing");
      return {
        move: ev => {
          last = clampWidth(column, start + ev.clientX - from);
          current.current = last;
          parent.style.setProperty(column.property, `${last}px`);
          el.setAttribute("aria-valuenow", String(last));
        },
        end: cancelled => {
          parent.classList.remove("resizing");
          if (cancelled) {
            // The browser took the touch for a scroll: the width stays as it was.
            current.current = start;
            parent.style.setProperty(column.property, `${start}px`);
            el.setAttribute("aria-valuenow", String(start));
            return;
          }
          setWidth(last);
          save(column, last);
        },
      };
    });
  }, [column]);

  const set = (w: number) => { setWidth(w); save(column, w); };
  return <div ref={grip} className="cc-grip" id={id ?? undefined} role="separator" aria-orientation="vertical" aria-label={column.label} tabIndex={0}
    aria-valuenow={width} aria-valuemin={column.min} aria-valuemax={column.max}
    onDoubleClick={() => set(column.initial)}
    onKeyDown={e => {
      const step = e.key === "ArrowLeft" ? -STEP : e.key === "ArrowRight" ? STEP : 0;
      if (!step) return;
      // The page's own arrow keys are for its lists, not for this.
      e.preventDefault();
      e.stopPropagation();
      set(clampWidth(column, width + step));
    }} />;
}

/// `w` as a width the column may take; anything unreadable is its default.
function clampWidth(column: Column, w: number | string | null): number {
  const n = Number(w);
  if (w === null || w === "" || !Number.isFinite(n)) return column.initial;
  return Math.round(Math.min(column.max, Math.max(column.min, n)));
}

/// The width `column` was last left at, else its first one.
export function keptWidth(column: Column) {
  try { return clampWidth(column, readWindowPreference(column.key)); } catch { return column.initial; }
}

function save(column: Column, w: number) {
  try { writeWindowPreference(column.key, String(w)); } catch { /* kept for this launch only */ }
}
