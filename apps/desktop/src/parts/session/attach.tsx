import { agentMessage } from "../../stores/agents/session-frame-state.ts";
import { showFieldDrop } from "./composer-ui.tsx";
import { hideDropOverlay, PATH_TYPE, SESSION_TYPE, showDropOverlay } from "./drop-overlay.tsx";
import { mentionPicks } from "../../stores/agents/mention-state.ts";
import { pastedFiles } from "../../stores/chat/pics.ts";
import { paneSession } from "../../stores/agentpane/pane-state.ts";
import { addMention } from "../../stores/agents/mentions.ts";
import { insert } from "./compose.tsx";
import { uploadDropped } from "./workdrop.ts";
import { bar, S } from "../../stores/bar/core.ts";

/// Whether the agent view's message field is on screen, to take what is
/// pasted or dropped.
const agentField = () => S.view === "agent" && !!agentMessage.current;

document.addEventListener("paste", e => {
  if (!agentField()) return;
  const files = pastedFiles(e);
  if (!files) return;
  e.preventDefault();
  void uploadDropped(files, null, paneSession()?.cwd ?? "", true);
});

/// Files pasted or dropped on a coding agent session upload to its machine
/// and are mentioned; a picture also attaches inline to the message.
export async function agentDrop(files: Iterable<File>) {
  await uploadDropped([...files], null, paneSession()?.cwd ?? "", true);
}

/// Writes `text` and a space over the selection of `field`, with a space before it when the
/// text before does not end in one.
function insertAtCaret(field: HTMLTextAreaElement, text: string) {
  const from = field.selectionStart;
  const gap = from > 0 && !/\s$/.test(field.value.slice(0, from)) ? " " : "";
  insert(field, `${gap}${text} `);
}

bar.addEventListener("dragover", e => {
  const agent = agentField();
  const types = e.dataTransfer?.types ?? [];

  if (agent && (types.includes(PATH_TYPE) || types.includes(SESSION_TYPE))) {
    if (!(e.target instanceof Element && e.target.closest("#agconv"))) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
    showFieldDrop(true);
    return;
  }

  if (!agent || !types.includes("Files")) return;
  e.preventDefault();
  showDropOverlay(bar);
});
bar.addEventListener("dragleave", e => {
  const into = e.relatedTarget instanceof Element ? e.relatedTarget : null;
  if (!into || !bar.contains(into)) hideDropOverlay();
  if (!into?.closest("#agconv")) showFieldDrop(false);
});
bar.addEventListener("drop", e => {
  hideDropOverlay();
  showFieldDrop(false);
  const path = e.dataTransfer?.getData(PATH_TYPE);

  const link = e.dataTransfer?.getData(SESSION_TYPE);
  const field = agentMessage.current;

  if (field && link && e.target instanceof Element && e.target.closest("#agconv")) {
    e.preventDefault();
    insertAtCaret(field, mentionPicks.restore(link));
    return;
  }

  if (agentField() && path) {
    e.preventDefault();
    addMention(path);
    return;
  }

  if (agentField() && e.dataTransfer?.files.length) {
    e.preventDefault();
    agentDrop(e.dataTransfer.files).then(() => agentMessage.current?.focus());
  }
});
