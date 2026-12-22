// Messages typed for a coding agent, waiting on this device or held by its node.

/// An image waiting to go with a message.
export interface Attached {
  name: string;
  mime: string;
  size: number;
  /// Base64, and as a data URL for its chip.
  data: string;
  url: string;
  /// The original uploaded picture: its path on the session's
  /// machine, or the file waiting for a session to start.
  original: string | File | null;
}

/// A file uploaded for the next message, whose path is in the message's mentions.
export interface AttachedFile {
  name: string;
  mime: string;
  size: number;
  /// An object URL of a picture, for its chip; null for other files.
  preview: string | null;
}

/// A message taken from the field.
export interface Waiting {
  /// What was typed, as the row shows it.
  typed: string;
  /// What goes to the agent: the typed text and an `@path` per mention.
  text: string;
  paths: string[];
  images: Attached[];
  files?: { path: string; file: AttachedFile }[];
  /// The session's folder, where its files upload to.
  root?: string;
  /// Set while its files are still being read: the outbox keeps the words under this token,
  /// and `outbox_attach` completes the message.
  reading?: string;
}

/// A message waiting on this device for its session's machine, as
/// `outbox_list` gives it, without its image data.
export interface OutboxRow {
  id: number;
  how: "prompt" | "steer";
  text: string;
  /// The names of its images.
  images: string[];
  state: "waiting" | "reading" | "resuming" | "uploading" | "sending" | "sent" | "failed";
  /// Why the machine refused a failed one.
  reason: string | null;
  /// For a row the outbox just handed to the machine: the keys it gave the images.
  keys: string[];
}

/// Whether a row is on its way, so it cannot be taken back.
export const outboxBusy = (row: OutboxRow) => row.state === "sending" || row.state === "uploading" || row.state === "resuming" || row.state === "sent";

/// What a waiting row says after its text.
export function outboxNote(row: OutboxRow) {
  switch (row.state) {
    case "waiting": return "waiting for connection";
    case "reading": return "reading files";
    case "resuming": return "resuming";
    case "uploading": return "uploading";
    case "sending": return "sending";
    // The machine has it; its own list shows it from the next update.
    case "sent": return row.how === "steer" ? "after the current step" : "sent";
    case "failed": return row.reason || "not sent";
  }
}

/// What `agent_steer` takes for a message whose files are still uploading: its
/// folder and the token that completes it. Null otherwise.
export interface Attach { root: string; files: { name: string; mime: string; data: string }[]; mentions: string[]; reading?: string }

/// What an ended session needs before a message goes: it resumes, on `model`
/// for Codex, and then takes `pick`.
export interface Resume { model: string | null; pick: { model: string | null; effort: string | null; fast: boolean | null } | null }

/// What `agent_steer` takes beside a message: its files, and the resume of an ended session.
export interface Extras { attach?: Attach | null; resume?: Resume | null }

export function attachOf({ root = "", reading }: { root?: string; reading?: string }): Attach | null {
  return reading ? { root, files: [], mentions: [], reading } : null;
}

/// A message the node holds for the turn, as its list gives it: the words, and the names of
/// the pictures that go with it.
export function heldMessage(text: string) {
  const lines = text.split("\n"), names: string[] = [];
  const words = lines.filter(line => {
    const image = /^\[image: (.+)\]$/i.exec(line.trim());
    if (image) names.push(image[1]);
    return !image;
  });

  return { words: words.join("\n").trim(), names };
}

/// A stop ends when its turn finishes, even if the next turn starts before a read.
export function stopPending(stop: { id: string; turns: number } | null, id: string, active: boolean, turns: number) {
  return stop?.id === id && active && turns <= stop.turns ? stop : null;
}
