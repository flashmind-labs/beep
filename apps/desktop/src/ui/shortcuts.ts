// Every keyboard shortcut of the app, by where it works. The Keyboard shortcuts
// sheet (⌘/ and Settings) draws this list and nothing else does.

/// One shortcut: its key caps ("/" between alternatives, a space between keys
/// pressed in turn) and what it does.
interface Shortcut {
  keys: string;
  does: string;
}

export interface ShortcutSection {
  title: string;
  rows: readonly Shortcut[];
}

export const SHORTCUTS: readonly ShortcutSection[] = [
  { title: "Anywhere", rows: [
    { keys: "⌥ ⌥", does: "Open or hide Beep" },
  ] },
  { title: "General", rows: [
    { keys: "⌘= ⌘-", does: "Zoom in, out" },
    { keys: "⌘0", does: "Actual size" },
  ] },
  { title: "Window", rows: [
    { keys: "⌘K", does: "Search" },
    { keys: "⌘B", does: "Notifications" },
    { keys: "⌥Tab", does: "Switch active conversations; hold Option to choose" },
    { keys: "⌥⇧Tab", does: "Previous active conversation" },
    { keys: "⌃Tab", does: "Next running session in this project" },
    { keys: "⌃⇧Tab", does: "Previous running session in this project" },
    { keys: "⌘E", does: "Fold the sidebar; in a conversation or a project's window, hide or show it" },
    { keys: "⇧⌘E", does: "Hide or show the left panel" },
    { keys: "⌘,", does: "Settings" },
    { keys: "⌘/", does: "Keyboard shortcuts" },
    { keys: "⌘N", does: "New agent session" },
    { keys: "⇧⌘N", does: "Open the conversation in a window" },
    { keys: "⌘[", does: "Back" },
    { keys: "⌘]", does: "Forward" },
    { keys: "⌘W", does: "Close tab, else hide" },
    { keys: "esc", does: "End Voice while it shows, else up one page" },
  ] },
  { title: "Projects", rows: [
    { keys: "⇧⌘N", does: "Open project in a window" },
    { keys: "⌘F", does: "Search projects, on the Projects page" },
    { keys: "⌘T", does: "New terminal in the project" },
    { keys: "↩", does: "Start a session from the project input" },
  ] },
  { title: "Find in chat", rows: [
    { keys: "⌘F", does: "Find in the conversation" },
    { keys: "⌘G / ⇧⌘G", does: "Next or previous match, while searching" },
    { keys: "↩", does: "Next match, in the search field" },
    { keys: "⇧↩", does: "Previous match, in the search field" },
    { keys: "esc", does: "Close search" },
  ] },
  { title: "Agent session", rows: [
    { keys: "↩", does: "Send, or steer a running turn" },
    { keys: "⇧↩", does: "New line" },
    { keys: "↑", does: "Edit the newest queued message, in an empty field" },
    { keys: "hold ⌥", does: "Dictate while held" },
    { keys: "⇧tab", does: "Change mode" },
    { keys: "⌘↩", does: "Allow, or start the agent" },
    { keys: "⌘D", does: "Deny" },
    { keys: "⌘.", does: "Stop the turn" },
    { keys: "⇧⌘W", does: "Close session" },
    { keys: "⇧⌘M", does: "Pick the model, on the start form and in a conversation" },
    { keys: "↑ ↓", does: "Move through models, in the model search" },
    { keys: "⌃S", does: "Stash the message" },
    { keys: "⌃P", does: "Bring back the last stashed message" },
    { keys: "⌘U", does: "Open or fold thoughts" },
    { keys: "⌘Y", does: "Open or fold commands" },
    { keys: "⇧⌘Y", does: "Open or fold the last command" },
    { keys: "home / ⌘↑", does: "Top of the log" },
    { keys: "end / ⌘↓", does: "End of the log" },
  ] },
  { title: "Side pane", rows: [
    { keys: "⌘J Right", does: "Hide or show the right pane" },
    { keys: "⌘J Down", does: "Hide or show the bottom pane" },
    { keys: "⌘1", does: "Focus chat" },
    { keys: "⌘2-9", does: "Pane tab by its place" },
    { keys: "⌘O", does: "Open folder in the editor, or from the bar the session in the window" },
    { keys: "⇧esc", does: "Zoom the pane" },
    { keys: "⌃tab", does: "Next tab" },
    { keys: "⌃⇧tab", does: "Previous tab" },
    { keys: "esc", does: "Terminal back to the input" },
  ] },
  { title: "Terminals", rows: [
    { keys: "Shift+Esc", does: "Focus the selected terminal on the Terminals page" },
    { keys: "⌘N", does: "New terminal like this one" },
    { keys: "⌃`", does: "New terminal in the session folder" },
    { keys: "⌃← / ⌥←", does: "Word back" },
    { keys: "⌃→ / ⌥→", does: "Word forward" },
    { keys: "⌘←", does: "Line start" },
    { keys: "⌘→", does: "Line end" },
    { keys: "⌥⌫", does: "Delete word" },
    { keys: "⌘⌫", does: "Delete to line start" },
    { keys: "⌥⌦", does: "Delete next word" },
  ] },
  { title: "Review", rows: [
    { keys: "j", does: "Next file" },
    { keys: "k", does: "Previous file" },
    { keys: "x", does: "Fold the file" },
    { keys: "/", does: "Filter files" },
    { keys: "⌘↩", does: "Add the comment" },
  ] },
  { title: "Search", rows: [
    { keys: "↑ ↓", does: "Move" },
    { keys: "↩", does: "Open" },
    { keys: "→", does: "Open a project's sessions" },
    { keys: "←", does: "Back to search results" },
    { keys: "tab", does: "Back to the input" },
    { keys: "esc", does: "Close" },
  ] },
  { title: "Sheets and menus", rows: [
    { keys: "esc", does: "Close" },
    { keys: "↑ ↓", does: "Move in a menu" },
    { keys: "⌘↩", does: "Confirm a sheet" },
  ] },
];

