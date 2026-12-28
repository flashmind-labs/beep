import { useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { tokenCount } from "../../ui/format.ts";
import type { Points, UsageShare } from "../../stores/center/usage-state.ts";

const HEIGHT = 270, LEFT = 48, RIGHT = 12, TOP = 10, BOTTOM = 30, STEPS = 4;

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

/// How many points there are between two labels, so they never touch.
const labelEvery = (points: number) => points <= 7 ? 1 : 4;

/// Tokens over a period, a line for each share over a field of dots that fades down. Pointing
/// at it, or the left and right arrows, read one point.
export function UsageChart({ lines, points, colorOf, label }: { lines: UsageShare[]; points: Points; colorOf(share: UsageShare): string; label: string }) {
  const box = useRef<HTMLDivElement>(null), id = useId(), [width, setWidth] = useState(0), [at, setAt] = useState<number | null>(null);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => setWidth(el.clientWidth);
    measure();
    const sizes = new ResizeObserver(measure);
    sizes.observe(el);
    return () => sizes.disconnect();
  }, []);

  const last = points.labels.length - 1, value = (line: UsageShare, i: number) => line.points[i] ?? 0;
  const step = stepFor(Math.max(...lines.flatMap(line => line.points)));
  const wide = Math.max(0, width - LEFT - RIGHT), tall = HEIGHT - TOP - BOTTOM, floor = TOP + tall;
  const x = (i: number) => LEFT + wide * i / last, y = (tokens: number) => floor - tall * tokens / (step * STEPS);
  const upTo = Array.from({ length: points.now + 1 }, (_, i) => i);
  const path = (line: UsageShare) => upTo.map(i => `${i ? "L" : "M"}${x(i).toFixed(1)} ${y(value(line, i)).toFixed(1)}`).join("");
  const every = labelEvery(points.labels.length);

  const point = (event: PointerEvent<HTMLDivElement>) => {
    const left = event.clientX - event.currentTarget.getBoundingClientRect().left;
    setAt(Math.max(0, Math.min(points.now, Math.round((left - LEFT) / wide * last))));
  };
  const walk = (event: KeyboardEvent) => {
    const by = event.key === "ArrowLeft" ? -1 : event.key === "ArrowRight" ? 1 : 0;
    if (!by) return;
    event.preventDefault();
    setAt(Math.max(0, Math.min(points.now, (at ?? points.now + (by < 0 ? 1 : 0)) + by)));
  };
  // A period that rolled over has fewer points than the one read before it.
  const shown = at === null ? null : Math.min(at, points.now);

  return <div className="us-plot" ref={box} tabIndex={0} role="group" aria-label={label} onPointerMove={point} onPointerLeave={() => setAt(null)} onKeyDown={walk} onBlur={() => setAt(null)}>
    {width > 0 && <svg width={width} height={HEIGHT} aria-hidden="true">
      <defs>
        <linearGradient id={`${id}fade`} gradientUnits="userSpaceOnUse" x1="0" x2="0" y1={TOP} y2={floor}><stop offset="0" stopColor="#fff" stopOpacity=".9" /><stop offset="1" stopColor="#fff" stopOpacity=".15" /></linearGradient>
        <mask id={`${id}mask`} maskUnits="userSpaceOnUse" x={LEFT} y={TOP} width={wide} height={tall}><rect x={LEFT} y={TOP} width={wide} height={tall} fill={`url(#${id}fade)`} /></mask>
        {lines.map((line, n) => <pattern key={line.key} id={`${id}dots${n}`} width="4" height="4" patternUnits="userSpaceOnUse"><rect x="1" y="1" width="1.4" height="1.4" style={{ fill: colorOf(line) }} /></pattern>)}
      </defs>
      {Array.from({ length: STEPS + 1 }, (_, n) => <g key={n}><line className={n ? "us-grid" : "us-grid base"} x1={LEFT} x2={width - RIGHT} y1={y(step * n)} y2={y(step * n)} /><text x={LEFT - 10} y={y(step * n) + 4} textAnchor="end">{axisCount(step * n)}</text></g>)}
      {points.labels.map((text, i) => i % every === 0 && <text key={i} x={x(i)} y={HEIGHT - 8} textAnchor={i === 0 ? "start" : i === last ? "end" : "middle"}>{text}</text>)}
      <g mask={`url(#${id}mask)`}>{points.now > 0 && lines.map((line, n) => <path key={line.key} d={`${path(line)}L${x(points.now).toFixed(1)} ${floor}L${x(0)} ${floor}Z`} fill={`url(#${id}dots${n})`} />)}</g>
      {lines.map(line => <path key={line.key} className="us-line" d={path(line)} style={{ stroke: colorOf(line) }} />)}
      {shown !== null && <line className="us-hair" x1={x(shown)} x2={x(shown)} y1={TOP} y2={floor} />}
      {(shown !== null || points.now === 0) && lines.map(line => <circle key={line.key} className="us-dot" cx={x(shown ?? 0)} cy={y(value(line, shown ?? 0))} r="4" style={{ fill: colorOf(line) }} />)}
    </svg>}
    {shown !== null && <div className="us-tip" role="status" style={x(shown) > width / 2 ? { right: width - x(shown) + 14 } : { left: x(shown) + 14 }}>
      <b>{points.labels[shown]}</b>
      {lines.map(line => <div key={line.key}><i style={{ background: colorOf(line) }} /><span>{line.name}</span><em>{tokenCount(value(line, shown))}</em></div>)}
    </div>}
  </div>;
}
