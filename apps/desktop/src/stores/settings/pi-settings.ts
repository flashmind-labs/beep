// pi's shared settings. The draft is the user's edit, kept while a node's push changes `saved`;
// a save names the revision the draft began from, so an edit over another machine's is refused.
import { createStore } from "zustand";
import { invoke as tauriInvoke, type invoke as Invoke } from "../../ui/tauri.ts";
import { EMPTY_PI, parsePi, piDraft, piInput, piProblem, type PiDraft, type PiSettings } from "./pi-settings-state.ts";
import { reason } from "../../ui/format.ts";

export interface PiState {
  saved: PiSettings | null;
  draft: PiDraft | null;
  /// The revision `draft` began from.
  base: number;
  error: string;
  saving: boolean;
}

export function piPanel(invoke: typeof Invoke) {
  const state = createStore<PiState>()(() => ({ saved: null, draft: null, base: 0, error: "", saving: false }));
  const set = state.setState;

  /// Reads the saved record: first, and again when a node pushes a change.
  async function load() {
    try { set({ saved: parsePi(await invoke<unknown>("pi_settings_get")) }); }
    catch (e) { set(now => ({ saved: now.saved ?? EMPTY_PI, error: reason(e) })); }
  }

  async function save() {
    const { saved, draft, base, saving } = state.getState();
    if (!saved || !draft || saving || piProblem(draft)) return;
    set({ saving: true, error: "" });

    try {
      const written = parsePi(await invoke<unknown>("pi_settings_save", { settings: piInput(saved, draft, base) }));
      set({ saved: written, draft: null });
    } catch (e) {
      // Another machine saved first: show its record, and the edit is dropped.
      set({ error: reason(e), draft: null });
      await load();
    } finally { set({ saving: false }); }
  }

  function change(value: Partial<PiDraft>) {
    const { saved, draft } = state.getState();
    if (!saved) return;
    set({ draft: { ...(draft ?? piDraft(saved)), ...value }, base: draft ? state.getState().base : saved.revision, error: "" });
  }

  return { state, load, save, change, discard: () => set({ draft: null, error: "" }) };
}

export type PiPanel = ReturnType<typeof piPanel>;

/// The one panel Settings follows.
export const piSettings = piPanel(tauriInvoke);
