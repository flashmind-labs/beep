import { closeChatFind, openChatFind, stepChatFind } from "../../parts/session/find.tsx";
import { loadOlder } from "../../parts/session/older.ts";
import { closeFoundTurns, loadFolds, openFoundTurn } from "../../parts/session/logview.tsx";
import { AG } from "../../stores/agents/agents-state.ts";
import { opening } from "../../stores/agents/opened-state.ts";
import { logSearchSources, revealLogUnit, rowSources, watchLogSearch } from "../../parts/session/logwindow.tsx";
import type { ChatBody } from "../../ui/turn.ts";
import { commandKey, WINDOWS } from "../../ui/platform.ts";
import { closeAgentNewMenus } from "../../parts/session/agentnew.tsx";
import { agentKeys } from "../../parts/session/agents.ts";
import { agentBack } from "../../parts/session/agents-list.ts";
import { agentNewKeys } from "../../parts/session/agentnew.tsx";
import { $, bar, newChat, PANE, S } from "../../stores/bar/core.ts";
import { closeFilesMenu } from "../../parts/session/files.ts";
import { viewerKeys } from "../../parts/session/media.tsx";
import { viewerShown } from "../../parts/session/viewer-overlay.tsx";
import { newTerminal } from "../../parts/session/media.ts";
import { waitingBack, waitingKeys } from "../../parts/bar/waiting.ts";
import { windowTakes } from "../../ui/windowkeys.ts";
import { invoke, useBuildCapabilities } from "../../ui/tauri.ts";
import { dialogOpen } from "../../ui/parts.tsx";

// ---------- Keys ----------

/// Normalize events dispatched on the document to its body.
const target = (event: KeyboardEvent): Element => event.target instanceof Element ? event.target : document.body;

function back() {
  if (closeAgentNewMenus()) return;
  if (S.view === "agent" || S.view === "agentnew" || S.view === "agents") return agentBack();
  if (S.view === "waiting" && waitingBack()) return;
  if (S.view === "machines") return void import("../../screens/settings/settings.tsx").then(m => m.renderSettings());
  if (!PANE) invoke("hide_bar");
}

/// In the window, whether the pane is the view on screen; Home takes the keys
/// while it shows.
let paneMounted = false;

/// Reads every older entry and what the turn folds stand for, so that none is lost to Find. A chat
/// read anew meanwhile, as rows of it moved, holds less again and is read once more.
async function readAll() {
  for (let round = 0; round < 2; round++) {
    const anew = opening.anew();

    try {
      await loadOlder(true);
      await loadFolds(AG.page?.entries.flatMap((en, i) => en.fold?.kind === "Turn" && AG.page ? [AG.page.earlier + i] : []) ?? []);
    } catch (e) {
      if (opening.anew() === anew) throw e;
      continue;
    }

    if (opening.anew() === anew) return;
  }

  throw new Error("read anew again");
}

export function mountPane(on: boolean) { paneMounted = on; }
document.addEventListener("keydown", e => {
  const cmd = commandKey(e) && !(WINDOWS && e.target instanceof Element && e.target.closest(".tm-term"));
  if (PANE && !paneMounted) return;
  // A key meant for the sidebar (Enter on a row) is not the pane's.
  const t = target(e);
  if (PANE && !cmd && t !== document.body && !bar.contains(t)) return;
  // The window's palette and pages are the window's.
  if (PANE && cmd && windowTakes(e.key)) return;
  // ⌃` opens a terminal in the session's folder, in its pane.
  // In a browser tab on Windows or Linux Control is the app's modifier too.
  if (S.view === "agent" && e.ctrlKey && (!cmd || !useBuildCapabilities.getState().app_window) && e.key === "`") { e.preventDefault(); return newTerminal(); }
  // Keys typed into a terminal of the pane are the terminal's: Tab, Esc
  // and the arrows go to the shell.
  if (!cmd && t instanceof Element && t.closest(".tm-term")) return;
  if (!e.isComposing && e.key === "Escape" && closeChatFind()) { e.preventDefault(); return; }
  if (cmd && !e.altKey && !e.isComposing && e.key.toLowerCase() === "g" && stepChatFind(e.shiftKey ? -1 : 1)) { e.preventDefault(); return; }

  if (cmd && !e.altKey && !e.shiftKey && !e.isComposing && e.key.toLowerCase() === "f" && S.view === "agent" && !dialogOpen()) {
    const body = $<ChatBody>("#agbody");

    if (body) {
      e.preventDefault();
      const log = () => body.querySelector<HTMLElement>(".dcoderlog");
      openChatFind({
        body,
        sources: () => { const l = log(); return l ? logSearchSources(l) : [{ key: "chat", row: "", root: body }]; },
        // A turn opens only for a row it does not draw.
        reveal: (key, row) => {
          const turn = revealLogUnit(body, key);
          if (!turn || rowSources(key, turn).some(source => source.row === row)) return;
          openFoundTurn(key);
          revealLogUnit(body, key);
        },
        closed: closeFoundTurns,
        watch: changed => { const l = log(); return l ? watchLogSearch(l, changed) : () => {}; },
        // Folded messages are read too, so that none is lost to Find.
        prepare: readAll,
      });
      return;
    }
  }

  if (e.key === "Escape" && closeFilesMenu()) { e.preventDefault(); return; }
  // Full screen covers the window from outside the bar.
  if (viewerShown()) return viewerKeys(e, cmd);
  if (cmd && e.key === "/") { e.preventDefault(); return void import("../../ui/shortcutsheet.tsx").then(m => m.toggleShortcuts()); }
  if (e.key === "Escape") { e.preventDefault(); return back(); }
  if (agentNewKeys(e, cmd) || agentKeys(e, cmd) || waitingKeys(e, cmd)) return;
  const key = e.key.toLowerCase();

  if (cmd && e.shiftKey && key === "a") {
    e.preventDefault();
    return newChat();
  }

  if (cmd && e.key === ",") { e.preventDefault(); return void import("../../screens/settings/settings.tsx").then(m => m.renderSettings()); }
  if (cmd && key === "q" && useBuildCapabilities.getState().app_window) { e.preventDefault(); return invoke("quit"); }
  // The window picks the agent's start: the project's while one of its sessions shows.
  if (cmd && !e.shiftKey && key === "n") { e.preventDefault(); return newChat(); }
});
