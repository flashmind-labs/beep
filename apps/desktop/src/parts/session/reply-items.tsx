import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { Button as AriaButton } from "react-aria-components/Button";
import { Menu, MenuItem, MenuSection, MenuTrigger } from "react-aria-components/Menu";
import { Popover } from "react-aria-components/Popover";
import { createPortal } from "react-dom";
import {
  ALL_ITEMS,
  clampItemPick,
  FIRST_ITEM,
  itemPlaceLabel,
  sameItemTitles,
  stepItemPick,
  type ItemPick,
  type ReplyItemTitle,
} from "../../stores/agents/reply-items-state.ts";
import { spoken } from "../../ui/format.ts";
import { Icon } from "../../ui/icons.tsx";
import { Button } from "../../ui/kit.tsx";
import { useDialogRef } from "../../ui/parts.tsx";
import { itemHeadings, itemTitlesOf, SHOW_ITEM, showItem, STEP } from "./reply-dom.ts";

// Inline dropdown switcher for a reply's `###` items (`### Name · tag`),
// mounted above the first `<h3>` while keeping the Markdown blocks in place.

export interface ReplyItems {
  items: readonly ReplyItemTitle[];
  pick: ItemPick;
  host: HTMLDivElement;
  select(pick: ItemPick): void;
  step(delta: 1 | -1): void;
}

/// Tracks `###` items in `box`; returns null when the reply has fewer than two (or has `#`/`##` sections).
export function useReplyItems(box: RefObject<HTMLDivElement | null>, html: string): ReplyItems | null {
  const [items, setItems] = useState<readonly ReplyItemTitle[]>([]);
  const [pick, setPick] = useState<ItemPick>(FIRST_ITEM);
  const pickRef = useRef<ItemPick>(FIRST_ITEM);
  const hostRef = useRef<HTMLDivElement | null>(null);

  if (!hostRef.current) {
    const host = document.createElement("div");
    host.className = "ditems";
    hostRef.current = host;
  }
  const host = hostRef.current;

  const applyPick = (nextPick: ItemPick, count: number) => {
    const clamped = clampItemPick(nextPick, count);
    pickRef.current = clamped;
    if (box.current) showItem(box.current, clamped);
    setPick(now =>
      now.kind === clamped.kind && (now.kind === "all" || (clamped.kind === "one" && now.index === clamped.index))
        ? now
        : clamped,
    );
  };

  useLayoutEffect(() => {
    const text = box.current;
    if (!text) return;

    if (!html) {
      if (host.parentNode === text) host.remove();
      setItems(now => now.length === 0 ? now : []);
      return;
    }

    const sync = () => {
      const starts = itemHeadings(text);
      const next = starts.length ? itemTitlesOf(text) : [];

      if (starts.length) {
        const first = starts[0];
        if (first && host.nextSibling !== first) first.before(host);
      } else if (host.parentNode === text) {
        host.remove();
      }

      const clamped = clampItemPick(pickRef.current, next.length);
      pickRef.current = clamped;
      showItem(text, clamped);
      setItems(now => sameItemTitles(now, next) ? now : next);
      setPick(now =>
        now.kind === clamped.kind && (now.kind === "all" || (clamped.kind === "one" && now.index === clamped.index))
          ? now
          : clamped,
      );
    };

    const changes = new MutationObserver(records => {
      if (records.length > 0 && records.every(record => host.contains(record.target))) return;
      sync();
    });
    changes.observe(text, { childList: true, characterData: true, subtree: true });
    sync();
    return () => {
      changes.disconnect();
    };
  }, [host, html]);

  useEffect(() => () => {
    if (host.isConnected) host.remove();
  }, [host]);

  useEffect(() => {
    const text = box.current;
    if (!text || !items.length) return;

    const onShow = (event: Event) => {
      if (!(event instanceof CustomEvent) || typeof event.detail !== "number") return;
      applyPick({ kind: "one", index: event.detail }, items.length);
    };

    const onStep = (event: Event) => {
      if (!(event instanceof CustomEvent) || typeof event.detail !== "number") return;
      const delta = event.detail > 0 ? 1 : event.detail < 0 ? -1 : null;
      const next = delta ? stepItemPick(pickRef.current, items.length, delta) : null;
      if (!next) return;
      event.preventDefault();
      applyPick(next, items.length);
    };

    text.addEventListener(SHOW_ITEM, onShow);
    text.addEventListener(STEP, onStep);
    return () => {
      text.removeEventListener(SHOW_ITEM, onShow);
      text.removeEventListener(STEP, onStep);
    };
  }, [items.length]);

  if (!items.length) return null;

  return {
    items,
    pick: clampItemPick(pick, items.length),
    host,
    select: next => applyPick(next, items.length),
    step: delta => {
      const next = stepItemPick(pickRef.current, items.length, delta);
      if (next) applyPick(next, items.length);
    },
  };
}

