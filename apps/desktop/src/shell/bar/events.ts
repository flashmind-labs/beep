import "./keys.ts";
import { baseName, linkedPath } from "../../stores/agentpane/media-state.ts";
import { paneSession } from "../../stores/agentpane/pane-state.ts";
import { AG } from "../../stores/agents/agents-state.ts";
import { linkedModel, linkedSession } from "../../stores/agents/nesting-state.ts";
import { bar, PANE, S } from "../../stores/bar/core.ts";
import { openViewer } from "../../parts/session/media.tsx";
import { drawAgentBody } from "../../parts/session/logview.tsx";
import { isOpen, setNote } from "../../parts/session/open-state.ts";
import { openMachineUrl } from "../../parts/session/running.ts";
import { forgetHeight } from "../../stores/bar/size.ts";
import { show } from "./views.ts";
import { copyCode } from "../../parts/session/turnrows.ts";
import { listen } from "../../ui/tauri.ts";

// Only the Option double tap shows the bar without naming a view.
if (!PANE) listen<string | null>("bar-shown", e => { forgetHeight(); show(e.payload); });

// Links in replies open in the browser.
bar.addEventListener("click", e => {
  const t = e.target as HTMLElement;
  // The sanitized markup of replies brings its own copy buttons: a code
  // block's or a quote's copies its text.
  const code = t.closest<HTMLElement>(".dcoderen.agent [data-copy]");
  if (code) return copyCode(code);

  const img = t.closest<HTMLImageElement>(".dcoderen.agent img");

  if (img && !img.closest("a")) {
    const url = img.currentSrc || img.src;
    if (!url) return;
    e.stopImmediatePropagation();
    const saves = url.startsWith("data:");
    const file = img.dataset.name || (img.dataset.file ? baseName(img.dataset.file.split(/[?#]/, 1)[0]) : "");
    const name = file || (saves ? img.alt : "") || undefined;
    return openViewer([{ url, name, caption: name === img.alt ? "" : img.alt, saves }], 0);
  }

  const a = t.closest<HTMLAnchorElement>("a[href]");
  if (!a) return;
  e.preventDefault();
  // A link to a file or another session, not a web address: the session view opens it.
  const href = a.getAttribute("href")!;
  if (linkedPath(href) || linkedSession(href) || linkedModel(href)) return;
  const open = S.view === "agent" ? AG.open : null;
  const machineId = open?.machine_id ?? (S.view === "agent" ? paneSession()?.machine_id : null);
  void openMachineUrl(machineId, a.href, message => {
    if (!open || !isOpen(open)) return;
    setNote(message);
    drawAgentBody();
  });
});

