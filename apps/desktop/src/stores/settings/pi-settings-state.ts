// pi's own settings the mesh shares, as `settings/pi` holds them: its default model and thinking
// level, default tools, theme, whether to hide thinking, and its packages. The node merges them
// into pi's settings.json on every machine.
import type { ModelInfo } from "../agents/agentmodels.ts";

export const THINKING_LEVELS = ["off", "minimal", "low", "medium", "high", "xhigh", "max"] as const;
export const THEMES = ["dark", "light"] as const;

/// One `packages` entry. Any filter makes it pi's object form, which the page shows but does not edit.
export interface PiPackage { source: string; autoload: boolean | null; extensions: string[]; skills: string[]; prompts: string[]; themes: string[] }

/// What `pi_settings_get` gives and `pi_settings_save` takes. `revision` is the record's, 0 when
/// no machine saved one; a save names the revision it was based on.
export interface PiSettings {
  default_provider: string | null; default_model: string | null; default_thinking_level: string | null;
  default_tools: string[] | null; theme: string | null; hide_thinking_block: boolean | null;
  packages: PiPackage[] | null; revision: number;
}

export const EMPTY_PI: PiSettings = { default_provider: null, default_model: null, default_thinking_level: null, default_tools: null, theme: null, hide_thinking_block: null, packages: null, revision: 0 };

/// What the form edits. Empty text is "pi's own default".
export interface PiDraft { provider: string; model: string; thinking: string; tools: string; theme: string; hide: boolean; packages: PiPackage[]; added: string }

const text = (value: unknown): string | null => typeof value === "string" ? value : null;
const strings = (value: unknown): string[] => Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [];

function packageOf(value: unknown): PiPackage | null {
  if (typeof value !== "object" || value === null) return null;
  const item = value as Record<string, unknown>;
  if (typeof item.source !== "string") return null;
  return { source: item.source, autoload: typeof item.autoload === "boolean" ? item.autoload : null, extensions: strings(item.extensions), skills: strings(item.skills), prompts: strings(item.prompts), themes: strings(item.themes) };
}

/// Reads what the backend sent; a field of the wrong type counts as unset.
export function parsePi(value: unknown): PiSettings {
  if (typeof value !== "object" || value === null) return EMPTY_PI;
  const item = value as Record<string, unknown>;
  return {
    default_provider: text(item.default_provider), default_model: text(item.default_model), default_thinking_level: text(item.default_thinking_level),
    default_tools: Array.isArray(item.default_tools) ? strings(item.default_tools) : null,
    theme: text(item.theme), hide_thinking_block: typeof item.hide_thinking_block === "boolean" ? item.hide_thinking_block : null,
    packages: Array.isArray(item.packages) ? item.packages.map(packageOf).filter((entry): entry is PiPackage => entry !== null) : null,
    revision: typeof item.revision === "number" ? item.revision : 0,
  };
}

export function piDraft(saved: PiSettings): PiDraft {
  return {
    provider: saved.default_provider ?? "", model: saved.default_model ?? "", thinking: saved.default_thinking_level ?? "",
    tools: (saved.default_tools ?? []).join(" "), theme: saved.theme ?? "", hide: saved.hide_thinking_block ?? false,
    packages: saved.packages ?? [], added: "",
  };
}

const orNull = (value: string) => value.trim() === "" ? null : value.trim();

/// The record a save sends: the draft over `saved`, on `revision`, the one the draft began from.
export function piInput(saved: PiSettings, draft: PiDraft, revision: number): PiSettings {
  const tools = draft.tools.split(/\s+/).filter(Boolean);
  const added = draft.added.trim();
  const packages = added && !draft.packages.some(item => item.source === added)
    ? [...draft.packages, { source: added, autoload: null, extensions: [], skills: [], prompts: [], themes: [] }]
    : draft.packages;
  return {
    default_provider: orNull(draft.provider), default_model: orNull(draft.model), default_thinking_level: orNull(draft.thinking),
    default_tools: tools.length ? tools : null, theme: orNull(draft.theme),
    hide_thinking_block: draft.hide === (saved.hide_thinking_block ?? false) ? saved.hide_thinking_block : draft.hide,
    packages: packages.length ? packages : saved.packages === null ? null : [],
    revision,
  };
}

export function piChanged(saved: PiSettings, draft: PiDraft): boolean {
  return JSON.stringify(piInput(saved, draft, 0)) !== JSON.stringify({ ...saved, revision: 0 });
}

/// Why the draft cannot be saved, or an empty string.
export function piProblem(draft: PiDraft): string {
  if ((draft.provider.trim() === "") !== (draft.model.trim() === "")) return "Set the provider and the model together.";
  if (/\s/.test(draft.theme.trim())) return "A theme name has no spaces.";
  return "";
}

/// Whether a package has no filter, so pi writes it as a plain source.
export const isPlain = (item: PiPackage) => item.autoload === null && !item.extensions.length && !item.skills.length && !item.prompts.length && !item.themes.length;

/// pi's `defaultModel` for a catalog model: its id without the `provider/` it is listed under.
export function modelPart(model: Pick<ModelInfo, "id" | "provider">): string {
  return model.provider && model.id.startsWith(`${model.provider}/`) ? model.id.slice(model.provider.length + 1) : model.id;
}

/// The providers the catalog lists, once each.
export function providersOf(models: readonly ModelInfo[]): string[] {
  return [...new Set(models.flatMap(model => model.provider ? [model.provider] : []))].sort();
}

/// The model names of one provider, for the model field's suggestions.
export function modelsOf(models: readonly ModelInfo[], provider: string): string[] {
  return models.filter(model => model.provider === provider).map(modelPart);
}
