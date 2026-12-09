// pi's shared settings. `edits` holds only the parts the user changed, over what is saved, so a
// push that changes another field shows at once and is not overwritten by a save.
import { createStore } from "zustand";
import { invoke as tauriInvoke, type invoke as Invoke } from "../../ui/tauri.ts";
import { EMPTY_PI, parsePi, piChanges, piDraft, piInput, piProblem, type PiDraft, type PiSettings } from "./pi-settings-state.ts";
import { reason } from "../../ui/format.ts";

export interface PiState {
  saved: PiSettings | null;
  /// The parts of the form the user edited; null when none.
  edits: Partial<PiDraft> | null;
  error: string;
  saving: boolean;
}

export function piPanel(invoke: typeof Invoke) {
  const state = createStore<PiState>()(() => ({ saved: null, edits: null, error: "", saving: false }));
  const set = state.setState;

  /// Reads the saved settings: first, and again when a node pushes a change.
  async function load() {
    try { set({ saved: parsePi(await invoke<unknown>("pi_settings_get")) }); }
    catch (e) { set(now => ({ saved: now.saved ?? EMPTY_PI, error: reason(e) })); }
  }

  async function save() {
    const { saved, edits, saving } = state.getState();
    if (!saved || !edits || saving || piProblem({ ...piDraft(saved), ...edits })) return;
    const fields = piChanges(saved, edits);
    set({ saving: true, error: "" });

    try {
      const written = parsePi(await invoke<unknown>("pi_settings_save", { settings: piInput(saved, { ...piDraft(saved), ...edits }), fields }));
      set({ saved: written, edits: null });
    } catch (e) { set({ error: reason(e) }); }
    finally { set({ saving: false }); }
  }

  function change(value: Partial<PiDraft>) {
    set(now => ({ edits: { ...now.edits, ...value }, error: "" }));
  }

  return { state, load, save, change, discard: () => set({ edits: null, error: "" }) };
}

export type PiPanel = ReturnType<typeof piPanel>;

/// The one panel Settings follows.
export const piSettings = piPanel(tauriInvoke);
