import { useEffect, useState } from "react";
import { useStore } from "zustand";
import { skillSync, projectSync, dockerContainers, toolUpdates, type SyncSettingKind } from "../../stores/settings/skill-sync.ts";
import type { MacSettings } from "./settings.tsx";
import { Button, Group, Switch } from "../../ui/kit.tsx";
import { SettingRow } from "./overview-view.tsx";
import { WebSessions } from "./web-sessions.tsx";
import { useBuildCapabilities } from "../../ui/tauri.ts";
import { followWebProjects, setAutomatic, webProjects } from "../../stores/project/web-projects-state.ts";
import { allowNotices } from "../../web/notices.ts";

interface Props {
  settings: MacSettings; phone: boolean; busy: ReadonlySet<string>;
  autostart(enabled: boolean): void; notices(enabled: boolean): void; optionTaps(enabled: boolean): void; forgeNotices(enabled: boolean): void; nodeUpdates(enabled: boolean): void; developer(enabled: boolean): void; chooseSaves(): void; useDownloads(): void; shortcuts(): void; report(): void;
}
const PREFERENCES: Record<SyncSettingKind, { store: typeof skillSync; id: string; title: string; loading: string; on: string; off: string }> = {
  skills: { store: skillSync, id: "skillSyncSetting", title: "Sync coding agent skills", loading: "Loading skill sync setting...", on: "Keep your coding agent skills in sync across your machines.", off: "Skill syncing is paused on all your machines. Existing files stay in place." },
  projects: { store: projectSync, id: "projectSyncSetting", title: "Project sync", loading: "Loading project sync setting...", on: "Sync projects across all your machines. Turning off keeps existing files in place.", off: "Paused for every project on all machines. Turn on to reconcile your projects." },
  docker: { store: dockerContainers, id: "dockerContainersSetting", title: "Docker containers in Running", loading: "Loading Docker setting...", on: "Sessions list the containers their agent starts, with their ports. Applies to new sessions.", off: "Sessions list only their own processes. Applies to new sessions." },
  tools: { store: toolUpdates, id: "toolUpdatesSetting", title: "Update tools automatically", loading: "Loading tool update setting...", on: "Each machine installs patch releases of gh, teacli, flsh and its coding agents once its agents are idle. Minor and major releases wait for you on Machines.", off: "Every tool update waits for you on Machines." },
};

function SyncPreference({ kind }: { kind: SyncSettingKind }) {
  const { store, id, title, loading, on, off } = PREFERENCES[kind];
  const state = useStore(store.state);
  useEffect(() => { void store.load(); }, [store]);
  const replaces = useBuildCapabilities(can => kind === "projects" && can.syncthing);
  const note = state.enabled === null ? loading : state.enabled ? replaces ? on.replace("your machines.", "your machines, in place of Syncthing.") : on : off;
  return <SettingRow id={id} title={title} note={note} extra={state.error && <span className="derr" role="alert">{state.error}{state.enabled === null && <> <Button look="quiet" onClick={() => void store.load()}>Retry</Button></>}</span>}><Switch label={title} on={state.enabled ?? false} disabled={state.busy || state.enabled === null} flip={() => void store.change()} /></SettingRow>;
}

function AutoProjects() {
  const projects = useStore(webProjects, s => s.projects);
  const error = useStore(webProjects, s => s.error);
  const busy = useStore(webProjects, s => s.busy);
  const title = "Add synced projects to this device";
  useEffect(() => { void followWebProjects(); }, []);
  return <SettingRow id="autoProjectsSetting" title={title} note="A project that two other devices sync comes here with its files. Adding stops below 5 GB of free disk." extra={error && <span className="derr" role="alert">{error}</span>}>
    <Switch label={title} on={projects?.automatic ?? false} disabled={busy || !projects} flip={() => void setAutomatic(!projects?.automatic)} />
  </SettingRow>;
}

/// What the browser gives a page of `beep-web`: its notifications, and installing it.
function BrowserRows() {
  const capabilities = useBuildCapabilities();
  const [permission, setPermission] = useState(() => capabilities.notices ? Notification.permission : "default");
  const note = !window.isSecureContext ? "Needs HTTPS or localhost"
    : !capabilities.notices ? "The browser shows no notifications"
    : permission === "granted" ? "On, while a page of Beep is open"
    : permission === "denied" ? "Blocked. Allow notifications for this site in the browser's site settings, then reload."
    : "Shown once you allow them";
  return <>
    <SettingRow title="Browser notifications" note={note}>
      {capabilities.notices && permission === "default" && <Button id="allowNotices" onClick={() => void allowNotices().then(setPermission, error => console.warn("notifications:", error))}>Allow…</Button>}
    </SettingRow>
    {!capabilities.own_window && <SettingRow title="Install as an app" note={window.isSecureContext ? "From the browser's menu or address bar: a window and icon of its own, a badge and more shortcuts" : "Needs HTTPS or localhost, as the badge does"}>{null}</SettingRow>}
  </>;
}

