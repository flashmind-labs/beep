import { useEffect, useRef, useState, type FormEvent, type MouseEvent as ReactMouseEvent } from "react";
import { flushSync } from "react-dom";
import { invoke } from "../../ui/tauri.ts";
import { reason } from "../../ui/format.ts";
import { closeMenu, openMenu } from "../../ui/menu.tsx";
import { openSheet } from "../../ui/parts.tsx";
import { Button, Checkbox, ChipToggle, NO_AUTO, SheetHead, Spinner } from "../../ui/kit.tsx";
import type { Project } from "../../stores/project/projects-state.ts";
import type { Forge } from "../../stores/addproject/newproject-state.ts";
import {
  buildSaveRequest,
  canSaveRemote,
  describeMachineOutcomes,
  describePushOutcome,
  editExistingRemote,
  pickMoveOrigin,
  pickRemoteHost,
  pickRemoteMode,
  resetToAddRemote,
  startRemoteForm,
  submitLabel,
  type ProjectRemote,
  type ProjectRemotes,
  type RemoteForm,
  type SaveRemoteResult,
} from "../../stores/project/remotes-state.ts";

export function editProjectRemotes(project: Project, onChanged?: () => void) {
  closeMenu();
  let busy = false;
  const { close, render } = openSheet("Git remotes", "am-sheet project-rename-sheet project-remotes-sheet", {
    canClose: () => !busy,
  });
  flushSync(() =>
    render(
      <ProjectRemotesSheet
        project={project}
        close={close}
        pending={value => {
          busy = value;
        }}
        onChanged={onChanged}
      />,
    ),
  );
}

type LoadState =
  | { kind: "loading" }
  | { kind: "ready"; data: ProjectRemotes; forges: Forge[] }
  | { kind: "failed"; message: string };

