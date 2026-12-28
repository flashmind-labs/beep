import { openMenu } from "../../ui/menu.tsx";
import { askSshName, CHEV, keptSshName, openEditor, openRemote, REMOTE_EDITORS, type EditorRow, type RemoteFolder } from "./editors.ts";
import { Button } from "../../ui/kit.tsx";

export function ProjectEditors({ editors, folder }: { editors: EditorRow[]; folder: string }) {
  const [first, ...rest] = editors;
  if (!first) return null;
  const open = (editor: EditorRow) => void openEditor(editor, folder);
  return <><Button look="quiet" small title={folder} onClick={() => open(first)}>Open in {first.name}</Button>{!!rest.length && <Button look="quiet" small title="Other editors" aria-label="Other editors" onClick={event => openMenu(event.nativeEvent, "Open in", rest.map(editor => ({ label: editor.name, on: () => open(editor) })))} dangerouslySetInnerHTML={{ __html: CHEV }} />}</>;
}

/// "Open in" in a browser: the editors of the user's computer, on the folders of other
/// machines.
export function RemoteEditors({ folders }: { folders: RemoteFolder[] }) {
  const items = (at: RemoteFolder) => {
    const ssh = keptSshName(at.machine);
    return [
      ...REMOTE_EDITORS.map(editor => ({ label: editor.name, on: () => openRemote(editor.id, at) })),
      { label: "SSH name", detail: ssh ?? "Not set", on: () => askSshName(at) },
    ];
  };
  return <Button look="quiet" small onClick={event => openMenu(event.nativeEvent, "Open in", folders.length === 1 && folders[0]
    ? items(folders[0])
    : folders.map(at => ({ kind: "section" as const, label: at.name, items: items(at) })))}>Open in <span style={{ display: "contents" }} dangerouslySetInnerHTML={{ __html: CHEV }} /></Button>;
}
