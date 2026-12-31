// settings/: the Settings pages (credentials, coding agents, instructions,
// machines) and the window's sheet (sheet.ts). Entry: this file.
import { createRef, lazy, Suspense, useEffect, useState, type ReactNode, type ReactElement } from "react";
import { pickHere } from "../addproject/folderbrowser.tsx";
import { flushSync } from "react-dom";
import { useStore } from "zustand";
import { AllRoutines } from "../project/routines-page.tsx";
import { AgentsOverview, CodingAgentOverview, InstructionsOverview, MachinesOverview, SettingRow, SkillsOverview } from "./overview-view.tsx";
import { SkillsView } from "./skills-view.tsx";
import { VoiceView } from "./voice.tsx";
import { GeneralView } from "./general-view.tsx";
import { WebAssistants } from "./web-assistants.tsx";
import { PluginsView } from "./plugins-settings-view.tsx";
import { pluginsSettings } from "./plugins-settings.ts";
import { SkinPictures, type SkinGroup } from "./skin-pictures.tsx";
import { SettingsBreadcrumb, SettingsNavigation, SettingsShell, SettingsSection, SettingsHost, AgentSettingsSection, AgentsTabs, SettingsSheetFailure, SettingsLoading } from "./settings-shell-view.tsx";
import { conversationAppearance, setConversationAppearance } from "../../ui/conversation-appearance.ts";
import { Button, Group, Switch } from "../../ui/kit.tsx";
import { onPhone, WINDOWS } from "../../ui/platform.ts";
import { SKINS, frontLayout, paneDockPreference, pluginSkinId, setDefaultPaneDock, setFrontLayout, setSkin, setSystemSkin, skinPlugins, skinPreference, type FrontLayout, type FrontPage, type PaneDockDefault } from "../../ui/skin.ts";
import { agentAccountsContent, credentialsContent, renderCreds, CRED, ensureAgentAccounts, loadCreds } from "./accounts.tsx";
import { bar, embedInWindow, PANE, toWindow, windowRequests, setView } from "../../stores/bar/core.ts";
import { type BarPageSlot, openBarPage } from "../../stores/bar/bar-page.ts";
import { hintModel } from "../../stores/bar/hints.ts";
import { machinesIn, machinesOut, renderMachines } from "../machines/machines.tsx";
import { ensureMac, ensureMachines, MACHINES, machinesChanged, takeMac } from "../../stores/machines/machine-store.ts";
import type { MacControl } from "../../parts/machines/machine-state.ts";
import { harnessName } from "../../stores/settings/providers-state.ts";
import { diskStorage } from "../../ui/storage.ts";
import { back, CODING_AGENTS, fitPath, isPage, openSub, pageLabel, recallPath, rememberPath, samePath, selectPage, type SettingsPage, type SettingsPath, type SettingsSub } from "../../stores/settings/settings-nav.ts";
import { flshSettings } from "../../stores/settings/flsh.ts";
import { routingCatalog } from "../../stores/settings/flsh-state.ts";
import { ensureModels } from "../../stores/agents/model-store.ts";
import { RoutingView } from "./flsh-view.tsx";
import { invoke, useBuildCapabilities } from "../../ui/tauri.ts";
import { toggleShortcuts } from "../../ui/shortcutsheet.tsx";
import { SET, onSettingsChanged, setShown } from "../../stores/settings/settings-state.ts";

const LAYOUTS: readonly { id: FrontLayout; label: string }[] = [{ id: "board", label: "Board" }, { id: "list", label: "List" }];
const PANE_LAYOUTS: readonly { id: PaneDockDefault; label: string }[] = [{ id: "right", label: "Right" }, { id: "bottom", label: "Bottom" }];
const FRONT_PAGES: readonly { page: FrontPage; name: string; note: string }[] = [{ page: "project", name: "Projects", note: "A project's front page" }];
const LayoutSegmented = lazy(() => import("../../ui/aria-kit.tsx").then(({ Segmented }) => ({ default: Segmented<FrontLayout> })));
const PaneLayoutSegmented = lazy(() => import("../../ui/aria-kit.tsx").then(({ Segmented }) => ({ default: Segmented<PaneDockDefault> })));