function ProjectRemotesSheet({
  project,
  close,
  pending,
  onChanged,
}: {
  project: Project;
  close(): void;
  pending(value: boolean): void;
  onChanged?: () => void;
}) {
  const [loaded, setLoaded] = useState<LoadState>({ kind: "loading" });
  const [attempt, setAttempt] = useState(0);
  const [form, setForm] = useState<RemoteForm>(() => startRemoteForm(project.name, [], []));
  const [busy, setBusy] = useState(false);
  const [removing, setRemoving] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [outcome, setOutcome] = useState<SaveRemoteResult | null>(null);
  const saving = useRef(false);

  const load = async (preserveForm: boolean) => {
    const [data, forges] = await Promise.all([
      invoke<ProjectRemotes>("project_remotes", { project: project.name }),
      invoke<Forge[] | null>("project_forges").then(list => list ?? [], () => [] as Forge[]),
    ]);
    setLoaded({ kind: "ready", data, forges });
    if (!preserveForm) {
      setForm(startRemoteForm(project.name, data.remotes, forges));
    }
  };

  useEffect(() => {
    let active = true;
    setLoaded({ kind: "loading" });
    void Promise.all([
      invoke<ProjectRemotes>("project_remotes", { project: project.name }),
      invoke<Forge[] | null>("project_forges").then(list => list ?? [], () => [] as Forge[]),
    ])
      .then(([data, forges]) => {
        if (!active) return;
        setLoaded({ kind: "ready", data, forges });
        setForm(startRemoteForm(project.name, data.remotes, forges));
      })
      .catch(failure => {
        if (active) setLoaded({ kind: "failed", message: reason(failure) });
      });
    return () => {
      active = false;
    };
  }, [project.name, attempt]);

  const data = loaded.kind === "ready" ? loaded.data : null;
  const forges = loaded.kind === "ready" ? loaded.forges : [];
  const remotes = data?.remotes ?? [];
  const hasOrigin = remotes.some(r => r.name === "origin");
  const usableForges = forges.filter(f => f.owners.length > 0);
  const selectedForge = forges.find(f => f.host === form.host) ?? null;
  const hostError = form.mode === "create" && selectedForge && !selectedForge.owners.length ? selectedForge.error : null;

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (saving.current || !canSaveRemote(form) || hostError) return;
    saving.current = true;
    pending(true);
    setBusy(true);
    setError(null);
    setOutcome(null);

    try {
      const result = await invoke<SaveRemoteResult>("save_project_remote", {
        project: project.name,
        request: buildSaveRequest(form),
      });
      setOutcome(result);
      await load(false);
      onChanged?.();
    } catch (failure) {
      setError(reason(failure));
    } finally {
      saving.current = false;
      pending(false);
      setBusy(false);
    }
  };

  const remove = async (remote: ProjectRemote) => {
    if (saving.current) return;
    saving.current = true;
    pending(true);
    setBusy(true);
    setRemoving(remote.name);
    setError(null);
    setOutcome(null);

    try {
      const result = await invoke<SaveRemoteResult>("remove_project_remote", {
        project: project.name,
        name: remote.name,
      });
      setOutcome(result);
      await load(false);
      onChanged?.();
    } catch (failure) {
      setError(reason(failure));
    } finally {
      saving.current = false;
      pending(false);
      setBusy(false);
      setRemoving(null);
    }
  };

  const openOwnerMenu = (event: ReactMouseEvent<HTMLButtonElement>) => {
    const anchor = event.currentTarget;
    const owners = selectedForge?.owners ?? [];
    openMenu(
      event.nativeEvent,
      "Owner",
      owners.map(owner => ({
        label: owner,
        on: () => {
          setForm(current => ({ ...current, owner }));
          if (anchor.isConnected) anchor.focus();
        },
      })),
    );
  };

  const pushNote = outcome ? describePushOutcome(outcome.pushed) : null;
  const machineLines = outcome ? describeMachineOutcomes(outcome.machines) : [];
  const anyMachineFailed = outcome?.machines.some(m => m.status === "failed") ?? false;

  return (
    <form className="pr-form rm-form" onSubmit={event => void save(event)}>
      <SheetHead title="Git remotes" />

      {loaded.kind === "loading" && (
        <div className="am-wait">
          <Spinner />
          <span>Reading Git remotes…</span>
        </div>
      )}

      {loaded.kind === "failed" && (
        <div className="pr-host-error" role="alert">
          {loaded.message}{" "}
          <Button look="quiet" small disabled={busy} onClick={() => setAttempt(attempt + 1)}>
            Try again
          </Button>
        </div>
      )}

      {loaded.kind === "ready" && (
        <>
          <div className="rm-section">
            <div className="pr-label">Current remotes</div>
            {remotes.length === 0 ? (
              <p className="rm-empty">No Git remotes configured yet. Add one below to connect this project to a Git host.</p>
            ) : (
              <div className="rm-list">
                {remotes.map(remote => (
                  <div className={`rm-row${form.editing === remote.name ? " editing" : ""}`} key={remote.name}>
                    <div className="rm-info">
                      <span className="rm-name">{remote.name}</span>
                      <span className="rm-url" title={remote.url}>
                        {remote.url}
                      </span>
                      {remote.conflicts.map(conflict => (
                        <span className="rm-conflict" key={`${conflict.machine}:${conflict.url}`}>
                          {conflict.machine}: {conflict.url}
                        </span>
                      ))}
                    </div>
                    <div className="rm-acts">
                      <Button
                        look="quiet"
                        small
                        disabled={busy}
                        onClick={() => {
                          setError(null);
                          setForm(current => editExistingRemote(current, remote, forges));
                        }}
                      >
                        {remote.name === "origin" ? "Move" : "Edit"}
                      </Button>
                      <Button
                        look="quiet"
                        danger
                        small
                        disabled={busy}
                        onClick={() => void remove(remote)}
                      >
                        {removing === remote.name ? "Removing…" : "Remove"}
                      </Button>
                    </div>
                  </div>
                ))}
              </div>
            )}
            {data && data.offline.length > 0 && (
              <p className="pr-repository-note">
                Offline: {data.offline.join(", ")}. Remote changes will apply when they reconnect.
              </p>
            )}
          </div>

          <div className="pr-repositories rm-editor">
            <div className="rm-editor-head">
              <span className="pr-label">
                {form.editing
                  ? form.editing === "origin"
                    ? "Move origin to another repository"
                    : `Change ${form.editing}`
                  : hasOrigin
                    ? "Add or move a remote"
                    : "Connect to Git"}
              </span>
              {form.editing && (
                <Button
                  look="quiet"
                  small
                  disabled={busy}
                  onClick={() => setForm(resetToAddRemote(project.name, remotes, forges))}
                >
                  New remote instead
                </Button>
              )}
            </div>

            {!form.editing && hasOrigin && (
              <div className="rm-row-field">
                <div className="dchips">
                  <ChipToggle
                    label="Move origin"
                    selected={form.moveOrigin}
                    onToggle={() => setForm(current => pickMoveOrigin(current, true))}
                  />
                  <ChipToggle
                    label="Add another remote"
                    selected={!form.moveOrigin}
                    onToggle={() => setForm(current => pickMoveOrigin(current, false))}
                  />
                </div>
              </div>
            )}

            {!form.editing && (!hasOrigin || !form.moveOrigin) && (
              <div className="rm-row-field">
                <label className="pr-label" htmlFor="rm-name">
                  Remote name
                </label>
                <input
                  id="rm-name"
                  className="gp-field"
                  value={form.name}
                  placeholder={hasOrigin ? "mirror, upstream, forgejo…" : "origin"}
                  disabled={busy}
                  maxLength={100}
                  {...NO_AUTO}
                  onChange={event => {
                    const name = event.currentTarget.value;
                    setForm(current => ({ ...current, name }));
                  }}
                />
              </div>
            )}

            <div className="rm-row-field">
              <div className="pr-label">Destination</div>
              <div className="dchips">
                {usableForges.length > 0 && (
                  <ChipToggle
                    label="Create repository"
                    selected={form.mode === "create"}
                    onToggle={() => setForm(current => pickRemoteMode(current, forges, "create"))}
                  />
                )}
                <ChipToggle
                  label="Existing URL"
                  selected={form.mode === "url"}
                  onToggle={() => setForm(current => pickRemoteMode(current, forges, "url"))}
                />
              </div>
            </div>

            {form.mode === "create" && usableForges.length > 0 ? (
              <>
                <div className="rm-row-field">
                  <div className="pr-label">Repository on</div>
                  <div className="dchips">
                    {forges.map(forge => (
                      <ChipToggle
                        key={forge.host}
                        label={forge.github ? "GitHub" : forge.host}
                        selected={form.host === forge.host}
                        onToggle={() => setForm(current => pickRemoteHost(current, forges, forge.host))}
                      />
                    ))}
                  </div>
                </div>
                {hostError && (
                  <div className="am-msg bad" role="alert">
                    {hostError}
                  </div>
                )}
                {selectedForge && selectedForge.owners.length > 0 && (
                  <div className="am-line np-repository rm-row-field">
                    <div role="group" aria-labelledby="rm-owner-label">
                      <div id="rm-owner-label" className="pr-label">
                        Account or organization
                      </div>
                      <Button disabled={busy} onClick={openOwnerMenu} title={form.owner}>
                        {form.owner}
                      </Button>
                    </div>
                    <div role="group" aria-labelledby="rm-visibility-label">
                      <div id="rm-visibility-label" className="pr-label">
                        Visibility
                      </div>
                      <div className="dchips">
                        <ChipToggle
                          label="Private"
                          selected={form.isPrivate}
                          onToggle={() => setForm(current => ({ ...current, isPrivate: true }))}
                        />
                        <ChipToggle
                          label="Public"
                          selected={!form.isPrivate}
                          onToggle={() => setForm(current => ({ ...current, isPrivate: false }))}
                        />
                      </div>
                    </div>
                  </div>
                )}
                <div className="rm-row-field">
                  <label className="pr-label" htmlFor="rm-repo">
                    Repository name
                  </label>
                  <input
                    id="rm-repo"
                    className="gp-field"
                    value={form.repo}
                    placeholder="my-project"
                    disabled={busy}
                    maxLength={100}
                    {...NO_AUTO}
                    onChange={event => {
                      const repo = event.currentTarget.value;
                      setForm(current => ({ ...current, repo }));
                    }}
                  />
                </div>
              </>
            ) : (
              <div className="rm-row-field">
                <label className="pr-label" htmlFor="rm-url">
                  Remote URL
                </label>
                <input
                  id="rm-url"
                  className="gp-field"
                  value={form.url}
                  placeholder="https://github.com/org/repo.git or git@host:org/repo.git"
                  disabled={busy}
                  {...NO_AUTO}
                  onChange={event => {
                    const url = event.currentTarget.value;
                    setForm(current => ({ ...current, url }));
                  }}
                />
              </div>
            )}

            <label className="pr-option rm-push">
              <Checkbox
                checked={form.push}
                disabled={busy}
                change={push => setForm(current => ({ ...current, push }))}
              />
              <span>
                Push current branch
                <small>Pushes from an online checkout if it has commits.</small>
              </span>
            </label>
          </div>
        </>
      )}

      {outcome && (
        <div className={`rm-result${anyMachineFailed ? " warn" : ""}`} role="status">
          {machineLines.map((line, index) => (
            <div key={index}>{line}</div>
          ))}
          {pushNote && <div className={`rm-push-note ${pushNote.tone}`}>{pushNote.text}</div>}
        </div>
      )}

      {error && (
        <div className="am-msg bad" role="alert">
          {error}
        </div>
      )}

      <div className="gp-foot">
        <Button look="quiet" disabled={busy} onClick={close}>
          Close
        </Button>
        {loaded.kind === "ready" && (
          <Button type="submit" look="primary" disabled={busy || !canSaveRemote(form) || !!hostError}>
            {submitLabel(form, remotes, busy)}
          </Button>
        )}
      </div>
    </form>
  );
}
