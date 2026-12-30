// The usage report the window holds: the pill in the header and the Usage page both read it here.
import { create } from "zustand";
import { subscribeChanges, topic } from "../../ui/mesh-events.ts";
import { AMBIENT_MS } from "../../ui/active.ts";
import { pushedView } from "../../ui/snapshot-state.ts";
import { invoke } from "../../ui/tauri.ts";
import { NO_FILTER, type HourlyCell, type HourRange, type UsageDays, type UsageFilter, type UsageSpan, type UsageSplit, type UsageView } from "./usage-state.ts";

export type UsageTab = "usage" | "limits";

export const usageReport = create<{ view: UsageView | null; loaded: boolean; /** Why the last read failed. */ error: string | null }>(() => ({ view: null, loaded: false, error: null }));

/// What the Usage page shows, kept while the app runs. The period is `back` spans before the one
/// today is in, and `zoom` the hours picked in the chart of the period that starts on `first`.
export const usagePage = create<{ tab: UsageTab; span: UsageSpan; back: number; zoom: HourRange & { first: string } | null; split: UsageSplit; filter: UsageFilter }>(() => ({ tab: "usage", span: "week", back: 0, zoom: null, split: "project", filter: NO_FILTER }));

/// The period of the Usage page read last, with its hours.
export const usagePeriod = create<{ period: { days: UsageDays; cells: HourlyCell[] } | null; error: string | null }>(() => ({ period: null, error: null }));

let periodReads = 0;

/// Reads what `days` used; the period held shows until then.
export async function readPeriod(days: UsageDays) {
  const read = ++periodReads;
  try {
    const { cells } = await invoke<{ cells: HourlyCell[] }>("usage_period", { ...days });
    if (read === periodReads) usagePeriod.setState({ period: { days, cells }, error: null });
  } catch (e) {
    console.warn("reading a period's usage:", e);
    if (read === periodReads) usagePeriod.setState({ period: null, error: String(e) });
  }
}

function take(view: UsageView | null) {
  const held = usageReport.getState();
  if (held.loaded && !held.error && JSON.stringify(view) === JSON.stringify(held.view)) return;
  usageReport.setState({ view, loaded: true, error: null });
}

/// Reads the report; `refresh` has every machine read its plans again first.
export async function readUsage(refresh: boolean) {
  try {
    take(await invoke<UsageView | null>("usage_get", { refresh }));
  } catch (e) {
    console.warn("reading usage:", e);
    usageReport.setState({ error: String(e) });
  }
}

/// Reads the report, then follows it: spending changes with every turn, taken at most once a second.
export function followUsage() {
  subscribeChanges(topic("usage"), { deliver: "each", receive: event => {
    const pushed = pushedView<UsageView | null>(event.data, "usage_get");
    if (!pushed) return;
    if ("error" in pushed) console.warn("reading usage:", pushed.error);
    else take(pushed.value);
  } }, { wait: AMBIENT_MS });
  void readUsage(false);
}
