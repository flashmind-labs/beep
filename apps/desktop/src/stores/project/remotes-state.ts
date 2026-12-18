// Pure state helpers for the project Git remotes sheet, testable without Tauri.
import { validName, type Forge } from "../addproject/newproject-state.ts";

export interface RemoteConflict {
  machine: string;
  url: string;
}

export interface ProjectRemote {
  name: string;
  url: string;
  conflicts: RemoteConflict[];
  machines: string[];
}

export interface ProjectRemotes {
  url: string;
  remotes: ProjectRemote[];
  offline: string[];
}

export type RemoteSource =
  | { kind: "url"; url: string }
  | { kind: "create"; host: string; owner: string; repo: string; private: boolean };

export interface SaveRemoteRequest {
  name: string;
  source: RemoteSource;
  push: boolean;
}

export type RemoteOutcomeStatus = "updated" | "pending_offline" | "failed";

export interface RemoteMachineOutcome {
  machine: string;
  status: RemoteOutcomeStatus;
  message: string | null;
}

export type PushOutcome =
  | { kind: "pushed"; machine: string; branch: string }
  | { kind: "empty_repo" }
  | { kind: "detached_head"; machine: string }
  | { kind: "failed"; machine: string; message: string };

export interface SaveRemoteResult {
  name: string;
  url: string | null;
  web_url: string | null;
  pushed: PushOutcome | null;
  machines: RemoteMachineOutcome[];
}

export type RemoteMode = "create" | "url";

export interface RemoteForm {
  /// Remote name being created or edited (e.g. "origin", "mirror").
  name: string;
  /// True when the user picked the "Move origin" toggle on a project that already has origin.
  moveOrigin: boolean;
  /// Non-null when editing/moving an existing remote by name.
  editing: string | null;
  mode: RemoteMode;
  url: string;
  host: string | null;
  owner: string;
  repo: string;
  isPrivate: boolean;
  push: boolean;
}

/// Default short repository name derived from `project` (`local/foo` or `org/foo` -> `foo`).
export function defaultRepoName(project: string): string {
  const parts = project.trim().split("/");
  const last = parts[parts.length - 1] ?? "";
  return validName(last) ? last : "";
}

/// Checks whether a remote name matches Beep's backend `valid_remote_name`.
export function validRemoteName(name: string): boolean {
  const trimmed = name.trim();
  return (
    trimmed.length > 0 &&
    trimmed.length <= 100 &&
    !/^[./-]/.test(trimmed) &&
    !/[./]$/.test(trimmed) &&
    !trimmed.includes("..") &&
    !trimmed.includes("//") &&
    /^[A-Za-z0-9_./-]+$/.test(trimmed)
  );
}

/// Checks whether an existing remote URL is acceptable before invoking backend validation.
export function validRemoteUrl(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed || /[\s\u0000-\u001f]/.test(trimmed)) return false;
  if (/^(https?:\/\/|ssh:\/\/|git:\/\/|git@)/.test(trimmed)) return true;
  return /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(trimmed);
}

/// Initial form state once forges and current remotes are known.
export function startRemoteForm(
  project: string,
  remotes: readonly ProjectRemote[],
  forges: readonly Forge[],
): RemoteForm {
  const hasOrigin = remotes.some(r => r.name === "origin");
  const firstForge = forges.find(f => f.owners.length > 0) ?? null;
  const mode: RemoteMode = firstForge ? "create" : "url";
  return {
    name: hasOrigin ? "" : "origin",
    moveOrigin: false,
    editing: null,
    mode,
    url: "",
    host: firstForge?.host ?? null,
    owner: firstForge?.owners[0] ?? "",
    repo: defaultRepoName(project),
    isPrivate: true,
    push: mode === "create",
  };
}

/// Switches the form into editing/moving an existing remote.
export function editExistingRemote(
  form: RemoteForm,
  remote: ProjectRemote,
  forges: readonly Forge[],
): RemoteForm {
  const firstForge = forges.find(f => f.owners.length > 0) ?? null;
  return {
    ...form,
    name: remote.name,
    moveOrigin: false,
    editing: remote.name,
    mode: "url",
    url: remote.url,
    host: form.host ?? firstForge?.host ?? null,
    owner: form.owner || firstForge?.owners[0] || "",
    push: false,
  };
}

