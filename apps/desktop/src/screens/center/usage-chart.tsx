import { useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { tokenCount } from "../../ui/format.ts";
import { hoursName, pointHours, pointName, pointsOf, tickName, type HourRange, type UsageDays, type UsageShare } from "../../stores/center/usage-state.ts";

const HEIGHT = 270, LEFT = 48, RIGHT = 12, TOP = 10, BOTTOM = 30, STEPS = 4;
/// The least room between two points, and between two labels of the time axis.
const POINT_GAP = 4, TICK_GAP = 84;
/// The hours between two labels of the time axis.
const TICK_HOURS = [1, 3, 6, 12, 24, 48, 96, 168];
/// A press that moves less than this many pixels picks nothing.
const DRAG = 4;

/// The round step whose four multiples hold `most`.
function stepFor(most: number) {
  const raw = Math.max(most, 1) / STEPS, scale = 10 ** Math.floor(Math.log10(raw));
  return ([1, 2, 2.5, 5, 10].find(n => n * scale >= raw) ?? 10) * scale;
}

/// Tokens on the axis: "0", "2.5M", "800K".
function axisCount(tokens: number) {
  if (tokens === 0) return "0";
  if (tokens < 1_000_000) return tokens < 1000 ? String(tokens) : `${tokens / 1000}K`;
  return tokenCount(tokens);
}

/// A smooth line through `ys`, `gap` apart from `left` on. It never goes past the two points it
/// runs between (Fritsch and Carlson's monotone cubic), so it shows no use that was not there.
function curve(ys: number[], left: number, gap: number) {
  const slopes = ys.slice(1).map((y, i) => y - ys[i]);
  const bend = ys.map((_, i) => {
    const before = slopes[i - 1] ?? 0, after = slopes[i] ?? 0;
    return before * after <= 0 ? 0 : 2 * before * after / (before + after);
  });
  const at = (n: number) => n.toFixed(1);
  return ys.map((y, i) => {
    const x = left + gap * i;
    return i === 0 ? `M${at(x)} ${at(y)}` : `C${at(x - gap * 2 / 3)} ${at(ys[i - 1] + bend[i - 1] / 3)} ${at(x - gap / 3)} ${at(y - bend[i] / 3)} ${at(x)} ${at(y)}`;
  }).join("");
}

/// Tokens over `range` of the hours of `days`, a line for each share over a field of dots that
/// fades down. A point covers as few hours as fit. Pointing at it, or the left and right arrows,
/// read one point; dragging, or Shift with the arrows and Enter, zooms in on some.
export function UsageChart({ lines, days, range, now, colorOf, by, onZoom }: {
  lines: UsageShare[]; days: UsageDays; range: HourRange; now: number; colorOf(share: UsageShare): string; by: string; onZoom(range: HourRange | null): void;
}) {
  const box = useRef<HTMLDivElement>(null), brush = useRef<SVGRectElement>(null), id = useId(), [width, setWidth] = useState(0), [at, setAt] = useState<number | null>(null);
  /// The point a pick started from, and where the pointer went down for it.
  const picking = useRef<{ from: number; to: number; pressed: number | null } | null>(null);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => setWidth(el.clientWidth);
    measure();
    const sizes = new ResizeObserver(measure);
    sizes.observe(el);
    return () => sizes.disconnect();
  }, []);

  const hours = range.to - range.from, wide = Math.max(0, width - LEFT - RIGHT), tall = HEIGHT - TOP - BOTTOM, floor = TOP + tall;
  const size = pointHours(hours, Math.max(2, wide / POINT_GAP)), count = Math.ceil(hours / size), last = Math.max(1, count - 1);
  const until = Math.max(0, Math.min(count - 1, Math.floor((now - range.from) / size)));
  const values = lines.map(line => pointsOf(line, range, size).slice(0, until + 1));
  const step = stepFor(Math.max(...values.flat())), gap = wide / last;
  const x = (i: number) => LEFT + gap * i, y = (tokens: number) => floor - tall * tokens / (step * STEPS);
  const paths = values.map(points => curve(points.map(y), LEFT, gap));
  const every = TICK_HOURS.find(every => every >= size && every / size * gap >= TICK_GAP) ?? 168;
  const firstTick = Math.ceil(range.from / every) * every;
  const ticks = Array.from({ length: Math.max(0, Math.ceil((range.to - firstTick) / every)) }, (_, i) => firstTick + i * every);
  const hoursOf = (from: number, to: number) => ({ from: range.from + from * size, to: Math.min(range.to, range.from + (to + 1) * size) });

  const near = (clientX: number) => {
    const left = box.current?.getBoundingClientRect().left ?? 0;
    return Math.max(0, Math.min(until, Math.round((clientX - left - LEFT) / Math.max(gap, 1))));
  };
  // Drawn past React: a drag moves it on every frame.
  const paint = () => {
    const picked = picking.current, el = brush.current;
    if (!el) return;
    el.style.visibility = picked ? "visible" : "hidden";
    if (!picked) return;
    const from = Math.min(picked.from, picked.to), to = Math.max(picked.from, picked.to);
    el.setAttribute("x", String(x(from)));
    el.setAttribute("width", String(Math.max(1, x(to) - x(from))));
  };
  const drop = () => { picking.current = null; paint(); };
  const zoom = () => {
    const picked = picking.current;
    drop();
    if (!picked) return;
    const next = hoursOf(Math.min(picked.from, picked.to), Math.max(picked.from, picked.to));
    // One hour alone has no line to draw.
    if (next.to - next.from < 2 || next.to - next.from >= hours) return;
    setAt(null);
    onZoom(next);
  };

  const press = (event: PointerEvent<HTMLDivElement>) => {
    if (!event.isPrimary || event.button !== 0) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    const from = near(event.clientX);
    picking.current = { from, to: from, pressed: event.clientX };
  };
  const point = (event: PointerEvent<HTMLDivElement>) => {
    if (!event.isPrimary) return;
    const to = near(event.clientX), picked = picking.current;
    setAt(to);
    if (!picked || picked.pressed === null) return;
    picked.to = to;
    if (Math.abs(event.clientX - picked.pressed) >= DRAG) paint();
  };
  const release = (event: PointerEvent<HTMLDivElement>) => {
    const pressed = picking.current?.pressed;
    if (!event.isPrimary || pressed == null) return;
    if (Math.abs(event.clientX - pressed) >= DRAG) zoom();
    else drop();
  };
  const walk = (event: KeyboardEvent) => {
    if (event.key === "Enter" && picking.current) {
      event.preventDefault();
      zoom();
      return;
    }

    const by = event.key === "ArrowLeft" ? -1 : event.key === "ArrowRight" ? 1 : 0;
    if (!by) return;
    event.preventDefault();
    const to = Math.max(0, Math.min(until, (at ?? until + (by < 0 ? 1 : 0)) + by));
    picking.current = event.shiftKey ? { from: picking.current?.from ?? at ?? to, to, pressed: null } : null;
    paint();
    setAt(to);
  };
  // A period that rolled over has fewer points than the one read before it.
  const shown = at === null ? null : Math.min(at, until);
  const read = shown === null ? [] : lines.map((line, n) => ({ line, tokens: values[n][shown] ?? 0 })).filter(({ tokens }) => tokens > 0);

  return <>
    <div className="us-head"><h5>{pointName(size)}</h5>
      <small>Drag across the chart to zoom in</small></div>
    {lines.length > 1 && <div className="us-legend">{lines.map(line => <span key={line.key}><i style={{ background: colorOf(line) }} />{line.name}</span>)}</div>}
    <div className="us-plot" ref={box} tabIndex={0} role="group" aria-label={`${pointName(size)}, by ${by}`} aria-description="Left and right arrows read a point. Hold Shift to select a range, then press Enter to zoom in."
      onPointerDown={press} onPointerMove={point} onPointerUp={release} onPointerCancel={drop} onPointerLeave={() => setAt(null)} onDoubleClick={() => onZoom(null)} onKeyDown={walk} onBlur={() => { drop(); setAt(null); }}>
      {width > 0 && <svg width={width} height={HEIGHT} aria-hidden="true">
        <defs>
          <linearGradient id={`${id}fade`} gradientUnits="userSpaceOnUse" x1="0" x2="0" y1={TOP} y2={floor}><stop offset="0" stopColor="#fff" stopOpacity=".9" /><stop offset="1" stopColor="#fff" stopOpacity=".15" /></linearGradient>
          <mask id={`${id}mask`} maskUnits="userSpaceOnUse" x={LEFT} y={TOP} width={wide} height={tall}><rect x={LEFT} y={TOP} width={wide} height={tall} fill={`url(#${id}fade)`} /></mask>
          {lines.map((line, n) => <pattern key={line.key} id={`${id}dots${n}`} width="4" height="4" patternUnits="userSpaceOnUse"><rect x="1" y="1" width="1.4" height="1.4" style={{ fill: colorOf(line) }} /></pattern>)}
        </defs>
        {Array.from({ length: STEPS + 1 }, (_, n) => <g key={n}><line className={n ? "us-grid" : "us-grid base"} x1={LEFT} x2={width - RIGHT} y1={y(step * n)} y2={y(step * n)} /><text x={LEFT - 10} y={y(step * n) + 4} textAnchor="end">{axisCount(step * n)}</text></g>)}
        {ticks.map(hour => { const left = x((hour - range.from) / size); return <text key={hour} x={left} y={HEIGHT - 8} textAnchor={left < LEFT + 20 ? "start" : left > width - RIGHT - 24 ? "end" : "middle"}>{tickName(days, hour)}</text>; })}
        <g mask={`url(#${id}mask)`}>{until > 0 && lines.map((line, n) => <path key={line.key} d={`${paths[n]}L${x(until).toFixed(1)} ${floor}L${LEFT} ${floor}Z`} fill={`url(#${id}dots${n})`} />)}</g>
        {lines.map((line, n) => <path key={line.key} className="us-line" d={paths[n]} style={{ stroke: colorOf(line) }} />)}
        <rect ref={brush} className="us-brush" y={TOP} height={tall} />
        {shown !== null && <line className="us-hair" x1={x(shown)} x2={x(shown)} y1={TOP} y2={floor} />}
        {(shown !== null || until === 0) && lines.map((line, n) => <circle key={line.key} className="us-dot" cx={x(shown ?? 0)} cy={y(values[n][shown ?? 0] ?? 0)} r="4" style={{ fill: colorOf(line) }} />)}
      </svg>}
      {shown !== null && <div className="us-tip" role="status" style={x(shown) > width / 2 ? { right: width - x(shown) + 14 } : { left: x(shown) + 14 }}>
        <b>{hoursName(days, hoursOf(shown, shown))}</b>
        {read.length === 0 && <span>Nothing used</span>}
        {read.map(({ line, tokens }) => <div key={line.key}><i style={{ background: colorOf(line) }} /><span>{line.name}</span><em>{tokenCount(tokens)}</em></div>)}
      </div>}
    </div>
  </>;
}
