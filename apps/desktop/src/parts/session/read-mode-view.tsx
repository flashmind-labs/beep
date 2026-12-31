import { useEffect, useLayoutEffect } from "react";
import { useStore } from "zustand";
import { agentMessage } from "../../stores/agents/session-frame-state.ts";
import { Icon } from "../../ui/icons.tsx";
import { Button } from "../../ui/kit.tsx";
import { onPhone } from "../../ui/platform.ts";
import type { ChatBody } from "../../ui/turn.ts";
import { fillLog, logUnitsOf, mountedTurnOf, revealLogUnit } from "./logwindow.tsx";
import {
  clearReadEndPin,
  closeReadMode,
  leaveReadMode,
  openReply,
  promptOfTurn,
  READ_MODE_LEFT,
  readMode,
  rememberedPageOf,
  turnPage,
  type OpenReply,
  type Pull,
  type PullWay,
} from "./read-mode.ts";
import { headings, LEAD } from "./reply-dom.ts";

// Read mode chrome above and below `#agbody`, plus edge-pull prompt navigation.

/// Share of `#agbody`'s height the reader scrolls past a page's edge to jump to the adjacent prompt.
const PAST = 0.5;
/// Wheel events further apart than this, in ms, start a fresh gesture.
const GESTURE_MS = 150;
/// Time after the last wheel event, in ms, before an incomplete pull resets.
const LET_GO_MS = 700;
/// Pixels per wheel line for line-mode wheel devices.
const LINE = 20;

const place = ({ page, titles, running }: OpenReply) =>
  `${page + 1} of ${titles.length}${running ? " so far" : ""}`;

const useOpen = (body: ChatBody) =>
  useStore(readMode, ({ open }) => open?.body === body ? open : null);

function leave() {
  closeReadMode();
  agentMessage.current?.focus({ preventScroll: true });
}

/// Above `#agbody`: exit button, prompt title, and current page indicator.
export function ReadHead({ body }: { body: ChatBody }) {
  const open = useOpen(body);
  const pull = useStore(readMode, state => state.open?.body === body ? state.pull : null);
  const shown = open !== null;

  useEffect(() => {
    const onLeft = () => { fillLog(body, false); };
    body.addEventListener(READ_MODE_LEFT, onLeft);
    return () => body.removeEventListener(READ_MODE_LEFT, onLeft);
  }, [body]);

  useLayoutEffect(() => {
    if (!open?.atEnd) return;
    const pin = () => {
      if (readMode.getState().open?.atEnd) body.scrollTop = body.scrollHeight;
    };
    pin();
    const log = body.querySelector(".dcoderlog");
    const sized = new ResizeObserver(pin);
    sized.observe(body);
    if (log) sized.observe(log);
    const release = () => clearReadEndPin();
    body.addEventListener("wheel", release, { passive: true });
    body.addEventListener("pointerdown", release, { passive: true });
    body.addEventListener("touchstart", release, { passive: true });
    return () => {
      sized.disconnect();
      body.removeEventListener("wheel", release);
      body.removeEventListener("pointerdown", release);
      body.removeEventListener("touchstart", release);
    };
  }, [body, open?.text, open?.page, open?.atEnd]);

  useEffect(() => shown ? watchPull(body) : undefined, [body, shown]);
  if (!open) return null;

  const phone = onPhone();
  return (
    <div className="dread dread-head">
      <Button
        look="quiet"
        small
        className="dread-close"
        aria-label="Leave Read mode"
        title={phone ? "Leave Read mode" : "Leave Read mode (Esc)"}
        onClick={leave}
      >
        <Icon name="cross" size={14} />
      </Button>
      <b title={open.prompt}>{open.prompt}</b>
      <span aria-live="polite">{place(open)}</span>
      {pull?.way === -1 && <PullBar pull={pull} />}
    </div>
  );
}

/// Below `#agbody`: previous and next section buttons for the active Read mode reply.
export function ReadFoot({ body }: { body: ChatBody }) {
  const open = useOpen(body);
  const pull = useStore(readMode, state => state.open?.body === body ? state.pull : null);
  if (!open) return null;

  const { page, titles, running } = open;
  const last = page === titles.length - 1;

  return (
    <div className="dread dread-foot" role="group" aria-label="Pages of this reply">
      <button
        type="button"
        className="prev"
        disabled={page === 0}
        aria-label={page ? `Previous: ${titles[page - 1]}` : "Previous"}
        onClick={() => turnPage(page - 1)}
      >
        <Icon name="caretLeft" size={14} />
        <span>{titles[page - 1] ?? "Previous"}</span>
      </button>
      <button
        type="button"
        className="next"
        disabled={last}
        aria-label={last ? "Next" : `Next: ${titles[page + 1]}`}
        onClick={() => turnPage(page + 1)}
      >
        <span>{titles[page + 1] ?? (running ? "Writing…" : "End")}</span>
        <Icon name="caretRight" size={14} />
      </button>
      {pull?.way === 1 && <PullBar pull={pull} />}
    </div>
  );
}

function PullBar({ pull }: { pull: Pull }) {
  return (
    <div className="dpull" aria-hidden="true">
      <span>Keep scrolling: {pull.to}</span>
      <i><i style={{ transform: `scaleX(${Math.min(1, pull.done)})` }} /></i>
    </div>
  );
}

