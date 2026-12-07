// flsh's settings, the same on every machine: OpenRouter routing and the
// flsh part (stream idle timeout and auto-compact). Each part has its own
// draft, error and Save.
import { createStore } from "zustand";
import { invoke as tauriInvoke, type invoke as Invoke } from "../../ui/tauri.ts";
import { EMPTY, compactProblem, flshDraft, flshPartInput, routingProblem, type FlshDraft, type FlshPart, type FlshSettings, type OpenRouterEndpoint } from "./flsh-state.ts";
import { reason } from "../../ui/format.ts";

/// The edit of each part, `null` while it matches what is saved.
export type FlshDrafts = { [P in FlshPart]: FlshDraft[P] | null };

export interface FlshState {
  saved: FlshSettings | null;
  draft: FlshDrafts;
  errors: Record<FlshPart, string>;
  saving: boolean;
  requested: boolean;
}

const NO_ERRORS: Record<FlshPart, string> = { routing: "", compact: "" };
const NO_DRAFT: FlshDrafts = { routing: null, compact: null };

const problemOf = (part: FlshPart, d: FlshDraft[FlshPart]) => part === "routing" ? routingProblem(d as FlshDraft["routing"]) : compactProblem(d as FlshDraft["compact"]);

export function flshPanel(invoke: typeof Invoke) {
  const state = createStore<FlshState>()(() => ({ saved: null, draft: NO_DRAFT, errors: NO_ERRORS, saving: false, requested: false }));
  const set = state.setState;
  const fail = (e: unknown) => reason(e);

  async function load() {
    if (state.getState().requested) return;
    set({ requested: true });

    try { set({ saved: await invoke<FlshSettings>("flsh_settings_get"), errors: NO_ERRORS }); }
    catch (e) { const error = fail(e); set({ saved: EMPTY, errors: { routing: error, compact: error } }); }
  }

  /// Saves one part over the saved settings, so the other part is not touched.
  async function save(part: FlshPart) {
    const { draft, saved: before, saving } = state.getState();
    const submitted = draft[part];
    if (!submitted || !before || saving || problemOf(part, submitted)) return;
    set({ saving: true, errors: NO_ERRORS });

    try {
      await invoke("flsh_settings_save", { settings: flshPartInput(before, part, submitted) });
      const saved = await invoke<FlshSettings>("flsh_settings_get");
      set(now => ({ saved, draft: { ...now.draft, [part]: now.draft[part] === submitted ? null : now.draft[part] }, errors: NO_ERRORS }));
    } catch (e) { set({ errors: { ...NO_ERRORS, [part]: fail(e) } }); }
    finally { set({ saving: false }); }
  }

  function change<P extends FlshPart>(part: P, value: Partial<FlshDraft[P]>) {
    const { saved, draft } = state.getState();
    if (!saved) return;
    set({ draft: { ...draft, [part]: { ...(draft[part] ?? flshDraft(saved)[part]), ...value } } });
  }

  async function listProviders(model: string): Promise<OpenRouterEndpoint[]> {
    return invoke<OpenRouterEndpoint[]>("flsh_openrouter_model_providers", { model });
  }

  return { state, load, save, change, listProviders, discard: (part: FlshPart) => set(now => ({ draft: { ...now.draft, [part]: null }, errors: NO_ERRORS })) };
}

export type FlshPanel = ReturnType<typeof flshPanel>;

/// The one panel both of Settings' React roots follow, so a draft is not forked.
export const flshSettings = flshPanel(tauriInvoke);