const UsagePage = lazy(() => import("../center/usage-page.tsx").then(({ UsagePage }) => ({ default: UsagePage })));
const UsageTabs = lazy(() => import("../center/usage-page.tsx").then(({ UsageTabs }) => ({ default: UsageTabs })));

function LayoutPick({ page, name, note }: { page: FrontPage; name: string; note: string }) {
  const [layout, setLayout] = useState(() => frontLayout(page));
  return <SettingRow title={name} note={note}>
    <Suspense fallback={null}><LayoutSegmented label={`${name} layout`} options={LAYOUTS} value={layout} onChange={next => { setFrontLayout(page, next); setLayout(next); }}/></Suspense></SettingRow>;
}

function PaneLayoutPick() {
  const dock = useStore(paneDockPreference);
  return <SettingRow title="Session panel" note="Default position for files, changes and terminals">
    <Suspense fallback={null}><PaneLayoutSegmented label="Session panel layout" options={PANE_LAYOUTS} value={dock} onChange={setDefaultPaneDock} /></Suspense></SettingRow>;
}

function AppearanceView() {
  // A phone and the bar are too narrow for the drawings.
  const chips = onPhone() || !SET.root;
  const pref = useStore(skinPreference), appearance = useStore(conversationAppearance), plugins = useStore(skinPlugins, state => state.skins);
  const groups: SkinGroup[] = [
    { kind: "dark" as const, label: "Dark", skins: SKINS.filter(skin => !skin.light) },
    { kind: "light" as const, label: "Light", skins: SKINS.filter(skin => skin.light) },
    { kind: "plugin" as const, label: "Plugins", skins: plugins.map(skin => ({ ...skin, id: pluginSkinId(skin.id) })) },
  ].filter(group => group.skins.length > 0);
  const darkName = SKINS.find(skin => skin.id === pref.dark)?.name ?? "Linear";
  const lightName = SKINS.find(skin => skin.id === pref.light)?.name ?? "Light";
  const themeNote = pref.system ? `Switches between ${darkName} and ${lightName} with the system appearance` : "Switch between dark and light skins with the system appearance";
  const pressed = (kind: SkinGroup["kind"], id: string) => pref.system ? (kind === "dark" ? id === pref.dark : kind === "light" ? id === pref.light : false) : id === pref.active;
  return <>
    {chips ? <>
      <Group>
        <SettingRow title="System theme" note={themeNote}><Switch id="systemTheme" label="System theme" on={pref.system} flip={() => setSystemSkin(!pref.system)} /></SettingRow>
      </Group>
      {groups.map(group => <div className="dskins" key={group.label}><small>{group.label}</small><div>{group.skins.map(skin => <button className="dskin" key={skin.id} data-skin-pick={skin.id} aria-pressed={pressed(group.kind, skin.id)} onClick={() => setSkin(skin.id)}><i style={{ background: skin.swatch }} />{skin.name}</button>)}</div></div>)}
    </> : <SkinPictures groups={groups} pressed={pressed} note={themeNote} />}
    <Group title={onPhone() ? null : "Layout"}>
      {FRONT_PAGES.map(front => <LayoutPick key={front.page} {...front}/>)}
      {!onPhone() && <PaneLayoutPick />}
      {!onPhone() && <SettingRow title="Hide sidebar in conversations" note="A conversation you open gets the whole window"><Switch label="Hide sidebar in conversations" on={appearance.hideSidebar} flip={() => setConversationAppearance("hideSidebar", !appearance.hideSidebar)} /></SettingRow>}
    </Group>
    <Group title={onPhone() ? null : "Conversations"}>
      <SettingRow title="Conversation scrollbar" note="Show the scrollbar beside agent conversations"><Switch label="Conversation scrollbar" on={appearance.scrollbar} flip={() => setConversationAppearance("scrollbar", !appearance.scrollbar)} /></SettingRow>
      <SettingRow title="Prompt marks" note="Mark your messages in the conversation scrollbar"><Switch label="Prompt marks" on={appearance.promptMarks} flip={() => setConversationAppearance("promptMarks", !appearance.promptMarks)} /></SettingRow>
    </Group>
  </>;
}

