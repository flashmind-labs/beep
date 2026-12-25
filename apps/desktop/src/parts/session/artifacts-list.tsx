import { memo, useEffect, useRef, useState, type CSSProperties, type KeyboardEvent } from "react";
import { useStore } from "zustand";
import { dragHandle } from "../../ui/drag.ts";
import { Icon } from "../../ui/icons.tsx";
import { Button, IconButton, Picker, Spinner } from "../../ui/kit.tsx";
import { readWindowPreference, writeWindowPreference } from "../../ui/window-layout.ts";
import { ArtifactEditor } from "./artifact-editor.tsx";
import { onPhone } from "../../ui/platform.ts";
import { artifactsModel, readArtifact } from "./artifacts.ts";
import { clock } from "../../ui/format.ts";
import { artifactVersion, FRAME_SANDBOX, KIND_NAMES, relativeTo, type Artifact } from "../../stores/agentpane/artifacts-state.ts";

export type ArtifactAction = "fold" | "fold-list" | "pdf" | "sheet" | "claude" | "file" | "copy" | "full";

export interface ArtifactsModel {
  artifacts: readonly Artifact[]; cwd: string; picked: string | null; gone: ReadonlySet<string>; when: (artifact: Artifact) => number | undefined;
  actions: { shown: boolean; folded: boolean; listFolded: boolean; note: string; url: string | null; inside: boolean };
  preview: { key: number; value: ArtifactPreview } | null;
  /// Out of sight a page's frame is emptied so its scripts stop.
  live: boolean;
  machineId: string;
  pick(path: string): void;
  act(action: ArtifactAction): void;
}

const LIST_MIN = 64;
const LIST_MAX = 640;
const LIST_DEFAULT = 180;
const LIST_RESERVE = 110;
const LIST_KEY = "beep.artifactsListHeight";

function loadListHeight(): number | null {
  try {
    const saved = readWindowPreference(LIST_KEY);
    if (!saved) return null;
    const height = Number(saved);
    if (Number.isFinite(height) && height > 0) return Math.max(LIST_MIN, Math.min(LIST_MAX, height));
  } catch { /* use default height when storage is unavailable */ }
  return null;
}

function saveListHeight(height: number | null) {
  try { writeWindowPreference(LIST_KEY, height === null ? "" : String(height)); } catch { /* kept for this view only */ }
}

const maxListHeight = (pane: HTMLElement | null) =>
  Math.max(LIST_MIN, Math.min(LIST_MAX, (pane?.clientHeight || LIST_MAX + LIST_RESERVE) - LIST_RESERVE));

interface ArtifactsListResize {
  height: number | null;
  min: number;
  max: number;
  resizing: boolean;
  reset(): void;
  onKey(e: KeyboardEvent<HTMLElement>): void;
}

function useArtifactsListHeight(
  pane: HTMLElement | null,
  list: HTMLElement | null,
  grip: HTMLElement | null,
): ArtifactsListResize {
  const [preferred, setPreferred] = useState<number | null>(loadListHeight);
  const [max, setMax] = useState(() => maxListHeight(pane));
  const [resizing, setResizing] = useState(false);
  const height = preferred === null ? null : Math.round(Math.min(max, preferred));
  const shown = useRef<number | null>(height);
  shown.current = height;

  useEffect(() => {
    if (!pane) return;
    const measure = () => setMax(maxListHeight(pane));
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(pane);
    return () => observer.disconnect();
  }, [pane]);

  useEffect(() => {
    if (!grip) return;
    dragHandle(grip, e => {
      const container = grip.parentElement;
      const listBox = container?.querySelector<HTMLElement>(".agartlist");
      const from = e.clientY;
      const start = shown.current ?? Math.round(listBox?.getBoundingClientRect().height || LIST_DEFAULT);
      let last = Math.round(Math.max(LIST_MIN, Math.min(maxListHeight(container), start)));
      setResizing(true);
      container?.classList.add("sized");
      listBox?.style.setProperty("--art-list-h", `${last}px`);
      grip.setAttribute("aria-valuenow", String(last));
      return {
        move: ev => {
          last = Math.round(Math.max(LIST_MIN, Math.min(maxListHeight(container), start + ev.clientY - from)));
          listBox?.style.setProperty("--art-list-h", `${last}px`);
          grip.setAttribute("aria-valuenow", String(last));
        },
        end: () => {
          setResizing(false);
          setPreferred(last);
          saveListHeight(last);
        },
      };
    });
  }, [grip]);

  return {
    height, min: LIST_MIN, max, resizing,
    reset: () => {
      pane?.classList.remove("sized");
      list?.style.removeProperty("--art-list-h");
      setPreferred(null);
      saveListHeight(null);
    },
    onKey: (e: KeyboardEvent<HTMLElement>) => {
      const step = e.key === "ArrowUp" ? -16 : e.key === "ArrowDown" ? 16 : 0;
      if (!step || e.altKey || e.ctrlKey || e.metaKey) return;
      e.preventDefault();
      e.stopPropagation();
      const base = height ?? Math.round(list?.getBoundingClientRect().height || LIST_DEFAULT);
      const next = Math.round(Math.max(LIST_MIN, Math.min(maxListHeight(pane), base + step)));
      setPreferred(next);
      saveListHeight(next);
    },
  };
}

