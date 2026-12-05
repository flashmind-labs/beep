import { useLayoutEffect, useRef } from "react";
import { AG, type AgentRow } from "../../stores/agents/agents-state.ts";
import { agentKind, folderName } from "../../stores/agents/agent-kind.ts";
import { sessionVisible } from "../../stores/agents/closing.ts";
import { type ConversationChoice, conversationKey, conversationState, firstConversation, groupConversations, isConversationKey, nextConversation, recentConversations } from "../../stores/agents/conversation-state.ts";
import { ensureSessions, parentSession, sessions } from "../../stores/agents/sessions.ts";
import { withoutCopies } from "../../stores/agents/move-store.ts";
import { S } from "../../stores/bar/core.ts";
import { flushSync } from "react-dom";
import { sessionProject } from "../project/sessionproject.ts";
import { HarnessIcon } from "../../ui/icons.tsx";
import { dialogOpen, openSheet } from "../../ui/parts.tsx";

function ConversationSwitcher({ rows, index, current, choose }: { rows: ConversationChoice[]; index: number; current: string | null; choose(index: number): void }) {
  const list = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => { list.current?.focus(); }, []);
  useLayoutEffect(() => { if (index >= 0) list.current?.children[index]?.scrollIntoView({ block: "nearest" }); }, [index]);
  return <><header><b>Active conversations</b><small>Most recent</small></header>
    <div ref={list} className="conversation-list" tabIndex={0} role="listbox" aria-label="Active conversations" aria-activedescendant={index >= 0 ? `conversation-choice-${index}` : undefined}>
      {rows.map(({ row: session, depth }, i) => {
        const kind = agentKind(session.agent), project = sessionProject(session)?.label || folderName(session.cwd);
        const title = session.title || project || kind.name;
        return <button key={conversationKey(session)} type="button" className={depth ? "conversation-choice sub" : "conversation-choice"} style={depth ? { marginInlineStart: `${depth * 28}px` } : undefined} tabIndex={-1} id={`conversation-choice-${i}`} title={[title, project, kind.name, session.machine_name].filter(Boolean).join(" · ")} role="option" aria-selected={i === index} onClick={() => choose(i)}>
          <span className="conversation-mark" aria-hidden="true"><HarnessIcon agent={session.agent} className="conversation-icon" /><i className={`conversation-dot ${session.status}`} /></span>
          <span className="conversation-label"><b>{title}</b>{!depth && <small>{[project, kind.name].filter(Boolean).join(" · ")}</small>}</span><span className="conversation-state">{conversationState(session)}{conversationKey(session) === current && <small>Current</small>}</span>
        </button>;
      })}
    </div><footer><span>Hold Option, press Tab to cycle</span><span>Release to open · Shift to reverse · Esc to cancel</span></footer></>;
}

interface SwitcherOptions {
  rows?(): readonly AgentRow[];
  current?(): AgentRow | null;
  open(session: AgentRow): void;
}

/// Installed once per window, ahead of composer and terminal key handlers.
export function initConversationSwitcher(options: SwitcherOptions) {
  let picker: { close(): void; rows: ConversationChoice[]; index: number; draw(): void } | null = null;
  const current = () => options.current ? options.current() : S.view === "agent" && !AG.draft ? AG.page?.session ?? null : null;
  const available = () => {
    const on = current();
    const rows = recentConversations(withoutCopies([...(on ? [on] : []), ...(options.rows?.() ?? []), ...sessions]).filter(sessionVisible));
    return groupConversations(rows, row => parentSession(row) ?? null);
  };
  ensureSessions().catch(e => console.warn("reading active conversations:", e));

  function finish(commit: boolean) {
    const p = picker;
    if (!p) return;
    const selected = p.rows[p.index]?.row;
    // A close or move arriving while choosing must not reopen a stale row.
    const live = commit && selected ? available().find(c => conversationKey(c.row) === conversationKey(selected))?.row : null;
    p.close();
    const on = current();
    if (live && (!on || conversationKey(live) !== conversationKey(on))) options.open(live);
  }

  function begin() {
    if (dialogOpen()) return false;
    const rows = available();
    if (!rows.length) return false;
    let open = true;
    const { close, render } = openSheet("Switch active conversation", "am-sheet conversation-switcher", { scrim: "conversation-scrim", onClose: () => { open = false; picker = null; } });
    const on = current(), currentKey = on ? conversationKey(on) : null;
    const p = {
      close, rows, index: currentKey ? rows.findIndex(c => conversationKey(c.row) === currentKey) : -1,
      draw() {
        if (!open) return;
        flushSync(() => render(
          <ConversationSwitcher rows={rows} index={p.index} current={currentKey} choose={(index: number) => { p.index = index; finish(true); }} />,
        ));
      },
    };
    picker = p;
    p.draw();
    return true;
  }

  document.addEventListener("keydown", e => {
    if (e.isComposing) return;

    if (isConversationKey(e)) {
      const fresh = !picker;
      if (fresh && !begin()) return;
      if (!picker) return;
      e.preventDefault(); e.stopImmediatePropagation();
      picker.index = fresh ? firstConversation(picker.rows, picker.index, e.shiftKey) : nextConversation(picker.index, picker.rows.length, e.shiftKey);
      picker.draw();
      return;
    }

    if (!picker) return;
    e.stopImmediatePropagation();
    e.preventDefault();

    if (e.key === "Escape") finish(false);
    else if (e.key === "Enter") finish(true);
    else if (["ArrowUp", "ArrowDown", "Tab"].includes(e.key)) {
      picker.index = nextConversation(picker.index, picker.rows.length, e.key === "ArrowUp" || (e.key === "Tab" && e.shiftKey));
      picker.draw();
    }
  }, true);
  document.addEventListener("keyup", e => {
    if (picker && (e.key === "Alt" || !e.altKey)) {
      e.preventDefault(); e.stopImmediatePropagation();
      finish(e.key === "Alt");
    }
  }, true);
  window.addEventListener("blur", () => finish(false));
  document.addEventListener("visibilitychange", () => { if (document.hidden) finish(false); });
}
