import { useRef, type MouseEvent } from "react";
import { Icon } from "../../ui/icons.tsx";
import { Button } from "../../ui/kit.tsx";
import { openMenuBy } from "../../ui/menu.tsx";
import { focusBack } from "../../ui/parts.tsx";
import { onPhone } from "../../ui/platform.ts";
import { openDrawing } from "./draw-view.tsx";

interface FilePickerProps {
  attach(files: File[]): unknown;
  /// Sends the message as it stands, with `files`.
  send(files: File[]): unknown;
  disabled?: boolean;
}

/// The + of a composer: pictures and files from the device, or a drawing.
export function FilePicker({ attach, send, disabled = false }: FilePickerProps) {
  const input = useRef<HTMLInputElement>(null);

  const pick = (accept: string) => {
    if (!input.current) return;
    input.current.accept = accept;
    input.current.click();
  };

  const open = (event: MouseEvent<HTMLButtonElement>) => {
    const field = document.activeElement;
    // The menu took the focus from the message field. On a phone it stays away, with the keyboard.
    const then = (run: () => void) => () => { if (!onPhone()) focusBack(field); run(); };

    openMenuBy(event.currentTarget, "Attach", [
      ...onPhone() ? [{ label: "Photos", icon: "image", on: then(() => pick("image/*")) } as const] : [],
      { label: "Files", icon: "doc", on: then(() => pick("")) },
      { label: "Draw", icon: "edit", on: then(() => openDrawing(attach, send)) },
    ]);
  };

  // The tap leaves the message field focused: WebKit moves focus on mousedown even when
  // pointerdown was prevented.
  return <><Button look="quiet" title="Attach files" aria-label="Attach files" aria-haspopup="menu" disabled={disabled} onMouseDown={event => event.preventDefault()} onClick={open}><Icon name="plus" /></Button><input ref={input} type="file" multiple hidden onChange={event => {
    const files = [...(event.currentTarget.files ?? [])];
    event.currentTarget.value = "";
    if (files.length) void attach(files);
  }} /></>;
}
