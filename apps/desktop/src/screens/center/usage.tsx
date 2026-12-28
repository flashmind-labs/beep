import { placeWindowParts } from "../../parts/center/window-root.tsx";
import { windowHost } from "../../parts/center/window-shell.tsx";
import { UsageWidget } from "./usage-view.tsx";
import { followUsage, readUsage, usageReport } from "../../stores/center/usage-store.ts";
// The pill at the right end of every command center header: how much of each
// coding agent's plan is used and what the agents cost today.

import { hasUsage, NO_FILTER, settleFilter, type PeriodKey, type UsageFilter } from "../../stores/center/usage-state.ts";

let allProjects = false;

/// Draws the header's usage pill and keeps it current. `openPage` opens the Usage page; it is
/// null on a phone, which has none, and its popover then holds the tables too.
export function mountUsage(openPage: (() => void) | null) {
  let open = false;
  let period: PeriodKey = "today";
  let filter: UsageFilter = NO_FILTER;
  const pick = (key: PeriodKey) => { period = key; draw(); };
  const narrow = (next: UsageFilter) => { filter = next; draw(); };
  const visit = openPage && (() => { toggle(false); openPage(); });
  const draw = () => {
    const { view } = usageReport.getState();
    if (!hasUsage(view)) { placeWindowParts({ usage: null }); return; }
    filter = settleFilter(view[period]?.cells ?? [], filter);
    placeWindowParts({ usage: <UsageWidget view={view} open={open} period={period} allProjects={allProjects} filter={filter} narrow={narrow}
      toggle={() => toggle(!open)} pick={pick} more={() => { allProjects = !allProjects; draw(); }} openPage={visit} /> });
  };

  const toggle = (to: boolean) => {
    open = to;
    draw();
    if (!open) return;
    void readUsage(true);
  };

  document.addEventListener("click", e => { if (open && !e.composedPath().includes(windowHost("usage"))) toggle(false); });
  // The popover takes the key, which else also goes up a page.
  document.addEventListener("keydown", e => { if (open && e.key === "Escape") { e.preventDefault(); toggle(false); } });
  usageReport.subscribe(draw);
  followUsage();
}
