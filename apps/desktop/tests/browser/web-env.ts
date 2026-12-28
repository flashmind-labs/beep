// The page as `beep-web` serves it: its capabilities, and the bridge's ways.
import type { Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

/// What `beep-web` reports: it hosts work, and its page is a tab of a browser elsewhere.
export const WEB = { local_host: true, metrics_recording: false, autostart: false, image_clipboard: false, desktop_control: false, option_taps: false, native_files: false, syncthing: false, plugins: true, forwards: false, app_window: false, own_window: false, notices: false, voice: false, reports: false, login_sessions: true, assistants: true, auto_projects: false };
export const PHONE_AGENT = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148";
export const SERVER = { id: "build-box", name: "build-box", online: true, can_host: true };
export const session = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "parity", agent: "codex", title: "Parity session", cwd: "/srv/project", status: "idle", state: "idle", doing: null, started_at: 1, last_activity: 1, external: false, question: null };

/// What no page of `beep-web` may ask of it: none of these has an answer there.
export const DESKTOP_ONLY = /^(dictation_|voice_|report_|plugin:)|^(allow_mac_permission|quit|set_option_taps|set_developer_mode|set_autostart|read_pasted_image|read_clipboard_image|hide_bar|resize_bar|set_zoom_level|zoom_level|copy_diagram_image|reveal_file|save_picture|open_log|local_file|open_local_file|open_in_editor|editors|desktop_timings|open_folder|agent_file_open|claude_sign_in|machine_forward_port|set_save_folder|use_downloads|plugins_open_folder|syncthing_in_use|project_syncthing_files|project_syncthing_mode)$/;

/// Opens the page as the bridge does: the capabilities are there before the app loads.
export async function openWeb(page: Page, responses: Record<string, unknown> = {}, { can = {}, url }: { can?: Partial<typeof WEB>; url?: string } = {}) {
  const capabilities = { ...WEB, ...can };
  await page.addInitScript(capabilities => {
    Reflect.set(window, "__BEEP_CAPABILITIES__", capabilities);
    Reflect.set(window, "__BEEP_PHONE__", false);
  }, capabilities);
  const mac = { id: SERVER.id, name: SERVER.name, enabled: true, status: "connected", error: null, permissions: {}, always_on: true };
  await openDesktop(page, false, { build_capabilities: capabilities, list_machines: [SERVER], mac_control: mac, ...responses }, "center", url);
}

const asked = (page: Page) => page.evaluate(() => window.__navigation.calls().map(call => call.command));
export const deskOnly = async (page: Page) => [...new Set((await asked(page)).filter(command => DESKTOP_ONLY.test(command)))];