/// The Artifacts tab's view in its dock.
export const ArtifactsView = memo(function ArtifactsView({ hidden }: { hidden: boolean }) {
  const { model, folded, listFolded } = useStore(artifactsModel);
  const [pane, setPane] = useState<HTMLDivElement | null>(null);
  const [list, setList] = useState<HTMLDivElement | null>(null);
  const [grip, setGrip] = useState<HTMLDivElement | null>(null);
  const resize = useArtifactsListHeight(pane, list, grip);
  const classes = [
    "agpview arts",
    folded ? "folded" : "",
    listFolded ? "list-folded" : "",
    resize.height !== null ? "sized" : "",
    resize.resizing ? "resizing" : "",
  ].filter(Boolean).join(" ");

  return <div ref={setPane} className={classes} hidden={hidden}>
    {model && <ArtifactsPane model={model} listRef={setList} gripRef={setGrip} resize={resize} />}
  </div>;
});

/// The Artifacts tab: the collapsible list header, the list, resize grip, preview and actions.
function ArtifactsPane({ model, listRef, gripRef, resize }: {
  model: ArtifactsModel;
  listRef: (el: HTMLDivElement | null) => void;
  gripRef: (el: HTMLDivElement | null) => void;
  resize: ArtifactsListResize;
}) {
  const { actions, preview, pick, act } = model;
  const count = model.artifacts.length;
  const current = model.artifacts.find(a => a.path === model.picked) ?? null;
  const showGrip = count > 0 && !actions.listFolded && !actions.folded;
  const valueNow = resize.height ?? LIST_DEFAULT;
  const listStyle: (CSSProperties & { "--art-list-h"?: string }) | undefined = resize.height !== null
    ? { "--art-list-h": `${resize.height}px` }
    : undefined;

  return <>
    <button type="button" className="agartbar" hidden={!count} aria-expanded={!actions.listFolded}
      aria-label={actions.listFolded ? "Expand artifacts folder" : "Minimize artifacts folder"}
      title={actions.listFolded ? "Show artifacts folder" : "Minimize artifacts folder"}
      onClick={() => act("fold-list")}>
      <span className={`tw${actions.listFolded ? "" : " open"}`}><Icon name="twist" /></span>
      <Icon name="folder" />
      <span className="lbl">Artifacts</span>
      <small className="cnt">{count}</small>
      {actions.listFolded && current && <span className="cur">{current.name}</span>}
    </button>
    <div ref={listRef} className="agartlist" style={listStyle} role="listbox" aria-label="Artifacts" hidden={count > 0 && actions.listFolded}>
      <ArtifactsList artifacts={model.artifacts} cwd={model.cwd} picked={model.picked} gone={model.gone} when={model.when} pick={pick} />
    </div>
    <div ref={gripRef} className="agart-grip" role="separator" aria-orientation="horizontal"
      aria-label="Resize artifacts list" aria-valuemin={resize.min} aria-valuemax={resize.max} aria-valuenow={valueNow}
      tabIndex={0} title="Drag to resize, double-click to reset" hidden={!showGrip}
      onDoubleClick={resize.reset} onKeyDown={resize.onKey} />
    <div className="agartshow" hidden={actions.folded}>{preview && <ArtifactPreviewView key={preview.key} value={preview.value} model={model} />}</div>
    <div className="agpacts" hidden={!actions.shown}><ArtifactActions folded={actions.folded} note={actions.note} url={actions.url} inside={actions.inside} full={FULL_KINDS.has(preview?.value.kind ?? "message")} act={act} /></div>
  </>;
}

function ArtifactsList({ artifacts, cwd, picked, gone, when, pick }: { artifacts: readonly Artifact[]; cwd: string; picked: string | null; gone: ReadonlySet<string>; when: (artifact: Artifact) => number | undefined; pick(path: string): void }) {
  if (!artifacts.length) return <div className="agpmsg">Pages the agent publishes, writes outside its folder or makes with a command show here. Repo files it edits are in Files.</div>;
  return <>{artifacts.map(artifact => {
    const removed = gone.has(artifact.path), at = when(artifact), meta = [artifact.turnNo ? `Turn ${artifact.turnNo}` : "", at != null ? clock(at) : ""].filter(Boolean).join(" · ");
    return <button type="button" key={artifact.path} className={`agart${artifact.path === picked ? " on" : ""}${removed ? " gone" : ""}`} role="option" aria-selected={artifact.path === picked} title={artifact.path} onClick={() => pick(artifact.path)}>
      <span className={`k ${artifact.kind}`}>{KIND_NAMES[artifact.kind]}</span><span className="t"><b>{artifact.name}</b><small>{relativeTo(cwd, artifact.path) ?? artifact.path}</small></span><span className="r">{artifact.url && <span className="pub">claude.ai</span>}<span>{removed ? "Removed" : meta}</span>{!removed && (artifact.versions > 1 ? <small>{artifact.versions} versions</small> : artifact.made ? <small>Made by a command</small> : null)}</span></button>;
  })}</>;
}