function ComputerView({ mac, busy, setEnabled, allow }: { mac: MacControl; busy: boolean; setEnabled(enabled: boolean): void; allow(permission: "ScreenRecording" | "Accessibility"): void }) {
  const capabilities = useBuildCapabilities();
  if (!capabilities.local_host) return null;
  const p = mac.permissions, desktopControl = !WINDOWS && capabilities.desktop_control;
  const sub = !mac.enabled ? desktopControl ? "Beep can see the screen, click, type and run commands here when you ask" : "Beep can run commands and coding agents here when you ask"
    : mac.status === "failed" ? `Couldn't connect: ${mac.error || "unknown error"}` : mac.status === "connected" ? !desktopControl || p.screen_recording && p.accessibility ? "Connected" : "Connected. Allow both below" : "Connecting…";
  const permission = (key: "ScreenRecording" | "Accessibility", name: string, why: string, ok: boolean) => <SettingRow key={key} title={name} note={why}>{ok ? <span className="dtag ok">Allowed</span> : <Button data-allow={key} onClick={() => allow(key)}>Allow…</Button>}</SettingRow>;
  return <Group><SettingRow title="Let Beep use this computer" note={sub}><Switch label="Let Beep use this computer" on={mac.enabled} id="usemac" disabled={busy} flip={() => setEnabled(!mac.enabled)} /></SettingRow>
    {mac.enabled && desktopControl && <>{permission("ScreenRecording", "Screen Recording", "To see the screen", p.screen_recording)}{permission("Accessibility", "Accessibility", "To click, type and read app controls", p.accessibility)}</>}
  </Group>;
}

/// This Mac's own settings (`settings`).
export interface MacSettings {
  /// The name this Mac links with.
  name: string;
  version: string;
  autostart: boolean;
  /// Coding agents notify when they ask something or finish a turn.
  agent_notices: boolean;
  /// Review requests and assignments on git hosts notify.
  forge_notices: boolean;
  /// Where saves go now; null when no folder is reachable.
  save_folder: string | null;
  /// That folder was picked in Settings rather than Downloads.
  save_folder_picked: boolean;
  /// Updates to every release, patches included, not just minor releases.
  developer: boolean;
  /// Machines running an older beep-node update themselves when seen online.
  node_auto_update: boolean;
  /// Tapping Option twice opens or hides the bar.
  option_taps: boolean;
}

