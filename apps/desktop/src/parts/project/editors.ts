// "Open in" for a project's checkout. On this computer: the editors installed here, read
// once from the app, Zed first. In a browser, on another machine: links the editors take.
import { invoke, buildCapabilities, useBuildCapabilities } from "../../ui/tauri.ts";
import { notice } from "../session/viewer-overlay.tsx";
import { isMobile, onPhone } from "../../ui/platform.ts";
import { openMenu, renameSheet, type MenuItem, type MenuLine } from "../../ui/menu.tsx";
import { ensureMac, MACHINES } from "../../stores/machines/machine-store.ts";

/// An installed editor (EditorRow).
export interface EditorRow {
  id: string;
  name: string;
}

export const CHEV = '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg>';

let installed: EditorRow[] | null = null;
let reading = false;
const waiting = new Set<() => void>();

/// The header's buttons for `folder`: the first editor found, the others in
/// a menu beside it; none without a folder or an editor. The first call
/// reads the editors and redraws every waiting header once they are in.
export function editorsFor(folder: string | null | undefined, redraw: () => void): EditorRow[] {
  if (onPhone()) return [];
  if (installed === null) waiting.add(redraw);

  if (installed === null && !reading) {
    reading = true;
    buildCapabilities().then(can => can.native_files ? invoke<EditorRow[]>("editors") : []).then(
      rows => {
        installed = rows;
        reading = false;
        const redraws = [...waiting];
        waiting.clear();
        for (const draw of redraws) draw();
      },
      e => { reading = false; waiting.clear(); console.warn("editors:", e); },
    );
  }

  return folder ? installed ?? [] : [];
}

export function openEditor(ed: EditorRow, folder: string) {
  return launch(ed, folder);
}

/// Opens `folder` in the first installed editor, as the header's Open in button does.
export async function openInEditor(folder: string) {
  try {
    const [first] = await invoke<EditorRow[]>("editors");
    if (first) await launch(first, folder);
    else notice("No supported editor is installed. Install Zed, VS Code or Cursor, then restart Beep.", { bad: true });
  } catch (err) {
    notice(`Could not find an editor: ${err}`, { bad: true });
  }
}

async function launch(editor: EditorRow, folder: string) {
  try {
    await invoke("open_in_editor", { editor: editor.id, path: folder });
  } catch (err) {
    notice(`Could not open ${editor.name}: ${err}. Try opening ${editor.name} directly.`, { bad: true });
  }
}

/// The editors that open a folder of another machine over SSH, from a link a browser follows.
export const REMOTE_EDITORS = [{ id: "vscode", name: "VS Code" }, { id: "cursor", name: "Cursor" }, { id: "zed", name: "Zed" }] as const;
type RemoteEditor = typeof REMOTE_EDITORS[number]["id"];

/// A folder of another machine.
export interface RemoteFolder { machine: string; name: string; folder: string }

/// Where this browser keeps the SSH name its computer has for `machine`: the server never
/// hears it, as each computer has names of its own.
const sshKey = (machine: string) => `beep-ssh:${machine}`;

/// A name `ssh` takes, or a user and a host. Nothing that a link or a command reads otherwise.
function sshName(text: string | null): string | null {
  return text !== null && /^[A-Za-z0-9._@][A-Za-z0-9._@-]*$/.test(text) ? text : null;
}

export const keptSshName = (machine: string) => sshName(localStorage.getItem(sshKey(machine)));

/// `folder` as the path of a link: a Windows drive follows a slash. None for any other shape,
/// nor with a `.` or `..` part, which a browser resolves into the SSH name before it.
function linkPath(folder: string): string | null {
  if (folder.split(/[\\/]/).some(part => part === "." || part === "..")) return null;
  const parts = (path: string) => path.split(/[\\/]/).map(encodeURIComponent).join("/");
  const drive = /^([A-Za-z]:)[\\/](.*)$/.exec(folder);
  if (drive) return `/${drive[1]}/${parts(drive[2] ?? "")}`;
  return folder.startsWith("/") ? folder.split("/").map(encodeURIComponent).join("/") : null;
}

/// Whether a link can name `folder`.
export const linkable = (folder: string) => linkPath(folder) !== null;

/// The link that opens `folder` of the machine `ssh` names in `editor`.
function editorLink(editor: RemoteEditor, ssh: string, path: string) {
  switch (editor) {
    case "vscode":
    case "cursor": return `${editor}://vscode-remote/ssh-remote+${ssh}${path}`;
    case "zed": return `zed://ssh/${ssh}${path}`;
  }
}

/// Follows `link` as a click on it would.
function follow(link: string) {
  const anchor = document.createElement("a");
  anchor.href = link;
  document.body.append(anchor);
  anchor.click();
  anchor.remove();
}

/// Asks for the SSH name of `at`'s machine, then does `then` with it.
export function askSshName(at: RemoteFolder, then: (ssh: string) => void = () => {}) {
  renameSheet({
    title: `SSH name of ${at.name} on your computer`,
    value: keptSshName(at.machine) ?? "",
    run: async text => {
      const ssh = sshName(text);
      if (!ssh) throw "Use letters, digits, dots, underscores, @ and hyphens, and do not start with a hyphen.";
      localStorage.setItem(sshKey(at.machine), ssh);
      then(ssh);
    },
  });
}

export function openRemote(editor: RemoteEditor, at: RemoteFolder) {
  const path = linkPath(at.folder);
  if (path === null) return;
  const open = (ssh: string) => follow(editorLink(editor, ssh, path));
  const kept = keptSshName(at.machine);
  if (kept) open(kept);
  else askSshName(at, open);
}

/// The folders of `where` an editor on the user's own computer can open from a browser: those
/// of machines other than the server, which runs no SSH. Which one that is must be read
/// first: until then there are none, and `read` runs once it is.
export function remoteFolders(where: readonly { id: string; name: string; folder: string | null }[], read?: () => void): RemoteFolder[] {
  if (useBuildCapabilities.getState().app_window || isMobile()) return [];
  if (!MACHINES.mac) {
    void ensureMac().then(read, (error: unknown) => console.warn("this computer's state:", error));
    return [];
  }

  return where.flatMap(r => r.id !== MACHINES.mac?.id && r.folder && linkable(r.folder) ? [{ machine: r.id, name: r.name, folder: r.folder }] : []);
}

/// The menu lines that open a folder of `folders`, under its machine's name when there are more.
export function remoteEditorItems(folders: readonly RemoteFolder[]): MenuItem[] {
  const items = (at: RemoteFolder) => [
    ...REMOTE_EDITORS.map(editor => ({ label: editor.name, on: () => openRemote(editor.id, at) })),
    { label: "SSH name", detail: keptSshName(at.machine) ?? "Not set", on: () => askSshName(at) },
  ];
  const [only, ...more] = folders;
  return only && !more.length ? items(only) : folders.map(at => ({ kind: "section" as const, label: at.name, items: items(at) }));
}

/// A menu's "Open in" line for `folders`: its lines, with a way `back` to the menu.
export function remoteEditorsLine(e: MouseEvent, folders: readonly RemoteFolder[], back: () => void): MenuLine {
  return { label: "Open in", icon: "paneText", chevron: true, on: () => openMenu(e, "Open in", [
    { label: "Back", icon: "back", on: back },
    { kind: "separator" },
    ...remoteEditorItems(folders),
  ]) };
}
