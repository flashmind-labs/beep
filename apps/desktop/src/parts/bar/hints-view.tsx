import type { Hint } from "../../stores/bar/hints.ts";

export interface HintViewModel {
  items: readonly Hint[];
}

export function HintView({ value, slim = false }: { value: HintViewModel; slim?: boolean }) {
  return <div className={`dhints${slim ? " slim" : ""}`}>{value.items.map(([key, text], index) => <span className={index >= 2 ? "lo" : undefined} key={`${key}:${index}`}><kbd dangerouslySetInnerHTML={{ __html: key }} />{text}</span>)}</div>;
}