/// Draws Settings into `root` (the window's sheet), or the bar when none.
/// The sheet opens on `page` when given, else on the page picked last.
export async function renderSettings(root?: HTMLElement, page?: string) {
  // A new sheet starts on `page`, or where the last one was left.
  if (root !== undefined && root !== SET.root) {
    SET.path = isPage(page) ? selectPage(page) : recallPath(store());
    SET.agentsTab = "accounts";
  }
  if (root !== undefined) SET.root = root;
  else if (SET.root && !SET.root.isConnected) SET.root = null;
  // The window shows Settings as its sheet, never as a page of the pane.
  if (!SET.root && PANE) return windowRequests.notify({ kind: "settings" });
  if (!SET.root) setView("settings");
  const token = ++SET.token;
  const alive = () => SET.token === token && setShown();

  // What the last open read draws at once; the reads below revalidate it.
  if (SET.local) drawLocal();
  else if (root && shownSheet !== root) showSheet(root, <SettingsLoading />);

  const [got, mac] = await Promise.all([
    invoke<MacSettings>("settings"),
    ensureMac().catch(e => { console.warn(e); return null; }),
  ]).catch((e: unknown) => [e, null] as const);
  if (!alive()) return;

  if (got instanceof Error || typeof got !== "object") {
    SET.local = null;
    renderedPath = null;
    leavePage();
    if (SET.root) showSheet(SET.root, <SettingsSheetFailure error={String(got)} close={() => sheetOwner?.close()} />);
    else flushSync(() => openBarPage(() => { barSettings = null; }).show({ view: "settings-failure", error: String(got) }));
    return;
  }

  // What `settings` answered: an object that is not an Error.
  const set = got as MacSettings;
  SET.local = { set, mac };
  drawLocal();

  ensureMachines().catch(e => console.warn("machines:", e))
    .then(() => {
      if (!alive()) return;
      redrawSettings();
      // The git hosts say which machines have gh and teacli.
      if (CRED.list) renderCreds();
    });
  loadCreds();
  ensureAgentAccounts();
}

function drawLocal() {
  if (SET.root) {
    drawSheet();
  } else {
    barSettings ??= openBarPage(() => { barSettings = null; });
    drawBarSettings();
  }
}

/// Draws Settings again where it is shown, the sheet or the bar.
function redrawSettings() {
  if (!setShown()) return;
  if (SET.root) drawChrome();
  else drawBarSettings();
}

onSettingsChanged(redrawSettings);

const setRoot = () => SET.root ?? bar;

/// The pages the sheet lists now.
const sheetPages = () => SET.local ? settingsSections(SET.local.mac, true).map(([id]) => id) : [];

/// The box of the page whose own code draws it (Machines, the embedded views).
const pageHost = createRef<HTMLDivElement>();

/// The sheet's frame, which Settings renders its content in. The window
/// hands it over (sheet.ts), so the bar never loads the window's modules.
interface SettingsSheetOwner { show(sheet: HTMLElement, content: ReactNode): void; close(): void }
let sheetOwner: SettingsSheetOwner | null = null;
export function connectSettingsSheet(owner: SettingsSheetOwner) { sheetOwner = owner; }

// `shownSheet` is the sheet Settings is drawn in.
let renderedPath: SettingsPath | null = null;
let shownSheet: HTMLElement | null = null;
function showSheet(sheet: HTMLElement, content: ReactNode) {
  shownSheet = sheet;
  sheetOwner?.show(sheet, content);
}
function renderShell(sheet: HTMLElement, pages: SettingsPage[], path: SettingsPath, version: string) {
  const openPage = (page: SettingsPage) => goTo(selectPage(page));
  const openRow = (page: SettingsPage) => {
    // The Agents rows search finds are on its Configuration tab.
    if (page === "agents") SET.agentsTab = "config";
    openPage(page);
    drawChrome();
  };
  const openSubPage = (sub: SettingsSub) => {
    if (sub.kind === "agent") SET.agentsTab = "config";
    goTo(openSub(sub));
  };
  showSheet(sheet, <SettingsShell
    version={version}
    tools={pageTools(path)}
    navigation={<SettingsNavigation pages={pages} path={path} subs={railSubEntries} searchSubs={searchSubEntries} pageName={pageLabel} subName={subLabel} count={navCount} phone={onPhone()} openPage={openPage} openRow={openRow} openSub={openSubPage} />}
    breadcrumb={<SettingsBreadcrumb path={path} page={pageLabel(path.page)} sub={path.sub ? subLabel(path.sub) : null} openPage={openPage} />}
    close={() => sheetOwner?.close()}>
    {settingsSections(SET.local?.mac ?? null, true).find(([page]) => page === path.page)?.[1] ?? null}
  </SettingsShell>);
}

