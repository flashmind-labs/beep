import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

// Long names and running sessions with long activity lines: what can push a
// phone page wider than the screen.
const long = "a-very-long-repository-name-that-keeps-going-without-any-break-at-all";
const machines = [{ id: "box-0", name: "build-box" }, { id: "box-1", name: "gpu-box" }];
const projects = machines.map((m, i) => ({ name: `example/${long}-${i}`, url: `https://example.test/example/${i}`, machine_id: m.id, machine_name: m.name, folder: `/srv/work/${long}-${i}`, cloned: true }));
const sessions = ["claude", "codex", "claude", "codex"].map((agent, i) => ({
  kind: "agent", machine_id: "box-0", machine_name: "build-box", id: `session-${i}`, agent, title: `A session title that keeps going ${long}`, cwd: `/srv/work/${long}-0`,
  status: i < 2 ? "working" : "idle", doing: i < 2 ? `Running a long command with many arguments ${long}` : null, started_at: 1, last_activity: 1, external: false, question: null,
}));
const responses = {
  center_home: { machines: machines.map(m => ({ ...m, online: true, can_host: true, seen_at: 0, version: "1", env: null, apps: [], gpus: [], capabilities: [], agents: 0, stats: null })), projects, running: sessions, needs_you: [] },
  agent_sessions: sessions, project_sessions: sessions, mobile_paired: true,
};

async function openPhone(page: Page) {
  await page.setViewportSize({ width: 402, height: 874 });
  await openDesktop(page, false, responses);
  await expect(page.locator("body")).toHaveClass(/mobile/);
}

const tab = (page: Page, name: string) => page.getByRole("navigation", { name: "Sections" }).getByRole("button", { name, exact: true });

/// The window's sideways overflow, and boxes that scroll sideways without being meant to.
/// The machines strip, the session tabs and the header tools scroll on purpose.
const sideways = (page: Page) => page.evaluate(() => {
  const out: string[] = [];
  // The body clips but can still be scrolled sideways, and iOS does.
  for (const box of [document.documentElement, document.body]) if (box.scrollWidth > box.clientWidth) out.push(`${box.tagName.toLowerCase()} ${box.scrollWidth} > ${box.clientWidth}`);
  const meant = ".cc-mstrip, .agmnav, .cc-top .tools, .pj-strip, pre, .dcoderen";
  for (const el of document.querySelectorAll<HTMLElement>(".cwin *")) {
    if (!el.getClientRects().length || el.closest(meant)) continue;
    if (/auto|scroll/.test(getComputedStyle(el).overflowX) && el.scrollWidth > el.clientWidth + 1) out.push(`${el.tagName.toLowerCase()}.${String(el.className)} ${el.scrollWidth} > ${el.clientWidth}`);
  }
  return out;
});

test("no phone tab scrolls sideways", async ({ page }) => {
  await openPhone(page);
  for (const name of ["Home", "Projects", "Agents", "Terminals", "Machines"]) {
    await tab(page, name).click();
    await expect(tab(page, name)).toHaveAttribute("aria-current", "true");
    expect(await sideways(page), name).toEqual([]);
  }
});

test("the phone Agents list shows a session that starts while it is open", async ({ page }) => {
  await page.setViewportSize({ width: 402, height: 874 });
  await openDesktop(page, false, { ...responses, agent_sessions: sessions.slice(2) });
  await tab(page, "Agents").click();
  const rows = page.locator("[data-agi]");
  await expect(rows).toHaveCount(2);

  await page.evaluate(list => { window.__navigation.respond("agent_sessions", list); window.__navigation.notify("home", [{ command: "agent_sessions", value: list }]); }, sessions);
  await expect(rows).toHaveCount(sessions.length);
});