/// The dropdown bar rendered inside `parts.host`, above the first `<h3>`.
export function ItemPicker({ parts, running }: { parts: ReplyItems; running: boolean }) {
  const dialog = useDialogRef<HTMLDivElement>();
  const { items, pick } = parts;
  const current = pick.kind === "one" ? items[pick.index] ?? items[0] ?? null : null;
  const selectedKey = pick.kind === "all" ? "all" : String(pick.index);
  const shownLabel = current ? current.title : `All ${items.length} items`;

  return createPortal(
    <nav className="ditems-bar" aria-label="Items in this reply">
      <MenuTrigger>
        <AriaButton
          className="ditems-now"
          aria-label={spoken("Items in this reply", shownLabel, current?.tag ?? undefined)}
        >
          <b>{shownLabel}</b>
          {current?.tag && <span className="ditems-tag">{current.tag}</span>}
          <Icon name="caretDown" size={12} />
        </AriaButton>
        <Popover ref={dialog} className="dropdown-popover ditems-popover" placement="bottom start" offset={6}>
          <Menu
            className="dropdown-menu"
            aria-label="Items in this reply"
            selectionMode="single"
            disallowEmptySelection
            selectedKeys={[selectedKey]}
            onAction={key => {
              if (key === "all") parts.select(ALL_ITEMS);
              else parts.select({ kind: "one", index: Number(key) });
            }}
          >
            <MenuSection className="dropdown-section">
              {items.map((item, index) => (
                <MenuItem
                  id={String(index)}
                  key={index}
                  className="dropdown-option"
                  textValue={item.tag ? `${item.title} ${item.tag}` : item.title}
                >
                  <span className="dropdown-check" aria-hidden="true"><Icon name="check" /></span>
                  <span className="dropdown-label">{item.title}</span>
                  {item.tag && <span className="ditems-detail">{item.tag}</span>}
                </MenuItem>
              ))}
            </MenuSection>
            <MenuSection className="dropdown-section">
              <MenuItem id="all" className="dropdown-option" textValue="Show all">
                <span className="dropdown-check" aria-hidden="true"><Icon name="check" /></span>
                <span className="dropdown-label">Show all</span>
                <span className="dropdown-tag">{items.length}</span>
              </MenuItem>
            </MenuSection>
          </Menu>
        </Popover>
      </MenuTrigger>

      <div className="ditems-right">
        <span className="ditems-place">{itemPlaceLabel(pick, items.length, running)}</span>
        {pick.kind === "one" && (
          <>
            <Button
              look="secondary"
              small
              className="ditems-step prev"
              aria-label="Previous item"
              title="Previous item"
              disabled={pick.index === 0}
              onClick={() => parts.step(-1)}
            >
              <Icon name="caretLeft" size={13} />
            </Button>
            <Button
              look="secondary"
              small
              className="ditems-step next"
              aria-label="Next item"
              title="Next item"
              disabled={pick.index >= items.length - 1}
              onClick={() => parts.step(1)}
            >
              <Icon name="caretRight" size={13} />
            </Button>
          </>
        )}
      </div>
    </nav>,
    parts.host,
  );
}