/// What a page puts at the right end of the top bar.
function pageTools(path: SettingsPath): ReactNode {
  switch (path.page) {
    // A phone keeps the tabs in the page.
    case "agents": return path.sub || onPhone() ? null : <AgentsTabs tab={SET.agentsTab} onTab={pickAgentsTab} />;
    case "usage": return <Suspense fallback={null}><UsageTabs /></Suspense>;
    default: return null;
  }
}

function pickAgentsTab(tab: typeof SET.agentsTab) {
  SET.agentsTab = tab;
  drawChrome();
}

/// The sheet closed: its pages stop drawing; its content goes with its frame.
export function settingsClosed() {
  if (!shownSheet) return;
  shownSheet = null;
  renderedPath = null;
  leavePage();
}
/// Draws the sheet's current page while keeping its navigation mounted.
function drawSheet() {
  const el = SET.root, local = SET.local;
  if (!el || !local) return;
  const sections = settingsSections(local.mac, true);
  const shown = sections.map(([id]) => id);
  const path = SET.path = fitPath(SET.path ?? recallPath(store()), shown, subExists);
  rememberPath(store(), path);
  const changed = shownSheet !== el || !renderedPath || !samePath(renderedPath, path);
  // The sheet itself held focus: the search field takes it when it mounts.
  const previousFocus = document.activeElement instanceof HTMLElement && document.activeElement !== el && el.contains(document.activeElement) ? document.activeElement : null;
  const focus = focusKey(el);
  if (changed) leavePage();
  renderShell(el, shown, path, local.set.version);
  if (changed) mountPage(path);
  renderedPath = path;
  if (previousFocus?.isConnected) previousFocus.focus({ preventScroll: true });
  else if (focus) refocus(el, focus);
}
function drawChrome() {
  const el = SET.root, path = SET.path, local = SET.local;
  if (!el?.isConnected || !path || !local) return;
  renderShell(el, sheetPages(), path, local.set.version);
}

/// Shows `path` in the sheet.
function goTo(path: SettingsPath) {
  if (!SET.root?.isConnected) return;
  if (SET.path && samePath(SET.path, path)) return;
  SET.path = path;
  drawSheet();
}

/// A page drawn by its own code opened `sub` (null: its page) under `page`.
function follow(page: SettingsPage, sub: SettingsSub | null) {
  if (!SET.root?.isConnected) return;
  const path = sub ? openSub(sub) : selectPage(page);
  if (SET.path && samePath(SET.path, path)) return;
  SET.path = path;
  renderedPath = path;
  rememberPath(store(), path);
  drawChrome();
}

/// Settings shows machine `id`'s page: at once when it is open, else when
/// it opens next.
export function showSettingsMachine(id: string) {
  const path = openSub({ kind: "machine", id });
  rememberPath(store(), path);
  goTo(path);
}

export function showSettingsAgent(id: string) {
  const path = openSub({ kind: "agent", id });
  rememberPath(store(), path);
  goTo(path);
}

/// The open sheet shows `page`, such as "machines".
export function showSettingsPage(page: string) {
  if (!isPage(page)) return;
  if (page === "agents") SET.agentsTab = "accounts";
  goTo(selectPage(page));
}

/// Esc in the sheet: from a subpage back to its page. False when on a page.
export function settingsBack() {
  if (!SET.root?.isConnected || !SET.path) return false;
  const to = back(SET.path);
  if (!to) return false;
  goTo(to);
  return true;
}

/// Stops the pages that draw themselves from drawing into the sheet.
function leavePage() {
  machinesOut();
  const unembed = SET.unembed;
  SET.unembed = null;
  unembed?.();
}

