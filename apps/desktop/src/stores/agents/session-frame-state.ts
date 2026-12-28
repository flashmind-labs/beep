import type { HintViewModel } from "../../parts/bar/hints-view.tsx";
import { createRef, type ReactNode } from "react";
import { createStore, type StoreApi } from "zustand";
import { flushSync } from "react-dom";
import { type BarPageSlot, openBarPage } from "../bar/bar-page.ts";
import type { ChatBody } from "../../ui/turn.ts";
import type { SessionUsage } from "./agents-state.ts";

export interface AgentHintsModel { value: HintViewModel; project: string | null }
/// Where the open session works and the context it has used, shown under its message field.
export interface FieldPlace { moveKey: string; machine: string; branch: string; usage: SessionUsage | null }
export interface Frame { head: ReactNode; field: ReactNode; place: FieldPlace | null; body: ChatBody; hints: AgentHintsModel }
/// What the session page draws: the frame.
export interface FrameState { frame: Frame }
export interface Owner { page: BarPageSlot; store: StoreApi<FrameState>; frame: Frame; release(): void }
let current: Owner | null = null;

/// The session page's owner while a frame shows.
export const frameOwner = () => current;

export function draw(owner: Owner) {
  // Something replaced the bar's contents: the page box mounts again.
  if (!owner.page.host.isConnected) owner.page.show({ view: "session", props: { store: owner.store } });
  flushSync(() => owner.store.setState({ frame: owner.frame }));
}

export const sessionEditors = createStore<ReactNode>(() => null);

export function setSessionEditors(view: ReactNode) {
  if (sessionEditors.getState() === view) return;
  flushSync(() => sessionEditors.setState(view, true));
}

/// The log body the frame shows, a session's or a draft's, while it is in the page.
export function sessionBody(): ChatBody | null {
  const body = current?.frame.body;
  return body?.isConnected ? body : null;
}

/// The session's message field while the session page shows it.
export const agentMessage = createRef<HTMLTextAreaElement>();
/// The new-agent field while an empty agent view (a draft) shows it.
export const draftMessage = createRef<HTMLTextAreaElement>();

/// The field that takes the keys back from the pane: the session's or the draft's, while shown.
export const shownMessage = () => [agentMessage.current, draftMessage.current].find(field => field?.isConnected) ?? null;

export function showSessionFrame(frame: Frame, _inPlace: boolean, release: () => void) {
  if (!current?.page.host.isConnected || !current.page.isOpen()) {
    const page = openBarPage(() => { const old = current; current = null; old?.release(); });
    const store = createStore<FrameState>(() => ({ frame }));
    const owner: Owner = { page, store, frame, release };
    current = owner;
    flushSync(() => page.show({ view: "session", props: { store } }));
    return;
  }

  // Keep the session frame and pane docks mounted across session switches;
  // only different release hooks clear out.
  const owner = current, previous = owner.release;
  owner.release = release;
  if (previous !== release) previous();
  owner.frame = frame;
  draw(owner);
}

/// Updates the place under the field while the frame shows one.
export function updateFieldPlace(change: Omit<FieldPlace, "moveKey">) {
  const shown = current?.frame.place;
  if (!current || !shown) return;
  const place = { ...shown, ...change };
  if (JSON.stringify(place) === JSON.stringify(shown)) return;
  current.frame = { ...current.frame, place };
  draw(current);
}

const sameHints = (a: AgentHintsModel, b: AgentHintsModel) => a.project === b.project
  && a.value.items.length === b.value.items.length && a.value.items.every((item, i) => item.join("\n") === b.value.items[i].join("\n"));

export function updateSessionHints(hints: AgentHintsModel) {
  if (!current || sameHints(current.frame.hints, hints)) return;
  current.frame = { ...current.frame, hints };
  draw(current);
}
