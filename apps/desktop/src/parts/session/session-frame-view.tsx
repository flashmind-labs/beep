import { isValidElement, memo, useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { useStore, type StoreApi } from "zustand";
import { HintView } from "../bar/hints-view.tsx";
import { FieldPlaceStrip, SessionHead, type SessionHeadProps } from "./session-frame.tsx";
import { AgentsSlot } from "./agents-view.tsx";
import { useMobileLayout } from "../../ui/kit.tsx";
import { StashIndicator } from "./stash-hints.tsx";
import type { ChatBody } from "../../ui/turn.ts";
import { SceneFloor } from "../../ui/painted-art.tsx";
import { conversationAppearance } from "../../ui/conversation-appearance.ts";
import { PaneDock, PaneDropZone, PaneMain, PaneRight, PaneShell } from "./dock-view.tsx";
import { onLogDrawn, promptMarks, revealLogUnit } from "./logwindow.tsx";
import { ReadFoot, ReadHead } from "./read-mode-view.tsx";
import { syncJump } from "./logview.tsx";
import type { AgentHintsModel, FrameState } from "../../stores/agents/session-frame-state.ts";

/// The bar's session page, drawn from its frame's store. Each slot subscribes to
/// its own slice so head or hints updates leave the log, composer and pane alone.
export function SessionFrame({ store }: { store: StoreApi<FrameState> }) {
  const placed = useStore(store, state => state.frame.place !== null);

  return <>
    <SessionHeadSlot store={store} />
    <PaneShell>
      <PaneMain>
        <SessionConversation store={store} />
        <PaneDock dock="bottom" placed={placed} />
      </PaneMain>
      <PaneRight>
        <PaneDock dock="right" placed={placed} />
        <PaneDock dock="rightBottom" placed={placed} />
      </PaneRight>
      <PaneDropZone />
      <AgentsSlotView store={store} />
    </PaneShell>
  </>;
}

/// The Agents view of the session the head names; a draft's head names none.
const AgentsSlotView = memo(function AgentsSlotView({ store }: { store: StoreApi<FrameState> }) {
  const head = useStore(store, state => state.frame.head);
  const phone = useMobileLayout();
  return !phone && isValidElement<SessionHeadProps>(head) && head.type === SessionHead
    ? <AgentsSlot machine={head.props.machineId} session={head.props.session} /> : null;
});

const SessionHeadSlot = memo(function SessionHeadSlot({ store }: { store: StoreApi<FrameState> }) {
  const head = useStore(store, state => state.frame.head);
  return <div className="dhead ag-head" data-tauri-drag-region="">{head}</div>;
});

const SessionConversation = memo(function SessionConversation({ store }: { store: StoreApi<FrameState> }) {
  const body = useStore(store, state => state.frame.body);
  const field = useStore(store, state => state.frame.field);
  const project = useStore(store, state => state.frame.hints.project);
  // Only a draft has no field of its own: a chat's words keep a plain background.
  return <div className="agconv" id="agconv">{field === null && project !== null && <SceneFloor project={project} />}<ReadHead body={body} /><BodySlot body={body} /><ReadFoot body={body} />{field}<FieldPlaceSlot store={store} /><SessionHintsSlot store={store} /></div>;
});

const FieldPlaceSlot = memo(function FieldPlaceSlot({ store }: { store: StoreApi<FrameState> }) {
  const place = useStore(store, state => state.frame.place);
  return place && <FieldPlaceStrip {...place} />;
});

const SessionHintsSlot = memo(function SessionHintsSlot({ store }: { store: StoreApi<FrameState> }) {
  const hints = useStore(store, state => state.frame.hints);
  return <AgentHints value={hints} />;
});
function BodySlot({ body }: { body: ChatBody }) {
  const host = useRef<HTMLDivElement>(null);
  const scrollbar = useStore(conversationAppearance, state => state.scrollbar);
  useLayoutEffect(() => { const slot = host.current; slot?.prepend(body); return () => body.remove(); }, [body]);
  return <div ref={host} className="agbodyw">{scrollbar && <ConversationRail body={body}/>}</div>;
}

/// The conversation's scrollbar: where the view is, and a tick at each message
/// the user sent. A tick jumps to its message; the thumb drags.
interface RailView { thumb: { top: number; height: number } | null; ticks: { key: string; top: number; prompt: string }[] }
const NO_RAIL: RailView = { thumb: null, ticks: [] };
/// The thumb's least height, in pixels, so a long log keeps one to grab.
const THUMB_MIN = 24;

function ConversationRail({ body }: { body: ChatBody }) {
  const rail = useRef<HTMLDivElement>(null);
  const promptMarksEnabled = useStore(conversationAppearance, state => state.promptMarks);
  const [view, setView] = useState(NO_RAIL);
  const [peek, setPeek] = useState<string | null>(null);

  useEffect(() => {
    let frame = 0;
    const read = () => {
      frame = 0;
      const box = rail.current, total = body.scrollHeight, shown = body.clientHeight;
      if (!box || total <= shown + 1) return setView(NO_RAIL);
      const height = box.clientHeight, scale = height / total;
      const thumbHeight = Math.round(Math.max(THUMB_MIN, shown * scale) * 2) / 2;
      const thumbTop = Math.round(((body.scrollTop / (total - shown)) * (height - thumbHeight)) * 2) / 2;
      const ticks = (promptMarksEnabled ? promptMarks(body) : []).map(mark => ({ key: mark.key, prompt: mark.prompt, top: Math.round(Math.min(height - 2, mark.top * scale) * 2) / 2 }));
      setView(prior => sameRailView(prior, thumbTop, thumbHeight, ticks) ? prior : { thumb: { top: thumbTop, height: thumbHeight }, ticks });
    };
    const later = () => { frame ||= requestAnimationFrame(read); };
    const sized = new ResizeObserver(later);
    sized.observe(body);
    body.addEventListener("scroll", later, { passive: true });
    const drawn = onLogDrawn(body, later);
    later();
    return () => { cancelAnimationFrame(frame); sized.disconnect(); body.removeEventListener("scroll", later); drawn(); };
  }, [body, promptMarksEnabled]);

  const jump = (key: string) => {
    revealLogUnit(body, key);
    syncJump(body);
  };

  // A press on the track brings that part of the log into view; one on the thumb drags it.
  const press = (event: ReactPointerEvent<HTMLDivElement>) => {
    const box = rail.current, thumb = view.thumb;
    if (!box || !thumb || event.button !== 0 || (event.target as HTMLElement).closest(".tk")) return;
    event.preventDefault();
    const top = box.getBoundingClientRect().top, travel = box.clientHeight - thumb.height;
    const room = body.scrollHeight - body.clientHeight;
    const onThumb = event.clientY - top >= thumb.top && event.clientY - top <= thumb.top + thumb.height;
    const grab = onThumb ? event.clientY - top - thumb.top : thumb.height / 2;
    const follow = (y: number) => {
      body.stuck = false;
      body.scrollTop = travel > 0 ? ((y - top - grab) / travel) * room : 0;
    };
    if (!onThumb) follow(event.clientY);
    const target = event.currentTarget;
    target.setPointerCapture(event.pointerId);
    const move = (moved: PointerEvent) => follow(moved.clientY);
    const up = () => { target.removeEventListener("pointermove", move); target.removeEventListener("pointerup", up); target.removeEventListener("pointercancel", up); };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", up);
    target.addEventListener("pointercancel", up);
  };

  // The message under the pointer, beside its tick.
  const ticks = promptMarksEnabled ? view.ticks : [];
  const shown = ticks.find(tick => tick.key === peek) ?? null;

  return <div className={view.thumb ? "agrail" : "agrail off"} ref={rail} onPointerDown={press}>
    {view.thumb && <div className="th" style={{ top: view.thumb.top, height: view.thumb.height }}/>}
    {ticks.map(tick => <button type="button" className="tk" key={tick.key} style={{ top: tick.top }} aria-label={`Jump to your message: ${tick.prompt.slice(0, 80)}`}
      onClick={() => jump(tick.key)} onPointerEnter={() => setPeek(tick.key)} onPointerLeave={() => setPeek(null)} onFocus={() => setPeek(tick.key)} onBlur={() => setPeek(null)}/>)}
    {shown && <div className="agpeek" style={{ top: shown.top }} aria-hidden="true">{shown.prompt}</div>}
  </div>;
}

function sameRailView(prior: RailView, top: number, height: number, ticks: RailView["ticks"]) {
  return prior.thumb !== null && prior.thumb.top === top && prior.thumb.height === height
    && prior.ticks.length === ticks.length
    && prior.ticks.every((tick, i) => tick.key === ticks[i].key && tick.top === ticks[i].top && tick.prompt === ticks[i].prompt);
}

/// Under the field, only what needs the user: the keys that answer a question, and the stash.
const AgentHints = memo(function AgentHints({ value }: { value: AgentHintsModel }) {
  return <div className="agkeys">{!!value.value.items.length && <HintView value={value.value} slim />}<StashIndicator project={value.project} /></div>;
});