function ArtifactActions({ folded, note, url, inside, full, act }: { folded: boolean; note: string; url: string | null; inside: boolean; full: boolean; act(action: ArtifactAction): void }) {
  return <><IconButton icon={folded ? "caretUp" : "caretDown"} label={folded ? "Show" : "Fold"} title={folded ? "Show the preview" : "Fold the preview"} aria-expanded={!folded} onClick={() => act("fold")} /><span className="meta mono">{note}</span><span className="sp" />
    <Button onClick={() => act("claude")} hidden={!url} title={url ?? ""}>Open on claude.ai</Button><IconButton icon="paneFiles" label="Open file" title={inside ? "Show it in the Files tab" : "It is outside the session's folder"} disabled={!inside} onClick={() => act("file")} /><IconButton icon="copy" label="Copy path" onClick={() => act("copy")} />{full && <IconButton icon="expand" label="Full screen" onClick={() => act("full")} />}</>;
}

export type ArtifactPreview =
  | { kind: "message"; text: string; error: boolean }
  | { kind: "loading"; name: string; machine: string }
  | { kind: "pdf"; name: string }
  | { kind: "sheet"; name: string }
  | { kind: "html"; name: string; path: string; src: string }
  | { kind: "md"; html: string }
  | { kind: "image"; name: string; mime: string; data: string };

/// The previews that also show full screen.
const FULL_KINDS: ReadonlySet<ArtifactPreview["kind"]> = new Set(["html", "md", "image"] as const);

function ArtifactPreviewView({ value, model }: { value: ArtifactPreview; model: ArtifactsModel }) {
  const { live, act } = model;
  switch (value.kind) {
    case "message": return <div className={`agpmsg${value.error ? " derr" : ""}`}>{value.text}</div>;
    case "loading": return <div className="agpmsg"><Spinner />Reading {value.name} from {value.machine}…</div>;
    case "pdf": return <div className="agpmsg">PDFs open in a tab of their own. <Button onClick={() => act("pdf")}>Open {value.name}</Button></div>;
    case "sheet": return <div className="agpmsg">Spreadsheets open in a tab of their own. <Button onClick={() => act("sheet")}>Open {value.name}</Button></div>;
    case "html": return onPhone() ? <div className="agartframe-box"><iframe className="agartframe" sandbox={FRAME_SANDBOX} referrerPolicy="no-referrer" title={value.name} src={live ? value.src : "about:blank"} /></div> : <HtmlArtifacts value={value} model={model} />;
    case "md": return <div className="agartmd" dangerouslySetInnerHTML={{ __html: value.html }} />;
    case "image": return <div className="agartimg"><img alt={value.name} src={`data:${value.mime};base64,${value.data}`} /></div>;
  }
}

function HtmlArtifacts({ value, model }: { value: Extract<ArtifactPreview, { kind: "html" }>; model: ArtifactsModel }) {
  const [comparison, compare] = useState<string | null>(null);
  const options = model.artifacts.filter(a => a.kind === "html" && a.path !== value.path && !model.gone.has(a.path));
  const other = options.find(a => a.path === comparison);
  const label = (path: string) => relativeTo(model.cwd, path) ?? path;

  return <div className="art-pages">
    <ArtifactEditor name={value.name} path={label(value.path)} src={value.src} live={model.live}>
      {options.length > 0 && <Picker label="Compare with" placeholder="Compare" value={other?.path ?? null}
        options={options.map(a => ({ id: a.path, label: label(a.path) }))} onChange={compare} />}
    </ArtifactEditor>
    {other && <Comparison key={JSON.stringify([other.path, artifactVersion(other)])} artifact={other} primary={value.src} model={model} close={() => compare(null)} />}
  </div>;
}

function Comparison({ artifact, primary, model, close }: { artifact: Artifact; primary: string; model: ArtifactsModel; close(): void }) {
  const { machineId, cwd, live } = model;
  const { path, name } = artifact;
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    readArtifact(machineId, cwd, path, primary).then(page => {
      if (current) setSrc(page.kind === "html" ? page.src : "");
    }, () => { if (current) setSrc(""); });
    return () => { current = false; };
  }, [machineId, cwd, path, primary]);

  const dismiss = <IconButton icon="close" label="Close comparison" small look="quiet" onClick={close} />;
  return src ? <ArtifactEditor name={name} path={relativeTo(cwd, path) ?? path} src={src} live={live}>{dismiss}</ArtifactEditor>
    : <div className="agpmsg">{src === null ? <Spinner /> : "Could not load comparison."}{dismiss}</div>;
}