/// Draws the page of `path` that its own code draws, into its box.
function mountPage(path: SettingsPath) {
  const sub = path.sub;
  const box = pageHost.current;
  if (!box) return;

  if (path.page === "machines") {
    machinesIn(box, id => follow("machines", id ? { kind: "machine", id } : null), drawChrome);
    return renderMachines(sub?.kind === "machine" ? sub.id : null);
  }

  if (!PANE) return;

  if (path.page === "agents" && sub?.kind === "agent") {
    // The view draws its machine picker in a toolbar of its own, under the breadcrumb.
    SET.unembed = embedInWindow("providers", box, { agent: sub.id, settings: true });
  } else if (path.page === "instr") {
    SET.unembed = embedInWindow("instructions", box, null);
  }
}

let barSettings: BarPageSlot | null = null;
function drawBarSettings() {
  const current = barSettings, local = SET.local;
  if (!current || !local) return;
  const sections = settingsSections(local.mac, false).map(([, content]) => content);
  flushSync(() => current.show({ view: "settings", props: { version: local.set.version, sections, hints: hintModel([["esc", "close"]]) } }));
}

/// The sections of Settings, in order, each with the page it is.
function settingsSections(mac: MacControl | null, sheet: boolean): [SettingsPage, ReactElement][] {
  const sec = (page: LocalView & SettingsPage, title: string) => <SettingsSection key={page} page={page} title={title}>{localView(page)}</SettingsSection>;
  const host = (page: SettingsPage) => <SettingsHost key={page} page={page} hostRef={pageHost} />;
  const sub = SET.path?.sub;
  const agents = sheet && sub?.kind === "agent" ? host("agents")
    : <AgentSettingsSection key="agents" bar={sheet ? null : localView("agent-bar")} accounts={agentAccountsContent()} overview={sheet ? localView("agent-overview") : null} tab={SET.agentsTab} onTab={pickAgentsTab} />;
  return [
    ["general", sec("general", "General")],
    ["appearance", sec("appearance", "Appearance")],
    // A phone reads all of it in the usage pill's popover, and the bar has no room for a chart.
    ...(sheet && !onPhone() ? [["usage", sec("usage", "Usage")] as [SettingsPage, ReactElement]] : []),
    // A server is always lent, so it has no section to turn that off.
    ...(mac && !mac.always_on && !onPhone() ? [["mac", sec("mac", "This computer")] as [SettingsPage, ReactElement]] : []),
    ["machines", sheet ? host("machines") : sec("machines", "Machines")],
    ["agents", agents],
    ["routines", sec("routines", "Routines")],
    ...(useBuildCapabilities.getState().voice ? [["voice", sec("voice", "Voice")] as [SettingsPage, ReactElement]] : []),
    ["creds", sec("creds", "Credentials")],
    ...(useBuildCapabilities.getState().assistants ? [["assistants", sec("assistants", "Assistants")] as [SettingsPage, ReactElement]] : []),
    ["instr", sheet ? host("instr") : sec("instr", "Instructions")],
    ["skills", sheet ? sec("skills", "Skill libraries") : <SettingsSection key="skills" page="skills" title="Skills">{localView("skills-bar")}</SettingsSection>],
    // Plugins run on a desktop only, so a phone and the bar's column do not list them.
    ...(sheet && !onPhone() && useBuildCapabilities.getState().plugins ? [["plugins", sec("plugins", "Plugins")] as [SettingsPage, ReactElement]] : []),
  ];
}

/// What a subpage is called in the breadcrumb and the left pane.
function subLabel(sub: SettingsSub) {
  if (sub.kind === "machine") return MACHINES.list?.find(m => m.id === sub.id)?.name ?? "Machine";
  return harnessName(sub.id);
}

/// Whether a remembered subpage still has something to show. Lists not
/// read yet say yes; the page itself checks once they come.
function subExists(sub: SettingsSub) {
  if (sub.kind === "machine") {
    const list = MACHINES.list;
    return !list || list.some(m => m.id === sub.id);
  }

  return true;
}

/// The subpages a page lists under it in the left pane, once picked.
function railSubEntries(page: SettingsPage): SettingsSub[] {
  if (page === "machines") return (MACHINES.list ?? []).map(m => ({ kind: "machine", id: m.id }));
  return [];
}