interface Stop {
  name: string;
  turnKey: string;
  sameTurnReply: HTMLElement | null;
}

const longRepliesIn = (turnEl: Element) =>
  [...turnEl.querySelectorAll<HTMLElement>(".dcoderen.agent .reply-body")].filter(reply => headings(reply).length > 0);

function stopFrom({ body, text, turnKey, prompt }: OpenReply, way: PullWay): Stop | null {
  const units = logUnitsOf(body);
  const currentTurn = text.closest<HTMLElement>(".agturn");

  if (currentTurn) {
    const own = longRepliesIn(currentTurn);
    const beside = own[own.indexOf(text) + way];
    if (beside && turnKey) {
      return { name: prompt, turnKey, sameTurnReply: beside };
    }
  }

  if (!units.length || !turnKey) return null;
  const at = units.findIndex(unit => unit.key === turnKey);
  if (at < 0) return null;

  const nextUnit = units[at + way];
  if (!nextUnit) return null;

  const mounted = mountedTurnOf(body, nextUnit.key);
  const name = nextUnit.prompt || promptOfTurn(mounted) || (way > 0 ? "Next reply" : "Previous reply");
  return { name, turnKey: nextUnit.key, sameTurnReply: null };
}

function goTo(stop: Stop, way: PullWay, body: ChatBody) {
  if (stop.sameTurnReply) {
    const count = headings(stop.sameTurnReply).length;
    openReply(stop.sameTurnReply, Math.min(rememberedPageOf(stop.sameTurnReply), Math.max(0, count - 1)), way > 0 ? "start" : "end", false, stop.name);
    return;
  }

  leaveReadMode();
  const turnEl = revealLogUnit(body, stop.turnKey);
  if (!turnEl) return;

  const targetReply = longRepliesIn(turnEl).at(way > 0 ? 0 : -1) ?? null;
  if (targetReply) {
    const count = headings(targetReply).length;
    const running = !!targetReply.closest(".agturn")?.querySelector(".dlive.live");
    openReply(targetReply, Math.min(rememberedPageOf(targetReply), Math.max(0, count - 1)), way > 0 ? "start" : "end", running, stop.name);
    return;
  }

  body.stuck = false;
  const at = turnEl.getBoundingClientRect(), view = body.getBoundingClientRect();
  body.scrollTop += way > 0 ? at.top - view.top - LEAD : at.bottom - view.bottom + LEAD;
  fillLog(body, false);
}

function scrollsInside(target: EventTarget | null, body: ChatBody, way: PullWay): boolean {
  for (let element = target instanceof Element ? target : null; element && element !== body; element = element.parentElement) {
    if (!/auto|scroll/.test(getComputedStyle(element).overflowY)) continue;
    if (way > 0 ? element.scrollHeight - element.clientHeight - element.scrollTop > 1 : element.scrollTop > 0) return true;
  }
  return false;
}

function takeGlide(body: ChatBody) {
  const stop = () => body.removeEventListener("wheel", take, true);
  let timer = window.setTimeout(stop, GESTURE_MS);
  const take = (event: WheelEvent) => {
    event.preventDefault();
    event.stopImmediatePropagation();
    clearTimeout(timer);
    timer = window.setTimeout(stop, GESTURE_MS);
  };
  body.addEventListener("wheel", take, { capture: true, passive: false });
}

/// Watches edge wheel pulls while `body` is in Read mode.
function watchPull(body: ChatBody): () => void {
  let last = -Infinity, counts = false, pulled = 0, letGo = 0;
  let stop: Stop | null = null;

  const show = (pull: Pull | null) => {
    readMode.setState({ pull });
    if (pull) body.setAttribute("data-pull", pull.way > 0 ? "next" : "previous");
    else body.removeAttribute("data-pull");
  };
  const giveUp = () => {
    clearTimeout(letGo);
    if (pulled) show(null);
    pulled = 0;
  };

  const wheel = (event: WheelEvent) => {
    const { open } = readMode.getState();
    if (open?.body !== body || event.defaultPrevented || event.ctrlKey || !event.deltaY || Math.abs(event.deltaX) > Math.abs(event.deltaY)) {
      return;
    }

    const way: PullWay = event.deltaY > 0 ? 1 : -1;
    const atEdge = (way > 0 ? body.scrollHeight - body.clientHeight - body.scrollTop <= 1 : body.scrollTop <= 0)
      && !scrollsInside(event.target, body, way);
    if (event.timeStamp - last > GESTURE_MS) counts = atEdge;
    last = event.timeStamp;
    if (!atEdge || Math.sign(pulled) === -way) giveUp();
    if (!atEdge || !counts) return;

    if (!pulled) stop = stopFrom(open, way);
    if (!stop) return;

    event.preventDefault();
    pulled += event.deltaMode === WheelEvent.DOM_DELTA_LINE ? event.deltaY * LINE : event.deltaY;
    const done = Math.abs(pulled) / Math.max(1, body.clientHeight * PAST);
    clearTimeout(letGo);
    if (done < 1) {
      letGo = window.setTimeout(giveUp, LET_GO_MS);
      show({ way, to: stop.name, done });
      return;
    }

    const target = stop;
    stop = null;
    giveUp();
    takeGlide(body);
    goTo(target, way, body);
  };

  body.addEventListener("wheel", wheel, { passive: false });
  return () => {
    body.removeEventListener("wheel", wheel);
    giveUp();
  };
}
