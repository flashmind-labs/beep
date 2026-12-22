import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { defaultRangeExtractor, useVirtualizer, type Range } from "@tanstack/react-virtual";
import { base, formatAgo } from "../../ui/format.ts";
import { HarnessIcon, Icon } from "../../ui/icons.tsx";
import { Button, Spinner } from "../../ui/kit.tsx";
import { invoke } from "../../ui/tauri.ts";
import { placeOf } from "../../stores/agents/place.ts";
import { placeSub } from "../../stores/agents/place-state.ts";
import { agentLabel, type SessionRow } from "../../stores/project/projects-state.ts";
import { filterLoadedSessions, mergeSearchSessions, type RemoteSessionEntry, type SessionSearchResult } from "../../stores/project/session-search-state.ts";
import { sessionMenu } from "../../parts/session/sessionmenu.ts";
import { go } from "../../parts/center/nav.ts";
import { RoutineMark } from "../../parts/session/routine-mark.tsx";
import { sessionDrag } from "../../parts/session/drop-overlay.tsx";

const SEARCH_DEBOUNCE_MS = 150;
const MIN_REMOTE_QUERY = 2;

function useProjectSessionSearch(project: string | undefined, all: boolean, rows: SessionRow[]) {
  const [query, setQuery] = useState("");
  const [remote, setRemote] = useState<RemoteSessionEntry[]>([]);
  const [searching, setSearching] = useState(false);
  const searchVersion = useRef(0);
  const trimmed = query.trim();
  const active = Boolean(all && project && trimmed.length > 0);

  useEffect(() => {
    setQuery("");
    setRemote([]);
    setSearching(false);
    searchVersion.current++;
  }, [project]);

  useEffect(() => {
    if (!all || !project || trimmed.length < MIN_REMOTE_QUERY) {
      searchVersion.current++;
      setRemote([]);
      setSearching(false);
      return;
    }

    const version = ++searchVersion.current;
    setSearching(true);
    const timer = setTimeout(() => {
      void invoke<RemoteSessionEntry[]>("center_find_prompts", { query: trimmed, project })
        .then(hits => {
          if (searchVersion.current !== version) return;
          setRemote(Array.isArray(hits) ? hits : []);
        })
        .catch(e => {
          if (searchVersion.current !== version) return;
          console.warn("searching project sessions:", e);
          setRemote([]);
        })
        .finally(() => {
          if (searchVersion.current === version) setSearching(false);
        });
    }, SEARCH_DEBOUNCE_MS);

    return () => clearTimeout(timer);
  }, [all, project, trimmed]);

  const results = useMemo<SessionSearchResult[]>(() => {
    if (!active) return [];
    return mergeSearchSessions(filterLoadedSessions(rows, trimmed), remote);
  }, [active, rows, trimmed, remote]);

  return { query, setQuery, searching, active, results };
}

/// A project's past sessions: five rows tall in a scroll box, or `all` of
/// them, virtual once there are many. Each opens its agent.
export function ProjectSessions({ project, rows, all, hasMore = false, loadingMore = false, loadMore }: {
  project?: string; rows: SessionRow[]; all: boolean; hasMore?: boolean; loadingMore?: boolean; loadMore?(): void;
}) {
  const open = (row: SessionRow) => go("pane", { agent: { kind: "agent", ...row } });
  const menu = (event: MouseEvent, row: SessionRow) => void sessionMenu(event, row, selected => go("pane", { agent: selected }), true);
  const { query, setQuery, searching, active: activeSearch, results: filtered } = useProjectSessionSearch(project, all, rows);

  // Keep the selected rendering mode for this mounted list so a refresh cannot
  // replace a focused row when the list crosses the threshold.
  const [virtual] = useState(() => all && rows.length > 100);
  const searchBar = all && project ? (
    <div className="pv-search">
      <span className="pv-search-ic" aria-hidden="true"><Icon name="find" size={13} /></span>
      <input
        type="search"
        value={query}
        onChange={event => setQuery(event.currentTarget.value)}
        placeholder="Search all sessions across machines…"
        aria-label="Search sessions"
        autoComplete="off"
        autoCorrect="off"
        spellCheck={false}
      />
      {searching && <span className="pv-search-spin" aria-label="Searching"><Spinner /></span>}
      {query && <Button look="quiet" small className="pv-search-clear" aria-label="Clear search" onClick={() => setQuery("")}><Icon name="close" size={11} /></Button>}
    </div>
  ) : null;

  if (activeSearch) {
    return <>
      {searchBar}
      {filtered.length
        ? filtered.map(item => <SessionRowView key={sessionKey(item.row)} row={item.row} snippet={item.snippet} open={open} menu={menu} />)
        : <div className="pv-empty">{searching ? "Searching across machines…" : "No matching sessions."}</div>}
    </>;
  }

  return <>
    {searchBar}
    {virtual
      ? <VirtualSessions rows={rows} open={open} menu={menu} hasMore={hasMore} loadingMore={loadingMore} loadMore={loadMore}/>
      : <SessionList rows={rows} all={all} open={open} menu={menu} hasMore={hasMore} loadingMore={loadingMore} loadMore={loadMore}/>}
  </>;
}

