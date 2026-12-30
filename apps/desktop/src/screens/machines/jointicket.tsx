// "Link another desktop": this computer joins the mesh that issued the ticket.
// A desktop alone in its own mesh leaves it and brings its settings along.
import { flushSync } from "react-dom";
import { hostName, invoke } from "../../ui/tauri.ts";
import { openSheet } from "../../ui/parts.tsx";
import { JoinTicketSheet } from "./jointicket-view.tsx";

export const joinTicket = (ticket: string) => invoke("mesh_join", { ticket });

let open: ReturnType<typeof openSheet> | null = null;

/// What the action is called: a server a browser shows joins the user's desktop.
export const linkLabel = () => hostName() === "this server" ? "Link your desktop" : "Link another desktop";

/// Whether this is a server that no other machine is linked to, so its page offers the link.
export const unlinkedServer = (machines: readonly { companion?: boolean }[] | null) =>
  hostName() === "this server" && !!machines && machines.filter(machine => !machine.companion).length <= 1;

/// Opens the sheet over the window. `options.onClose` runs once it closes.
export function openJoinTicket(options: { onClose?: () => void } = {}) {
  if (open) return;
  const sheet = open = openSheet(linkLabel(), "am-sheet", {
    onClose: () => { open = null; options.onClose?.(); },
  });
  flushSync(() => sheet.render(<JoinTicketSheet title={linkLabel()} server={hostName() === "this server"} done={sheet.close} join={joinTicket} />));
}
