import { useEffect, useLayoutEffect, useState, type RefObject } from "react";
import { Button as AriaButton } from "react-aria-components/Button";
import { Menu, MenuItem, MenuTrigger } from "react-aria-components/Menu";
import { Popover } from "react-aria-components/Popover";
import { useStore } from "zustand";
import { atBottom } from "../../stores/agents/logscroll.ts";
import { agentMessage } from "../../stores/agents/session-frame-state.ts";
import { spoken } from "../../ui/format.ts";
import { Icon } from "../../ui/icons.tsx";
import { Button } from "../../ui/kit.tsx";
import { dialogOpen, useDialogRef } from "../../ui/parts.tsx";
import { leaveReadMode, openReply, pageOf, readMode, replyChanged, turnPage } from "./read-mode.ts";
import { bodyOf, headings, replyCardOf, scrollToTop, showPage, STEP, titlesOf } from "./reply-dom.ts";

// Section list and Read mode trigger for long replies with four or more `#` / `##` headings.

/// Distance below the top of `.dbody`, in pixels, at which a heading counts as reached.
const REACHED = 120;

export interface ReplySections {
  titles: readonly string[];
  /// Index of the section currently in view or open in Read mode.
  at: number;
  /// Whether Read mode currently displays this reply.
  reading: boolean;
  /// Scrolls to section `to` (or turns to page `to` in Read mode).
  go(to: number): void;
  /// Opens this reply in Read mode at the active section.
  read(): void;
}

/// Active section index of `text` in the scroll viewport, or null when the reply is off-screen.
function sectionInView(text: HTMLElement): number | null {
  const body = bodyOf(text), card = replyCardOf(text);
  if (!body || !card) return null;

  const view = body.getBoundingClientRect(), own = card.getBoundingClientRect();
  if (own.bottom < view.top || own.top > view.bottom) return null;
  const line = atBottom(body) ? view.bottom : view.top + REACHED;
  return Math.max(0, headings(text).findLastIndex(heading => heading.getBoundingClientRect().top <= line));
}