/// Every subpage search can jump to directly.
function searchSubEntries(page: SettingsPage): SettingsSub[] {
  if (page === "machines") return (MACHINES.list ?? []).map(m => ({ kind: "machine", id: m.id }));
  if (page === "agents") return CODING_AGENTS.map(id => ({ kind: "agent", id }));
  return [];
}

/// A count beside a page in the left pane: the machines.
function navCount(page: SettingsPage) {
  return (page === "machines" ? MACHINES.list?.length : 0) ?? 0;
}

/// Disk-backed UI storage for settings navigation state.
function store() {
  return diskStorage;
}

const generalPending = new Set<string>();
const macPending = new Set<string>();

/// What a Settings section shows, drawn fresh from the module state on each render.
type LocalView = "general" | "appearance" | "usage" | "voice" | "routines" | "mac" | "machines" | "instr" | "creds" | "assistants" | "plugins" | "skills" | "skills-bar" | "agent-overview" | "agent-bar";
function localView(kind: LocalView): ReactNode {
  const local = SET.local;
  switch (kind) {
    case "general": return local ? <GeneralView
      settings={local.set} phone={onPhone()} busy={generalPending}
      autostart={(enabled: boolean) => void change(generalPending, "autostart", "set_autostart", { enabled })}
      notices={(enabled: boolean) => void change(generalPending, "notices", "set_agent_notices", { enabled })}
      optionTaps={(enabled: boolean) => void change(generalPending, "optionTaps", "set_option_taps", { enabled })}
      forgeNotices={(enabled: boolean) => void change(generalPending, "forgeNotices", "set_forge_notices", { enabled })}
      nodeUpdates={(enabled: boolean) => void change(generalPending, "nodeUpdates", "set_node_auto_update", { enabled })}
      developer={(enabled: boolean) => void change(generalPending, "developer", "set_developer_mode", { enabled })}
      chooseSaves={() => void pickHere("Save files to", local.set.save_folder).then(folder => { if (folder !== null) void change(generalPending, "saves", "set_save_folder", { folder }); }, e => console.warn(e))}
      useDownloads={() => void change(generalPending, "saves", "use_downloads", {})}
      shortcuts={() => PANE ? windowRequests.notify({ kind: "shortcuts" }) : toggleShortcuts()}
      report={() => PANE ? windowRequests.notify({ kind: "report" }) : toWindow("report")} /> : null;
    case "usage": return <Suspense fallback={null}><UsagePage /></Suspense>;
    case "appearance": return <AppearanceView />;
    case "routines": return <AllRoutines />;
    case "voice": return <VoiceView phone={onPhone()} credentials={() => goTo(selectPage("creds"))} />;
    case "mac": return local?.mac ? <ComputerView
      mac={local.mac} busy={macPending.size > 0}
      setEnabled={(enabled: boolean) => void change(macPending, "mac", "set_mac_control", { enabled })}
      allow={(permission: "ScreenRecording" | "Accessibility") => { invoke("allow_mac_permission", { permission }).catch(console.warn); }} /> : null;
    case "machines": return <MachinesOverview machines={MACHINES.list ?? (MACHINES.failed ? null : undefined)} open={() => { void renderMachines(); }} />;
    case "instr": return <InstructionsOverview open={() => toWindow("instructions")} />;
    case "creds": return credentialsContent();
    case "assistants": return <WebAssistants />;
    case "plugins": return <PluginsView store={pluginsSettings} />;
    case "skills": return <SkillsView />;
    case "skills-bar": return <SkillsOverview open={() => PANE ? windowRequests.notify({ kind: "settings" }) : toWindow("settings")} />;
    case "agent-bar": return <AgentsOverview open={() => toWindow("providers")} />;
    case "agent-overview": return <CodingAgentOverview open={(sub: SettingsSub) => { SET.agentsTab = "config"; goTo(openSub(sub)); }}><OpenRouterRouting /></CodingAgentOverview>;
  }
}

