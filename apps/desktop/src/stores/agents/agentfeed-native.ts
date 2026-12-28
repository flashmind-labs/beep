// The transport of a session feed over the native `agent_follow` stream, shared by every window that follows sessions.
import { Channel, invoke } from "../../ui/tauri.ts";
import { transcriptKey, transcripts, type TranscriptCursor } from "./transcript-cache-state.ts";
import { type OpenAgent, where } from "./agents-state.ts";
import { viewRead } from "./older-state.ts";

/// The cursor a follow goes on from. A page with no fingerprint has none to match, and any `after`
/// makes the node read its whole tail, so it asks for the newest page instead.
const followFrom = (cursor: TranscriptCursor | undefined): TranscriptCursor | null => cursor?.fingerprint ? cursor : null;

/// Opens the follow of `o` as `id`, asking for the newest `last` entries, and calls `receive` with each update.
/// `full` asks for every entry whole.
function openWith<T>(o: OpenAgent, id: string, receive: (update: T) => void, last: number, full = false): Promise<void> {
  const onEvent = new Channel<T>();
  onEvent.onmessage = receive;
  return invoke<void>("agent_follow", { ...where(o), id, last, after: followFrom(transcripts.get(transcriptKey(o))?.cursor), onEvent, full });
}

export const nativeFeed = {
  id: () => crypto.randomUUID(),
  now: () => Date.now(),
  name: transcriptKey,
  later: (ms: number, run: () => void) => { const timer = setTimeout(run, ms); return () => clearTimeout(timer); },
  show: (id: string | null) => { void invoke("agent_follow_show", { id }).catch(e => console.warn("session shown:", e)); },
  open: <T>(o: OpenAgent, id: string, receive: (update: T) => void) => openWith(o, id, receive, viewRead(window.innerHeight)),
  openWith,
  close: (id: string) => { void invoke("agent_unfollow", { id }).catch(e => console.warn("session detach:", e)); },
};