type SessionProps = {
  rows: SessionRow[];
  open: (row: SessionRow) => void;
  menu: (event: MouseEvent, row: SessionRow) => void;
  hasMore: boolean;
  loadingMore: boolean;
  loadMore?: () => void;
};
const sessionKey = (row: SessionRow) => `${row.machine_id}:${row.agent}:${row.id}`;
const LOAD_MORE_MARGIN = 120;

function LoadMoreFooter({ hasMore, loadingMore, loadMore, footerRef }: {
  hasMore: boolean; loadingMore: boolean; loadMore?: () => void; footerRef?: RefObject<HTMLDivElement | null>;
}) {
  if (!hasMore || !loadMore) return null;
  return <div className="pv-more" ref={footerRef}><Button look="quiet" small disabled={loadingMore} onClick={loadMore}>{loadingMore ? "Loading…" : "Load more"}</Button></div>;
}

function useScrollLoadMore(container: HTMLElement | null, hasMore: boolean, loadingMore: boolean, loadMore?: () => void) {
  useEffect(() => {
    if (!container || !hasMore || loadingMore || !loadMore) return;
    const onScroll = () => {
      if (container.scrollTop + container.clientHeight >= container.scrollHeight - LOAD_MORE_MARGIN) loadMore();
    };
    container.addEventListener("scroll", onScroll, { passive: true });
    return () => container.removeEventListener("scroll", onScroll);
  }, [container, hasMore, loadingMore, loadMore]);
}

function SessionRowView({ row: s, snippet, open, menu, index }: { row: SessionRow; snippet?: string | null; open: SessionProps["open"]; menu: SessionProps["menu"]; index?: number }) {
  const worktree = placeSub(placeOf(s), s.machine_name);
  return <button data-index={index} className="pv-row" {...sessionDrag(s)} data-key={`${s.machine_id}:${s.id}`} onClick={() => open(s)} onContextMenu={e => menu(e.nativeEvent, s)}><span className="t">{s.title || "Untitled session"}<RoutineMark machine={s.machine_id} session={s.id}/></span><span className="m"><HarnessIcon agent={s.agent} title={agentLabel(s.agent)} /><span data-st={s.status}>{s.status}</span>{(worktree ? [worktree] : [s.machine_name, base(s.cwd)]).filter(Boolean).map((text, i) => <span key={i}>{text}</span>)}</span>{snippet ? <span className="pv-snip">{snippet}</span> : null}{s.last_activity ? <span className="ago">{formatAgo(s.last_activity, "short")}</span> : null}</button>;
}

function SessionList({ rows, all, open, menu, hasMore, loadingMore, loadMore }: SessionProps & { all: boolean }) {
  const list = useRef<HTMLDivElement>(null);
  const sentinel = useRef<HTMLDivElement>(null);
  const [scrollParent, setScrollParent] = useState<HTMLElement | null>(null);
  // A short list shows five rows and scrolls the rest.
  const [maxHeight, setMaxHeight] = useState<number | null>(null);
  useLayoutEffect(() => {
    if (all) {
      setScrollParent(hasMore ? sentinel.current?.closest<HTMLElement>(".pj-det") ?? null : null);
      return;
    }
    const target = list.current;
    setScrollParent(target);
    if (!target) return;
    if (rows.length <= 5) { setMaxHeight(null); return; }
    const frame = requestAnimationFrame(() => {
      const height = [...target.children].slice(0, 5).reduce((sum, row) => sum + (row instanceof HTMLElement ? row.offsetHeight : 0), 0);
      if (height > 0) setMaxHeight(height);
    });
    return () => cancelAnimationFrame(frame);
  }, [all, hasMore, rows]);
  useScrollLoadMore(scrollParent, hasMore, loadingMore, loadMore);
  const content = rows.map(row => <SessionRowView key={sessionKey(row)} row={row} open={open} menu={menu}/>);
  const footer = <LoadMoreFooter hasMore={hasMore} loadingMore={loadingMore} loadMore={loadMore} footerRef={all ? sentinel : undefined}/>;
  return all
    ? <>{content}{footer}</>
    : <div className="pj-scroll" ref={list} style={maxHeight === null ? undefined : { maxHeight }}>{content}{footer}</div>;
}

