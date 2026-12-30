// ⌘U and ⌘Y in a session: open or fold every thought, every command, or
// (⇧⌘Y) the last command. They write the same state a click does, then
// draw the log again with the row in view held where it is.
import { parseTool } from "../../stores/agents/agentlog.ts";
import { splitTurns, stepOpen, turnMark, turnSections } from "./agentturns.ts";
import { commandRows, thoughtRows } from "./logkeys-state.ts";
import { AG, type AgentPage } from "../../stores/agents/agents-state.ts";
import { drawAgentBody, loadStep, newestStep, rowInView, subagentSession, turnsOf } from "./logview.tsx";
import { cancelOpen, openAt, opening, watchRunning } from "../../stores/agents/opened-state.ts";

/// Whether the command at `at` shows open now.
function commandOpen(at: number) {
  const p = AG.page!;
  const failed = parseTool(p.entries[at - p.earlier].text).status === "failed";
  return stepOpen(failed, at === newestStep, AG.steps.get(at));
}

type StepKind = "command" | "thought";

/// Grows with every press, so that reads that end later open nothing more.
let presses = 0;

/// The loaded places of one kind of step: the rows held, and the folds that
/// still have to be read for more of them.
function steps(p: AgentPage, kind: StepKind) {
  const rows = kind === "command" ? commandRows(p.entries, p.earlier) : thoughtRows(p.entries, p.earlier);
  const folds = p.entries.flatMap((en, i) => (kind === "command" ? en.fold?.commands.calls : en.fold?.thoughts) ? [p.earlier + i] : []);
  return { rows, folds };
}

/// The turns and the runs of tools that hold `ats`, as `opened` keeps them. A
/// turn that works is open already, and its mark would move with each entry.
function around(p: AgentPage, m: ReturnType<typeof turnsOf>, ats: number[]) {
  const wanted = new Set(ats), marks: number[] = [], sections: number[] = [], liveSections: number[] = [];
  const defaultOpen = subagentSession(p.session);

  for (const turn of splitTurns(p.entries, p.earlier)) {
    let holds = false;
    const live = m.live.has(turn.key);

    for (const section of turnSections(p.entries, turn, p.earlier)) {
      if (!section.ats.some(at => wanted.has(at))) continue;
      holds = true;
      if (section.progress) (live && defaultOpen ? liveSections : sections).push(section.ats[0]);
    }

    if (holds && !live) marks.push(turnMark(p.entries, turn, p.earlier));
  }

  return { marks, sections, liveSections };
}

/// Opens every loaded step of `kind`: the turns and runs around them, and then,
/// read level by level, those still folded. A read that failed is asked again
/// only by a new press.
function openSteps(kind: StepKind, press: number, again: boolean) {
  const o = AG.open, p = AG.page;
  if (!o || !p || press !== presses) return;
  const m = turnsOf(o.session);
  const { rows, folds } = steps(p, kind);
  const { marks, sections, liveSections } = around(p, m, [...rows, ...folds]);
  const unread = folds.filter(at => again || opening.get(at)?.kind !== "failed");
  for (const at of [...marks, ...sections]) m.opened.add(at);
  for (const at of liveSections) m.closed.delete(at);
  for (const at of rows) {
    if (kind === "thought") m.thoughts.add(at);
    else AG.steps.set(at, true);
  }

  // Asked here in order: rows off screen are not drawn, so they would not ask.
  if (kind === "command") for (const at of rows) loadStep(at);
  if (unread.length) void Promise.all(unread.map(at => openAt(at))).then(() => { if (AG.open === o) openSteps(kind, press, false); });
  drawAgentBody(rowInView());
}

/// Every step of `kind` opens, or folds when all are open or were asked for.
function toggleSteps(kind: StepKind) {
  const p = AG.page, o = AG.open;
  if (!p || !o) return false;
  const { rows, folds } = steps(p, kind);
  if (!rows.length && !folds.length) return false;
  const m = turnsOf(o.session);
  const { marks, sections, liveSections } = around(p, m, [...rows, ...folds]);
  const open = [...marks, ...sections].every(at => m.opened.has(at))
    && liveSections.every(at => !m.closed.has(at))
    && rows.every(at => kind === "thought" ? m.thoughts.has(at) : commandOpen(at))
    && folds.every(at => opening.get(at) !== null);
  const press = ++presses;
  if (!open) { openSteps(kind, press, true); return true; }

  const keep = rowInView();
  for (const at of [...marks, ...sections]) m.opened.delete(at);
  for (const at of liveSections) { m.opened.delete(at); m.closed.add(at); }
  for (const at of rows) {
    if (kind === "thought") m.thoughts.delete(at);
    else {
      AG.steps.set(at, false);
      watchRunning(at, false);
    }
  }
  cancelOpen([...rows, ...folds]);
  drawAgentBody(keep);
  return true;
}

/// ⌘Y: every command row opens, or folds when all are open. An opened row
/// leaves its "Ran N commands" group.
export const toggleCommands = () => toggleSteps("command");

/// ⌘U: every thought opens, or folds when all are open.
export const toggleThoughts = () => toggleSteps("thought");

/// ⇧⌘Y: the last command row opens or folds, its turn read and opened first.
export function toggleLastCommand(press = ++presses): boolean {
  const p = AG.page, o = AG.open;
  if (!p || !o || press !== presses) return false;
  const { rows, folds } = steps(p, "command");
  const row = rows.at(-1), fold = folds.at(-1);

  if (fold !== undefined && fold > (row ?? -1)) {
    // One already on its way is waited for.
    void openAt(fold).then(() => { if (AG.open === o && opening.get(fold)?.kind !== "failed") toggleLastCommand(press); });
    return true;
  }

  if (row === undefined) return false;
  const keep = rowInView();
  const open = commandOpen(row);

  if (!open) {
    const m = turnsOf(o.session);
    const { marks, sections, liveSections } = around(p, m, [row]);
    for (const at of [...marks, ...sections]) m.opened.add(at);
    for (const at of liveSections) m.closed.delete(at);
  }

  AG.steps.set(row, !open);
  drawAgentBody(keep);
  return true;
}