/// Switches the form back to adding a new remote (or connecting origin if absent).
export function resetToAddRemote(
  project: string,
  remotes: readonly ProjectRemote[],
  forges: readonly Forge[],
): RemoteForm {
  return startRemoteForm(project, remotes, forges);
}

/// Switches between moving `origin` and adding another named remote.
export function pickMoveOrigin(form: RemoteForm, moveOrigin: boolean): RemoteForm {
  if (moveOrigin) return { ...form, moveOrigin: true, name: "origin" };
  return {
    ...form,
    moveOrigin: false,
    name: form.moveOrigin ? "" : form.name,
  };
}

/// Picks a connected host in Create mode and selects its first owner.
export function pickRemoteHost(form: RemoteForm, forges: readonly Forge[], host: string): RemoteForm {
  const forge = forges.find(f => f.host === host);
  return {
    ...form,
    host,
    owner: forge?.owners[0] ?? "",
  };
}

/// Switches between Create repository and Existing URL modes.
export function pickRemoteMode(form: RemoteForm, forges: readonly Forge[], mode: RemoteMode): RemoteForm {
  if (mode === "create") {
    const picked = form.host && forges.some(f => f.host === form.host)
      ? forges.find(f => f.host === form.host) ?? null
      : forges.find(f => f.owners.length > 0) ?? null;
    return {
      ...form,
      mode,
      host: picked?.host ?? form.host,
      owner: picked?.owners.includes(form.owner) ? form.owner : (picked?.owners[0] ?? ""),
      push: true,
    };
  }
  return { ...form, mode, push: false };
}

export function canSaveRemote(form: RemoteForm): boolean {
  if (!validRemoteName(form.name)) return false;
  if (form.mode === "create") {
    return !!form.host && !!form.owner && validName(form.repo);
  }
  return validRemoteUrl(form.url);
}

export function buildSaveRequest(form: RemoteForm): SaveRemoteRequest {
  const name = form.name.trim();
  const source: RemoteSource =
    form.mode === "create"
      ? {
          kind: "create",
          host: form.host ?? "",
          owner: form.owner,
          repo: form.repo.trim(),
          private: form.isPrivate,
        }
      : { kind: "url", url: form.url.trim() };
  return { name, source, push: form.push };
}

export function submitLabel(form: RemoteForm, remotes: readonly ProjectRemote[], busy: boolean): string {
  const exists = remotes.some(r => r.name === form.name.trim());
  if (busy) return form.mode === "create" ? "Creating…" : "Saving…";
  if (form.mode === "create") return exists ? `Create & move ${form.name.trim()}` : "Create & add remote";
  if (exists) return `Update ${form.name.trim()}`;
  return "Add remote";
}

export function describePushOutcome(push: PushOutcome | null): { tone: "ok" | "muted" | "bad"; text: string } | null {
  if (!push) return null;
  switch (push.kind) {
    case "pushed":
      return {
        tone: "ok",
        text: push.branch ? `Pushed ${push.branch} from ${push.machine}.` : `Pushed from ${push.machine}.`,
      };
    case "empty_repo":
      return { tone: "muted", text: "No commits yet, so nothing was pushed." };
    case "detached_head":
      return { tone: "muted", text: `${push.machine} is on a detached HEAD, so nothing was pushed.` };
    case "failed":
      return { tone: "bad", text: `Remote saved, but push from ${push.machine} failed: ${push.message}` };
  }
}

export function describeMachineOutcomes(outcomes: readonly RemoteMachineOutcome[]): string[] {
  const lines: string[] = [];
  const updated = outcomes.filter(o => o.status === "updated").map(o => o.machine);
  const offline = outcomes.filter(o => o.status === "pending_offline").map(o => o.machine);
  if (updated.length) lines.push(`Updated on ${updated.join(", ")}.`);
  if (offline.length) lines.push(`Queued for ${offline.join(", ")} when back online.`);
  for (const failed of outcomes.filter(o => o.status === "failed")) {
    lines.push(`${failed.machine}: ${failed.message ?? "failed"}`);
  }
  return lines;
}
