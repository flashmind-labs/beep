// Leaving an agent view in the command center window: back to the page that opened it.
import { goTo } from "../center/nav.ts";
import type { Location } from "../../stores/center/state.ts";
import { setHeroCard, withMove } from "../../ui/motion.ts";
import { AG } from "../../stores/agents/agents-state.ts";
import { runningKey } from "../../stores/agents/running-state.ts";

/// Esc from an agent view goes back to the view that opened it. A session that closed leaves at
/// once, with `move` false, so a failed close finds the page it left for. The session shrinks
/// back into its card on the board.
export function goBack(from: Location, move: boolean) {
  if (!move) return void goTo(from);

  const session = AG.page?.session;
  if (session) setHeroCard(runningKey(session));
  withMove("back", () => { goTo(from); });
}