/// Keys a tab never gets: the browser's own for its tabs and windows. A window of its own does.
const NOT_IN_A_TAB = /⌘[wtnrl0-9](?![a-z])|⌃⇧?tab/i;

/// The key of the editor, which a server has not.
const OPENS_AN_EDITOR = /⌘o(?![a-z])/i;

/// A terminal reads these as Command keys, which only Apple's keyboards have.
const APPLE_LINE_KEYS = /^⌘[←→⌫]$/;

/// The shortcuts that work in a browser: it zooms by itself, keeps its own in a tab (not in a
/// window of the app's `own`) and opens nothing from outside. Only Apple's leave ⌥Tab to the
/// page, and there is no voice.
export function tabShortcuts(sections: readonly ShortcutSection[], apple: boolean, own = false): ShortcutSection[] {
  return sections.filter(s => s.title !== "Anywhere" && s.title !== "General").map(s => ({
    title: s.title,
    rows: s.rows.filter(r => !OPENS_AN_EDITOR.test(r.keys) && (own || !NOT_IN_A_TAB.test(r.keys)) && !r.does.startsWith("Dictate") && (apple || !/⌥⇧?Tab/.test(r.keys) && !APPLE_LINE_KEYS.test(r.keys)))
      .map(r => r.does.startsWith("End Voice") ? { ...r, does: "Up one page" } : r),
  }));
}

/// Case and spaces ignored: "⌘k" finds ⌘K.
const squash = (s: string) => s.toLowerCase().replace(/\s+/g, "");

/// The rows that match what was typed in the filter, in their sections: by a word of
/// what they do, by their keys, or all of a section whose title matches.
export function filterShortcuts(sections: readonly ShortcutSection[], query: string): ShortcutSection[] {
  const q = squash(query);
  if (!q) return [...sections];
  const out: ShortcutSection[] = [];

  for (const s of sections) {
    if (squash(s.title).includes(q)) { out.push(s); continue; }
    const rows = s.rows.filter(r => squash(r.does).includes(q) || squash(r.keys).includes(q));
    if (rows.length) out.push({ title: s.title, rows });
  }

  return out;
}
