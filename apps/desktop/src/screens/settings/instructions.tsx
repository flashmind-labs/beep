// The Instructions view: the user's rules for every agent Beep runs.
import type { ReactNode } from "react";
import type { invoke as Invoke } from "../../ui/tauri.ts";
import { removeWindowPart, showWindowParts } from "../../parts/center/window-root.tsx";
import { reason, type Ago } from "../../ui/format.ts";
import { bytes, MAX_BYTES, mineLayer, sizeLabel, SUGGESTIONS, versionLine, withSuggestion, type Suggestion, type VersionRow } from "../../stores/settings/instructions-state.ts";
import type { CenterView, InstructionsTab } from "../../stores/center/state.ts";
import { Button, EmptyPanel, IconButton, NO_AUTO, SectionHead } from "../../ui/kit.tsx";

export interface InstructionsState {
  tab: InstructionsTab; newest: VersionRow | null | undefined; draft: string | null; note: string;
  /// The version the draft was begun from: a newer one from another device is not replaced unseen.
  base: number | null;
  saving: boolean; error: string; versions: VersionRow[] | null | undefined; shown: string | null;
}

function Section({ title, sub, children }: { title: string; sub: string; children: ReactNode }) {
  return <div><SectionHead title={title}>{sub && <small>{sub}</small>}</SectionHead>{children}</div>;
}

function InstructionsView(p: {
  state: InstructionsState; ago: Ago; setTab: (tab: InstructionsTab) => void; setDraft: (text: string) => void;
  save: () => void; discard: () => void; showVersion: (version: number) => void; restoreVersion: (version: VersionRow) => void; addSuggestion: (suggestion: Suggestion) => void;
}) {
  const st = p.state, text = st.draft ?? st.newest?.text ?? "", dirty = st.draft !== null && st.draft !== (st.newest?.text ?? "");
  return <div className="cc-view in-view">
    <div className="in-tabs">{([["editor", "Editor"], ["history", "History"]] as const).map(([key, label]) => <Button className="tm-tab" key={key} aria-current={st.tab === key ? "true" : undefined} onClick={() => p.setTab(key)}>{label}</Button>)}</div>
    {st.newest === undefined ? <EmptyPanel title="Loading your instructions…" /> : st.tab === "editor" ? <div className="in-cols">
      <Section title="For all agents" sub={sizeLabel(text)}><div className="cc-panel in-ed">
        <div className="in-ver"><span><b>{versionLine(st.newest && { ...st.newest, note: "" })}</b>{st.newest ? ` · ${p.ago(st.newest.saved_at)}` : ""}{st.note ? ` · ${st.note}` : ""}</span><span className="sp">{st.saving ? "Saving…" : dirty ? "Not saved" : st.newest ? "Saved" : ""}</span></div>
        <textarea {...NO_AUTO} aria-label="Your instructions" placeholder={"# How I work\n\n- Write plainly.\n- Ask before deploying anything."} value={text} onChange={e => p.setDraft(e.currentTarget.value)} onKeyDown={e => { if (e.metaKey && e.key === "s") { e.preventDefault(); p.save(); } }} />
        <div className="in-acts"><Button look="primary" disabled={st.saving || !dirty || bytes(text) > MAX_BYTES} onClick={p.save}>Save</Button>{dirty && <Button look="quiet" onClick={p.discard}>Discard</Button>}<IconButton icon="history" label="History" onClick={() => p.setTab("history")} /></div>
        {st.error && <div className="cc-err">{st.error}</div>}
      </div></Section>
      <div className="in-sidecol"><Section title="How agents see it" sub="instruction sources"><div className="cc-panel"><ol className="in-layers">
        <li><b>The agent's own rules</b><small>Built into Claude Code, Codex or pi</small></li>
        <li><b>Your text in its file</b><small>Your local CLAUDE.md or AGENTS.md, kept as is</small></li>
        <li className="me"><b>Your instructions</b><small>{mineLayer(st.newest)}</small></li>
        <li><b>Beep's rules</b><small>Session setup and tool instructions supplied by Beep</small></li>
        <li><b>Project</b><small>The repository's CLAUDE.md or AGENTS.md</small></li>
        <li><b>Task</b><small>The prompt Beep starts the agent with</small></li>
      </ol></div></Section>
      <Section title="Suggestions" sub="add, then save"><div className="cc-panel"><ul className="in-sugs">{SUGGESTIONS.map(s => {
        const added = text.includes(s.text);
        return <li key={s.title}><span><b>{s.title}</b><small>{s.about}</small></span><Button small disabled={added} onClick={() => p.addSuggestion(s)}>{added ? "Added" : "Add"}</Button></li>;
      })}</ul></div></Section></div>
    </div> : st.versions === undefined ? <EmptyPanel title="Loading the versions…" /> : st.versions === null ? <div className="cc-err">{st.error || "Could not load the versions."}</div> : !st.versions.length ? <EmptyPanel title="No versions yet" text="Each save makes one." /> : <Section title="History" sub="newest first"><div className="cc-panel">{st.versions.map(v => {
      const open = st.shown === `v${v.version}`;
      return <div className="in-hist" key={v.version}><div className="h"><b>{versionLine(v)}</b><small>{p.ago(v.saved_at)}</small><span className="acts"><Button small onClick={() => p.showVersion(v.version)}>{open ? "Hide" : "Show"}</Button>{v.version !== st.newest?.version && <Button small onClick={() => p.restoreVersion(v)}>Restore</Button>}</span></div>{open && <pre className="in-pre">{v.text}</pre>}</div>;
    })}</div></Section>}
  </div>;
}