function VirtualSessions({ rows, open, menu, hasMore, loadingMore, loadMore }: SessionProps) {
  const list = useRef<HTMLDivElement>(null);
  const focusFrame = useRef<number | null>(null);
  const [parent, setParent] = useState<HTMLElement | null>(null);
  const [offset, setOffset] = useState(0);
  const [pinned, setPinned] = useState<string[]>([]);
  useLayoutEffect(() => () => { if (focusFrame.current !== null) cancelAnimationFrame(focusFrame.current); }, []);
  useLayoutEffect(() => {
    let observer: ResizeObserver | null = null;
    const frame = requestAnimationFrame(() => {
      const target = list.current;
      if (!target) return;
      let scroll: HTMLElement | null = null;
      const measure = () => {
        if (!target.isConnected) return;
        const next = target.closest<HTMLElement>(".pj-det");
        if (next !== scroll) {
          if (scroll) observer?.unobserve(scroll);
          scroll = next; setParent(next);
          if (next) observer?.observe(next);
        }
        if (scroll) setOffset(target.getBoundingClientRect().top - scroll.getBoundingClientRect().top + scroll.scrollTop);
      };
      if (typeof ResizeObserver !== "undefined") {
        observer = new ResizeObserver(measure);
        observer.observe(target);
      }
      measure();
    });
    return () => { cancelAnimationFrame(frame); observer?.disconnect(); };
  }, []);
  useLayoutEffect(() => {
    let focusFrame: number | null = null;
    const update = () => {
      const root = list.current;
      if (!root) return;
      const index = (node: Node | null) => {
        const element = node instanceof Element ? node : node?.parentElement;
        const row = element?.closest<HTMLElement>("[data-index]");
        return row && root.contains(row) ? Number(row.dataset.index) : -1;
      };
      const focus = index(document.activeElement), selection = document.getSelection();
      const start = selection && !selection.isCollapsed ? index(selection.anchorNode) : -1;
      const end = selection && !selection.isCollapsed ? index(selection.focusNode) : -1;
      const keep = new Set<string>();
      if (focus >= 0 && rows[focus]) keep.add(sessionKey(rows[focus]));
      if (start >= 0 && end >= 0) for (let i = Math.min(start, end); i <= Math.max(start, end); i++) if (rows[i]) keep.add(sessionKey(rows[i]));
      const next = [...keep];
      setPinned(previous => previous.length === next.length && previous.every((key, i) => key === next[i]) ? previous : next);
    };
    // Selection is established after focus leaves a row, so let the browser
    // publish the selection before deciding which rows can be evicted.
    const focusOut = () => {
      if (focusFrame !== null) cancelAnimationFrame(focusFrame);
      focusFrame = requestAnimationFrame(() => { focusFrame = null; update(); });
    };
    document.addEventListener("selectionchange", update);
    document.addEventListener("focusin", update);
    document.addEventListener("focusout", focusOut);
    return () => { if (focusFrame !== null) cancelAnimationFrame(focusFrame); document.removeEventListener("selectionchange", update); document.removeEventListener("focusin", update); document.removeEventListener("focusout", focusOut); };
  }, [rows]);
  const indices = useMemo(() => new Map(rows.map((row, index) => [sessionKey(row), index])), [rows]);
  const getItemKey = useCallback((index: number) => sessionKey(rows[index]), [rows]);
  const rangeExtractor = useCallback((range: Range) => {
    const keep = pinned.flatMap(key => { const index = indices.get(key); return index === undefined ? [] : [index]; });
    return [...new Set([...defaultRangeExtractor(range), ...keep])].sort((a, b) => a - b);
  }, [indices, pinned]);
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => parent, estimateSize: () => 54,
    getItemKey, overscan: 8, scrollMargin: offset, rangeExtractor, anchorTo: "end", initialRect: { width: 0, height: 600 } });
  useScrollLoadMore(parent, hasMore, loadingMore, loadMore);
  return <><div ref={list} style={{ height: virtual.getTotalSize(), position: "relative" }} onKeyDown={event => {
    if (event.key !== "Tab" || event.altKey || event.ctrlKey || event.metaKey || !(event.target instanceof HTMLButtonElement)) return;
    if (focusFrame.current !== null) { cancelAnimationFrame(focusFrame.current); focusFrame.current = null; }
    const index = Number(event.target.dataset.index), next = index + (event.shiftKey ? -1 : 1);
    if (!Number.isInteger(index) || next < 0 || next >= rows.length) return;
    event.preventDefault();
    const origin = event.target;
    virtual.scrollToIndex(next, { align: "auto" });
    const focus = (remaining: number) => { focusFrame.current = requestAnimationFrame(() => {
      focusFrame.current = null;
      if (!origin.isConnected || !list.current?.contains(origin) || document.activeElement !== origin) return;
      const target = list.current?.querySelector<HTMLButtonElement>(`button[data-index="${next}"]`);
      if (target?.isConnected) target.focus({ preventScroll: true });
      else if (remaining) focus(remaining - 1);
    }); };
    focus(8);
  }}>{virtual.getVirtualItems().map(item => <div key={item.key} data-index={item.index} ref={virtual.measureElement} style={{ position: "absolute", top: 0, left: 0, width: "100%", transform: `translateY(${item.start - offset}px)`, borderTop: item.index ? "1px solid var(--border)" : undefined, boxSizing: "border-box" }}><SessionRowView row={rows[item.index]} open={open} menu={menu} index={item.index}/></div>)}</div><LoadMoreFooter hasMore={hasMore} loadingMore={loadingMore} loadMore={loadMore}/></>;
}
