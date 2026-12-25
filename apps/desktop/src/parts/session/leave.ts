// Leaving an agent view in the command center window: back to the page that opened it.
import { go, goHistory, goTo, nav } from "../center/nav.ts";
import type { Location } from "../../stores/center/state.ts";
import { setHeroCard, withMove } from "../../ui/motion.ts";
import { AG } from "../../stores/agents/agents-state.ts";
import { parentSession } from "../../stores/agents/sessions.ts";
import { openSession } from "./open-state.ts";
import { runningKey } from "../../stores/agents/running-state.ts";

/// Esc from an agent view goes back to the view that opened it. A session that closed leaves at
/// once, with `move` false, so a failed close finds the page it left for. The session shrinks
/// back into its card on the board.
export function goBack(from: Location, move: boolean) {
  if (!move) return void goTo(from);
  shrink(() => { goTo(from); });
}

/// The Back button of an agent view: from a subagent opened in its parent's log to that parent, else the
/// page before it, as ⌘[ goes, or Home when the window opened on it.
export function goPrevious() {
  const session = AG.page?.session, page = nav.page?.view === "pane" ? nav.page.arg : null;
  const opened = page && typeof page === "object" && "agent" in page ? page.agent.id : null;
  const parent = session && opened !== null && opened !== session.id ? parentSession(session) : undefined;
  if (parent) return openSession(parent, { back: AG.back });

  shrink(() => { if (!goHistory(false)) go("home"); });
}

function shrink(step: () => void) {
  const session = AG.page?.session;
  setHeroCard(session ? runningKey(session) : null);
  withMove("back", step);
}
