import type { DragEvent } from "react";
import type { AgentSession } from "../../stores/agents/agents-state.ts";
import { sessionLink } from "../../stores/agents/mention-state.ts";
import { createDocumentScope } from "../../ui/document-root.tsx";
import { ICON } from "../../ui/icons.tsx";

/// The type a row of the tree drags as, its path relative to the session's folder.
export const PATH_TYPE = "application/x-beep-path";

/// The type a chat drags as, its Markdown link (`[title](beep://session/...)`).
export const SESSION_TYPE = "application/x-beep-session";

/// Props that make a chat's row draggable onto a composer, which writes its link.
export function sessionDrag(session: Pick<AgentSession, "id" | "machine_name" | "title" | "reply_html">) {
  return {
    draggable: true,
    onDragStart(event: DragEvent<HTMLElement>) {
      const link = sessionLink(session);
      event.dataTransfer.effectAllowed = "copy";
      event.dataTransfer.setData(SESSION_TYPE, link);
      event.dataTransfer.setData("text/plain", link);
    },
  };
}

// Dropping images and files on a session attaches them too; a path dragged
// from its Files tab onto its conversation is mentioned, and a chat's row
// dragged there is linked.
const dropOverlay = createDocumentScope<"drop">();
let overlaid = false;

/// Covers `host` with the drop hint, once while a drag stays over it.
export function showDropOverlay(host: HTMLElement) {
  if (overlaid) return;
  overlaid = true;
  dropOverlay.set([{ slot: "drop", host, content: <div className="ddrop" id="ddrop"><span style={{ display: "contents" }} dangerouslySetInnerHTML={{ __html: ICON.image }} />Drop images to send, other files to upload</div> }]);
}

/// A drop handled elsewhere, as on the Files tab's tree, ends the overlay.
export const hideDropOverlay = () => { overlaid = false; dropOverlay.remove(["drop"]); };