/// What the window hands `instructionsPage`.
interface InstructionsDeps {
  invoke: typeof Invoke;
  ago: Ago;
  openSettings: () => void;
}

export function instructionsPage(deps: InstructionsDeps): CenterView<"instructions"> {
  const { invoke, ago } = deps;
  const st: InstructionsState = { tab: "editor", newest: undefined, draft: null, base: null, note: "", saving: false, error: "", versions: undefined, shown: null };
  let host: HTMLElement | null = null;

  const fail = (e: unknown) => reason(e);
  const text = () => st.draft ?? st.newest?.text ?? "";
  const edit = (value: string) => {
    if (st.draft === null) st.base = st.newest?.version ?? null;
    st.draft = value;
  };

  async function load() {
    try {
      st.newest = await invoke<VersionRow | null>("instructions_get");
      st.error = "";
    } catch (e) {
      st.newest ??= null;
      st.error = fail(e);
    }

    draw();
  }

  async function save(note?: string) {
    if (st.saving || bytes(text()) > MAX_BYTES) return;
    const submitted = text();
    st.saving = true;
    st.error = "";
    draw();

    try {
      st.newest = await invoke<VersionRow>("instructions_save", { text: submitted, base: st.draft === null ? st.newest?.version ?? null : st.base, note: note ?? st.note });
      st.base = st.newest.version;
      if (st.draft === submitted) { st.draft = null; st.note = ""; }
      st.versions = undefined;
    } catch (e) {
      st.error = fail(e);
      await noteNewer();
    } finally {
      st.saving = false;
    }

    draw();
  }

  /// After a refused save: when another device saved meanwhile, says so, and the next Save is one
  /// over that version.
  async function noteNewer() {
    const newest = await invoke<VersionRow | null>("instructions_get").catch(() => null);
    if (!newest || newest.version <= (st.base ?? 0)) return;
    st.newest = newest;
    st.base = newest.version;
    st.versions = undefined;
    st.error = `Version ${newest.version} was saved on another device. See it in History, or save again to replace it.`;
  }

  async function loadVersions() {
    try {
      st.versions = await invoke<VersionRow[]>("instructions_versions");
    } catch (e) {
      st.versions = null;
      st.error = fail(e);
    }

    draw();
  }

  function setTab(tab: InstructionsTab) {
    st.tab = tab;
    if (tab === "history" && st.versions === undefined) loadVersions();
    draw();
  }

  function draw() {
    if (!host) return;
    showWindowParts([{ part: "settings-page:instructions", host, content: <InstructionsView
      state={st} ago={ago} setTab={setTab}
      setDraft={value => { edit(value); draw(); }}
      save={() => { void save(); }}
      discard={() => { st.draft = null; st.note = ""; draw(); }}
      showVersion={version => { st.shown = st.shown === `v${version}` ? null : `v${version}`; draw(); }}
      addSuggestion={suggestion => { edit(withSuggestion(text(), suggestion)); draw(); }}
      restoreVersion={version => { st.draft = null; edit(version.text); void save(`Restored version ${version.version}`).then(() => setTab("editor")); }} /> }]);
  }

  function unmount() { removeWindowPart("settings-page:instructions"); host = null; }

  return {
    title: () => ({ title: "Instructions", sub: "Your rules for every agent Beep runs", reactTools: <Button look="quiet" small onClick={() => deps.openSettings()}>Settings</Button> }),
    mount(container, arg) {
      unmount();
      host = container;
      if (arg?.tab) st.tab = arg.tab;
      st.error = "";
      draw();
      load();
      if (st.tab !== "editor") setTab(st.tab);
    },
    unmount,
  };
}