export function GeneralView(p: Props) {
  const s = p.settings;
  const capabilities = useBuildCapabilities();
  const idle = p.busy.size === 0;
  // A phone hosts no files and has no keyboard: those rows belong to the desktops.
  const desktop = !p.phone;
  return <>
    <Group title="Startup">
      {desktop && capabilities.autostart && <SettingRow title="Launch at login" note="Keep Beep in the tray after a restart">
        <Switch id="autostart" label="Launch at login" on={s.autostart} disabled={!idle} flip={() => p.autostart(!s.autostart)} />
      </SettingRow>}
      {desktop && capabilities.option_taps && <SettingRow title="Open with Option twice" note={s.option_taps ? "Tap Option twice in any app to open or hide the quick agent" : "Open the quick agent from the tray menu"}>
        <Switch id="optionTaps" label="Open with Option twice" on={s.option_taps} disabled={!idle} flip={() => p.optionTaps(!s.option_taps)} />
      </SettingRow>}
    </Group>
    <Group title="Notifications">
      <SettingRow title="Coding agent notifications" note={s.agent_notices ? "When a coding agent asks something or finishes a turn" : "Coding agents only show under Waiting"}>
        <Switch id="agentNotices" label="Coding agent notifications" on={s.agent_notices} disabled={!idle} flip={() => p.notices(!s.agent_notices)} />
      </SettingRow>
      <SettingRow title="Pull request notifications" note={s.forge_notices ? "When someone asks for your review or assigns you a pull request or issue" : "Review requests and assignments only show on Home"}>
        <Switch id="forgeNotices" label="Pull request notifications" on={s.forge_notices} disabled={!idle} flip={() => p.forgeNotices(!s.forge_notices)} />
      </SettingRow>
      {!capabilities.app_window && <BrowserRows />}
    </Group>
    <Group title="Sessions">
      <SyncPreference kind="docker" />
      {desktop && <SyncPreference kind="skills" />}
    </Group>
    <Group title="Files">
      {desktop && <SyncPreference kind="projects" />}
      {capabilities.auto_projects && <AutoProjects />}
      {desktop && capabilities.native_files && <SettingRow title="Save files to" note={s.save_folder ?? "No folder"}>
        <span>
          {s.save_folder_picked && <Button look="quiet" id="useDownloads" disabled={!idle} onClick={p.useDownloads}>Use Downloads</Button>}
          {capabilities.local_host && <Button id="chooseSaves" disabled={!idle} onClick={p.chooseSaves}>Choose…</Button>}
        </span>
      </SettingRow>}
    </Group>
    <Group title="Updates">
      <SyncPreference kind="tools" />
      {desktop && <SettingRow title="Update machines automatically" note={s.node_auto_update ? "Each machine updates beep-node when it is seen online, after its agents finish their turns" : "A notification says when a machine is behind"}>
        <Switch id="nodeAutoUpdate" label="Update machines automatically" on={s.node_auto_update} disabled={!idle} flip={() => p.nodeUpdates(!s.node_auto_update)} />
      </SettingRow>}
      {desktop && capabilities.app_window && <SettingRow title="Developer mode" note={s.developer ? "Updates to every release, patches included" : "Updates to minor releases only"}>
        <Switch id="developerMode" label="Developer mode" on={s.developer} disabled={!idle} flip={() => p.developer(!s.developer)} />
      </SettingRow>}
    </Group>
    <Group title="Help">
      {desktop && <SettingRow title="Keyboard shortcuts" note="Every shortcut, by where it works">
        <Button id="openShortcuts" onClick={p.shortcuts}>Show…</Button>
      </SettingRow>}
      {capabilities.reports && <SettingRow title="Report a problem" note="Collect logs from your machines and send them to us">
        <Button id="openReport" onClick={p.report}>Report…</Button>
      </SettingRow>}
    </Group>
    {capabilities.login_sessions && <WebSessions name={s.name} version={s.version} />}
  </>;
}