/// The first online machine that can host agents, followed as the machines change.
function useHostMachine(): string | null {
  const pick = () => MACHINES.list?.find(m => m.online && m.can_host !== false)?.id ?? null;
  const [machine, setMachine] = useState(pick);
  useEffect(() => {
    const changed = () => setMachine(pick());
    machinesChanged.add(changed);
    changed();
    return () => { machinesChanged.delete(changed); };
  }, []);
  return machine;
}

/// The models flsh, pi and omp offer on that machine, once each; empty while none is online.
function useRoutingCatalog() {
  const machine = useHostMachine();
  const [catalog, setCatalog] = useState(() => routingCatalog([], []));
  useEffect(() => {
    if (!machine) { setCatalog(routingCatalog([], [])); return; }
    let live = true;
    void Promise.all([ensureModels(machine, "flsh"), ensureModels(machine, "pi"), ensureModels(machine, "omp")]).then(([flsh, pi, omp]) => {
      if (live) setCatalog(routingCatalog(flsh?.models ?? [], pi?.models ?? [], omp?.models ?? []));
    });
    return () => { live = false; };
  }, [machine]);
  return catalog;
}

/// OpenRouter routing under the coding agents, with the models flsh and pi offer.
function OpenRouterRouting() { return <RoutingView panel={flshSettings} catalog={useRoutingCatalog()} />; }

/// Runs a settings command unless one of the same group is running.
async function change(pending: Set<string>, key: string, command: string, args: Record<string, unknown>) {
  if (pending.size) return;
  pending.add(key);
  redrawSettings();
  try {
    try {
      const answer = await invoke(command, args);
      if (command === "set_mac_control") takeMac(answer as MacControl);
    } catch (error) { console.warn(error); }
    if (setShown()) await renderSettings();
  } finally {
    pending.delete(key);
    redrawSettings();
  }
}

// The data attributes that name a Settings control when it has no id.
const FOCUS_KEYS = ["remove", "allow", "goto", "sub"];

/// What has focus inside `box`, as a selector that finds it again after
/// a redraw; null when focus is elsewhere.
function focusKey(box: HTMLElement) {
  const a = document.activeElement as HTMLElement | null;
  // A button disabled while it waited drops focus to the body; in the
  // sheet that would let Tab reach the page behind.
  if (!a || a === document.body) return box.closest(".cc-set") ? "*" : null;
  if (a === box || !box.contains(a)) return null;
  if (a.id) return `#${CSS.escape(a.id)}`;
  if (a.matches('#skillSyncSetting [role="switch"]')) return '#skillSyncSetting [role="switch"]';
  if (a.dataset.skinPick) return `[data-skin-pick="${CSS.escape(a.dataset.skinPick)}"]`;
  const k = FOCUS_KEYS.find(k => k in a.dataset);
  return k ? `[data-${k}="${CSS.escape(a.dataset[k]!)}"]` : "*";
}

/// Puts focus back after a redraw, on the same control when it is still
/// there, else on the sheet, so Tab never lands on the page behind.
function refocus(box: HTMLElement, key: string) {
  const again = key === "*" ? null : box.querySelector<HTMLButtonElement>(key);
  if (again && !again.disabled) return again.focus();
  (box.closest<HTMLElement>(".cc-set") || box).focus();
}

// Permissions are granted in System Settings; coming back shows them.
// Not while a token is typed in Credentials: the redraw would drop it.
// In the window the fields are in the sheet, not the pane.
window.addEventListener("focus", () => {
  const $set = (sel: string) => setRoot().querySelector<HTMLInputElement>(sel);
  if (setShown() && !$set("#credSecret")?.value && !$set("#agSecret")?.value) renderSettings();
});
