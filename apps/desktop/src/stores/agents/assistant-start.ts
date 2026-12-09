// Starting the Home assistant: where it ran last and the native start. Kept apart from
// assistant-state.ts, which stays free of the app's native boundary.
import type { AgentHost, SentImage, Started } from "./agents-state.ts";
import { resolveAssistant } from "./assistant-state.ts";
import type { AssistantPick } from "../settings/assistant.ts";
import { withMentions } from "../agentpane/files-state.ts";
import { invoke } from "../../ui/tauri.ts";

/// The machine the assistant last ran on, so the next one starts there.
const ASSISTANT_MACHINE = "beep.assistantMachine.v1";

export const lastAssistantMachine = () => localStorage.getItem(ASSISTANT_MACHINE) ?? "";

export function keepAssistantMachine(machine: string) {
  try {
    localStorage.setItem(ASSISTANT_MACHINE, machine);
  } catch {
    // Only a convenience: the assistant then starts where Auto puts it.
  }
}

/// Starts the Home assistant in a machine's home folder with `pick`, the setting as
/// `loadAssistant` reads it, resolved against `hosts`: on `machine` when the user picked one,
/// else on the one it last ran on while that offers the harness, else on the one Auto picks,
/// this computer first. Remembers where it ran, unless `cwd` puts it in a project's folder. The device answers at once with the session
/// it shows as until its machine names it.
export async function beginAssistant(prompt: string, pick: AssistantPick, hosts: readonly AgentHost[], machine: string | null, images: readonly SentImage[] = [], cwd: string | null = null): Promise<Started> {
  const resolved = resolveAssistant(pick, hosts);
  const last = hosts.find(host => host.machine_id === lastAssistantMachine());
  const lastOffers = !!resolved.agent && !!last?.assistant && last.agents.includes(resolved.agent);
  const text = withMentions(prompt, [], images.length);
  const started = await invoke<Started>("agent_begin", { machineId: machine ?? (lastOffers ? last.machine_id : null), agent: resolved.agent, cwd, prompt: text, images, model: resolved.model, effort: resolved.effort, fast: resolved.fast ?? null, checkout: null, assistant: true, account: null });
  if (!cwd) keepAssistantMachine(started.session.machine_id);

  return { ...started, session: { ...started.session, assistant: true } };
}
