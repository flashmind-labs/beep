// pi's own settings the mesh shares, one mesh key per field: its default model and thinking
// level, default tools, theme, whether to hide thinking, and its packages. The node merges them
// into pi's settings.json on every machine. A save names the fields the user changed and writes
// only those, so another machine's change to a field left alone stays.
import type { ModelInfo } from "../agents/agentmodels.ts";

export const THINKING_LEVELS = ["off", "minimal", "low", "medium", "high", "xhigh", "max"] as const;
export const THEMES = ["dark", "light"] as const;

/// One `packages` entry. Any filter makes it pi's object form, which the page shows but does not
/// edit. A filter list that is empty is pi's "none of these", unlike null.
export interface PiPackage { source: string; autoload: boolean | null; extensions: string[] | null; skills: string[] | null; prompts: string[] | null; themes: string[] | null }

/// What `pi_settings_get` gives and `pi_settings_save` takes.
export interface PiSettings {
  default_provider: string | null; default_model: string | null; default_thinking_level: string | null;
  default_tools: string[] | null; theme: string | null; hide_thinking_block: boolean | null;
  packages: PiPackage[] | null;
}

export type PiField = keyof PiSettings;
export const EMPTY_PI: PiSettings = { default_provider: null, default_model: null, default_thinking_level: null, default_tools: null, theme: null, hide_thinking_block: null, packages: null };

/// What the form edits. Empty text is "pi's own default".
export interface PiDraft { provider: string; model: string; thinking: string; tools: string; theme: string; hide: boolean; packages: PiPackage[]; added: string }

const text = (value: unknown): string | null => typeof value === "string" ? value : null;
const strings = (value: unknown): string[] => Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [];
const optionalStrings = (value: unknown): string[] | null => Array.isArray(value) ? strings(value) : null;

function packageOf(value: unknown): PiPackage | null {
  if (typeof value !== "object" || value === null) return null;
  const item = value as Record<string, unknown>;
  if (typeof item.source !== "string") return null;
  return { source: item.source, autoload: typeof item.autoload === "boolean" ? item.autoload : null, extensions: optionalStrings(item.extensions), skills: optionalStrings(item.skills), prompts: optionalStrings(item.prompts), themes: optionalStrings(item.themes) };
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

/// The settings the draft stands for, over `saved`.
export function piInput(saved: PiSettings, draft: PiDraft): PiSettings {
  const tools = draft.tools.split(/\s+/).filter(Boolean);
  const added = draft.added.trim();
  const packages = added && !draft.packages.some(item => item.source === added)
    ? [...draft.packages, { source: added, autoload: null, extensions: null, skills: null, prompts: null, themes: null }]
    : draft.packages;
  return {
    default_provider: orNull(draft.provider), default_model: orNull(draft.model), default_thinking_level: orNull(draft.thinking),
    // An empty list is not unset: it keeps pi from starting any tool. Cleared text keeps a saved empty list.
    default_tools: tools.length ? tools : saved.default_tools?.length === 0 ? [] : null,
    theme: orNull(draft.theme),
    hide_thinking_block: draft.hide === (saved.hide_thinking_block ?? false) ? saved.hide_thinking_block : draft.hide,
    packages: packages.length ? packages : saved.packages === null ? null : [],
  };
}

const OWNER: Record<keyof PiDraft, PiField> = { provider: "default_provider", model: "default_model", thinking: "default_thinking_level", tools: "default_tools", theme: "theme", hide: "hide_thinking_block", packages: "packages", added: "packages" };

/// The fields the user changed: those whose draft parts were edited and now differ from `saved`.
/// A field left alone is not sent, so a change another machine made to it stays.
export function piChanges(saved: PiSettings, edits: Partial<PiDraft>): PiField[] {
  const next = piInput(saved, { ...piDraft(saved), ...edits });
  const edited = new Set(Object.keys(edits).map(key => OWNER[key as keyof PiDraft]));
  return [...edited].filter(field => JSON.stringify(next[field]) !== JSON.stringify(saved[field]));
}

/// Why the draft cannot be saved, or an empty string.
export function piProblem(draft: PiDraft): string {
  if (/\s/.test(draft.theme.trim())) return "A theme name has no spaces.";
  return "";
}

/// Whether a package has no filter, so pi writes it as a plain source.
export const isPlain = (item: PiPackage) => item.autoload === null && item.extensions === null && item.skills === null && item.prompts === null && item.themes === null;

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