/// Tracks sections of `.reply-body` in `box`; returns null when it has fewer than four `#`/`##` headings.
export function useReplySections(
  box: RefObject<HTMLDivElement | null>,
  html: string,
  running: boolean,
): ReplySections | null {
  const [titles, setTitles] = useState<readonly string[]>([]);
  const [near, setNear] = useState(0);
  const page = useStore(readMode, state => state.open && state.open.text === box.current ? state.open.page : null);
  const reading = page !== null;
  const sectioned = titles.length > 0;
  const at = Math.min(page ?? near, Math.max(0, titles.length - 1));

  useLayoutEffect(() => {
    const text = box.current;
    if (!text) return;

    if (!html) {
      setTitles(now => now.length === 0 ? now : []);
      return;
    }

    const update = () => {
      const next = titlesOf(text);
      showPage(text, pageOf(text));
      setTitles(now => now.length === next.length && now.every((title, index) => title === next[index]) ? now : next);
    };

    const changes = new MutationObserver(update);
    changes.observe(text, { childList: true, characterData: true, subtree: true });
    update();
    return () => {
      changes.disconnect();
    };
  }, [html]);

  useEffect(() => {
    const text = box.current;
    return () => {
      if (text && pageOf(text) !== null) leaveReadMode();
    };
  }, []);

  useLayoutEffect(() => {
    if (box.current && html) replyChanged(box.current, titles, running);
  }, [titles, running, html]);

  useEffect(() => {
    const text = box.current, body = bodyOf(text);
    if (!text || !body || !sectioned || reading) return;

    let frame = 0;
    const follow = () => {
      frame ||= requestAnimationFrame(() => {
        frame = 0;
        setNear(now => sectionInView(text) ?? now);
      });
    };
    body.addEventListener("scroll", follow, { passive: true });
    follow();
    return () => {
      body.removeEventListener("scroll", follow);
      cancelAnimationFrame(frame);
    };
  }, [reading, sectioned, titles]);

  const go = (to: number) => {
    if (reading) {
      turnPage(to);
      return;
    }
    const heading = box.current ? headings(box.current)[to] : undefined;
    if (heading) scrollToTop(heading, true);
  };

  useEffect(() => {
    const text = box.current;
    if (!text || !reading) return;

    const onKey = (event: KeyboardEvent) => {
      const step = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
      if (!step || event.defaultPrevented || event.shiftKey || event.metaKey || event.altKey || event.ctrlKey || dialogOpen() || !turnsPages(event.target, text)) {
        return;
      }
      event.preventDefault();
      turnPage(at + step);
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [reading, at]);

  useEffect(() => {
    const text = box.current;
    if (!text || !sectioned) return;

    const onStep = (event: Event) => {
      if (!(event instanceof CustomEvent) || typeof event.detail !== "number") return;
      const to = at + event.detail;
      if (to < 0 || to >= titles.length) return;
      event.preventDefault();
      go(to);
    };
    text.addEventListener(STEP, onStep);
    return () => text.removeEventListener(STEP, onStep);
  }, [reading, sectioned, at, titles]);

  if (!sectioned) return null;

  return {
    titles,
    at,
    reading,
    go,
    read: () => {
      if (box.current) openReply(box.current, at, "start", running);
    },
  };
}

/// Arrow keys turn Read mode pages when the composer field is empty or focus sits in the reply / Read mode chrome.
function turnsPages(target: EventTarget | null, text: HTMLElement): boolean {
  if (target === agentMessage.current) return !agentMessage.current?.value;
  if (target === document.body) return true;
  if (!(target instanceof Element)) return false;
  if (target.closest("input, textarea, select, [contenteditable='true'], .tm-term")) return false;
  return !!replyCardOf(text)?.contains(target) || target.closest(".dread") !== null;
}

const place = ({ at, titles }: ReplySections, running: boolean) =>
  `${at + 1} of ${titles.length}${running ? " so far" : ""}`;

/// Section list beside a wide reply, or a single compact dropdown bar above a narrow one.
export function SectionList({ parts, running }: { parts: ReplySections; running: boolean }) {
  const dialog = useDialogRef<HTMLDivElement>();
  const currentTitle = parts.titles[parts.at] ?? "";
  const positionText = place(parts, running);

  return (
    <nav className="dsections" aria-label="Sections of this reply">
      <div className="dsections-top">
        <span className="dsections-name">In this reply</span>
        <div className="dsections-now">
          <MenuTrigger>
            <AriaButton
              className="dsections-trigger"
              aria-label={spoken("Sections of this reply", positionText, currentTitle)}
            >
              <Icon name="caretDown" size={12} />
              <span className="dsections-place">{positionText}</span>
              <b>{currentTitle}</b>
            </AriaButton>
            <Popover ref={dialog} className="dropdown-popover dsections-popover" placement="bottom start" offset={6}>
              <Menu
                className="dropdown-menu"
                aria-label="Sections of this reply"
                selectionMode="single"
                disallowEmptySelection
                selectedKeys={[String(parts.at)]}
                onAction={key => parts.go(Number(key))}
              >
                {parts.titles.map((title, index) => (
                  <MenuItem id={String(index)} key={index} className="dropdown-option" textValue={title}>
                    <span className="dropdown-check" aria-hidden="true"><Icon name="check" /></span>
                    <span className="dropdown-label">{title}</span>
                  </MenuItem>
                ))}
              </Menu>
            </Popover>
          </MenuTrigger>
        </div>
        {!parts.reading && (
          <Button
            look="quiet"
            small
            className="dread-open"
            aria-label="Read mode"
            title="Read mode: this reply on its own, a page at a time"
            onClick={parts.read}
          >
            <Icon name="pages" size={15} />
          </Button>
        )}
      </div>
      <div className="dsections-list">
        {parts.titles.map((title, index) => (
          <button
            type="button"
            key={index}
            aria-current={index === parts.at ? "true" : undefined}
            onClick={() => parts.go(index)}
          >
            {title}
          </button>
        ))}
      </div>
    </nav>
  );
}
