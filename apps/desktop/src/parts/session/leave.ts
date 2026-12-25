// Leaving an agent view in the command center window: back to the page that opened it.
import { go, goHistory, goTo } from "../center/nav.ts";
import type { Location } from "../../stores/center/state.ts";
import { setHeroCard, withMove } from "../../ui/motion.ts";
import { AG } from "../../stores/agents/agents-state.ts";
import { runningKey } from "../../stores/agents/running-state.ts";

/// Esc from an agent view goes back to the view that opened it. A session that closed leaves at
/// once, with `move` false, so a failed close finds the page it left for. The session shrinks
/// back into its card on the board.
export function goBack(from: Location, move: boolean) {
  if (!move) return void goTo(from);
  shrink(() => { goTo(from); });
}

/// The Back button of an agent view: the page before it, as ⌘[ goes, or Home when the window opened on it.
export const goPrevious = () => shrink(() => { if (!goHistory(false)) go("home"); });

function shrink(step: () => void) {
  const session = AG.page?.session;
  if (session) setHeroCard(runningKey(session));
  withMove("back", step);
}
