import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { AgentAccountsView, type AgentAccountActions } from "./agentaccounts-view.tsx";
import { subscribeChanges, subscribeEach, topic } from "../../ui/mesh-events.ts";
import { readUsage } from "../../stores/center/usage-store.ts";
import { forgetIdentity } from "../../stores/settings/profile-identity.ts";
import { accountName, codexTaskRunning, tokenDraft } from "../../stores/settings/agentaccounts.ts";
import type { AgentAccounts, AgentAccountsState, CodexFlow, CodexLogin, SignOutTool } from "../../stores/settings/agentaccounts.ts";
import type { SignInView } from "../../stores/machines/signin-state.ts";
import { apiKeys, cliHost, draft as credentialDraft, editFor, forgejoTokenPage, ghChoices, GITHUB_TOKEN_PAGE, githubAccounts, hostOf, sameLogin, teaHas, teaOffers, unsavedProviders, type ApiKey, type ApiProvider, type CliLogins, type CredCheck, type Credential, type CredState, type GhFlow, type GitHubAccount } from "../../stores/settings/credentials.ts";
import { copy } from "../../ui/clipboard.ts";
import { Icon, type IconName } from "../../ui/icons.tsx";
import { Button, Checkbox, GitChip, NO_AUTO, Picker, SkeletonRows, Spinner } from "../../ui/kit.tsx";
import type { Machine } from "../machines/machines.tsx";
import { ensureMachines, MACHINES } from "../../stores/machines/machine-store.ts";
import { openSignIn } from "../machines/signin.tsx";
import { setShown, settingsChanged } from "../../stores/settings/settings-state.ts";
import { Mounted } from "./settings-shell-view.tsx";
import { Channel, invoke, nativeFiles, hostName } from "../../ui/tauri.ts";
import { AMBIENT_MS, onShownChange } from "../../ui/active.ts";
import { pushedView } from "../../ui/snapshot-state.ts";
import { formatAgo, reason } from "../../ui/format.ts";

type CredMachines = { name: string; env?: { tools?: { name: string }[] } | null }[] | null;
interface CredentialActions {
  edit(key: string): void; cancel(): void; save(url: string, secret: string, clear: () => void): void; remove(id: string): Promise<void>;
  setOrganizations(id: string, enabled: string[] | null): Promise<void>;
  useCli(key: string): void; signIn(): void; cancelSignIn(): void; addAccount(open: boolean): void; useAccount(login: string): void; defaultAccount(id: string): Promise<void>; open(url: string): void;
}
function IconButton({ icon, label, onClick }: { icon: IconName; label: string; onClick: () => void | Promise<void> }) {
  const [busy, setBusy] = useState(false);
  return <Button look="quiet" className="dico" title={label} aria-label={label} disabled={busy} onClick={() => { const result = onClick(); if (result instanceof Promise) { setBusy(true); void result.finally(() => setBusy(false)); } }}><span><Icon name={icon} /></span></Button>;
}
function DefaultButton({ action }: { action: () => Promise<void> }) {
  const [busy, setBusy] = useState(false);
  return <Button small disabled={busy} onClick={() => { setBusy(true); void action().finally(() => setBusy(false)); }}>Make default</Button>;
}
function CliChip({ cli, machines }: { cli: string; machines: CredMachines }) {
  if (!machines) return null;
  const names = machines.filter(m => m.env?.tools?.some(t => t.name === cli)).map(m => m.name);
  return <GitChip title={names.length ? names.join(", ") : undefined}>{names.length === 0 ? `${cli} on no machine yet` : names.length === 1 ? `${cli} on ${names[0]}` : `${cli} on ${names.length} machines`}</GitChip>;
}
function Link({ href, actions, children }: { href: string; actions: CredentialActions; children: ReactNode }) { return <a href={href} className="dlink" onClick={e => { e.preventDefault(); e.stopPropagation(); actions.open(href); }}>{children}</a>; }
function Form({ state, actions, title, subtitle, children }: { state: CredState; actions: CredentialActions; title: string; subtitle?: string; children: ReactNode }) {
  const secret = useRef<HTMLInputElement>(null), url = useRef<HTMLInputElement>(null), edit = state.edit, key = edit?.kind === "api_key";
  const providers = unsavedProviders(state), picking = key && edit.provider === null;
  const [provider, setProvider] = useState(() => providers[0]?.provider ?? null);
  useLayoutEffect(() => { (url.current ?? secret.current)?.focus(); }, []);
  const save = () => actions.save(url.current?.value ?? (picking ? provider : null) ?? "", secret.current?.value ?? "", () => { if (secret.current) secret.current.value = ""; });
  return <div className="dcred-form"><div className="dline"><b>{title}</b>{subtitle && <span className="dfine">{subtitle}</span>}</div><div className={`dfield${state.error ? " err" : ""}`}>
    {edit?.kind === "forgejo" && !edit.id && <input ref={url} id="credUrl" className="url" type="url" placeholder="https://git.example.com" {...NO_AUTO} defaultValue={edit.url ?? ""} aria-label="Server URL" />}
    <div className="dline">{picking && <Picker label="Provider" field className="dprovider" options={providers.map(p => ({ id: p.provider, label: p.name }))} value={provider} onChange={setProvider} />}<input ref={secret} id="credSecret" type="password" className="dsecret" placeholder={key ? "Paste the key" : "Paste the token"} {...NO_AUTO} aria-label={key ? "Key" : "Token"} onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); save(); } }} /><Button look="primary" id="credSave" disabled={!!state.busy} onClick={save}>{key ? state.busy ? "Saving…" : "Save" : state.busy ? "Checking…" : "Check and save"}</Button><Button look="quiet" id="credCancel" onClick={actions.cancel}>Cancel</Button></div></div><span className="dsub">{children}</span><div className="derr" id="credErr">{state.error || ""}</div></div>;
}
function Waiting({ state, actions }: { state: CredState; actions: CredentialActions }) { const flow = state.ghFlow; if (!flow) return null; return <div className="dflow">{flow.code && <span>Enter code <code className="dflowcode">{flow.code}</code> on <Link href={flow.url} actions={actions}>GitHub</Link>{flow.copied && <span className="dmut"> (copied)</span>}</span>}<span className="dmuted"><Spinner />{flow.code ? "Waiting for GitHub" : "Starting gh…"}</span></div>; }
function Use({ label, busy, action }: { label: string; busy: boolean; action: () => void }) { return <Button look="primary" small disabled={busy} onClick={action}>{busy ? "Checking…" : label}</Button>; }
function GitRow({ icon, name, account, tag, usable, acts, chips, children }: { icon: IconName; name: string; account?: string; tag?: ReactNode; usable: boolean; acts: ReactNode; chips?: ReactNode; children?: ReactNode }) { return <div className={`dgit${usable ? "" : " off"}`}><span className="ic"><span><Icon name={icon} /></span></span><div className="l1"><b>{name}</b>{account && <span className="acct">{account}</span>}{tag}<span className="acts">{acts}</span></div>{chips && <div className="l2">{chips}</div>}{children}</div>; }
function CheckChip({ check, name, known }: { check: CredCheck | undefined; name: string; known: boolean }) {
  if (check?.state === "checking") return <GitChip>checking from your machines…</GitChip>;
  if (check?.state === "valid") return check.machine ? <GitChip title={`This device cannot reach ${name}; ${check.machine} can`}>checked from {check.machine}</GitChip> : null;
  if (check?.state === "refused") return <GitChip kind="err" title={check.message}>token refused</GitChip>;
  if (check?.state === "unreachable") return <GitChip kind="warn" title={check.message}>not reachable from any of your machines</GitChip>;
  return known ? null : <GitChip kind="warn">not checked: Beep could not reach it</GitChip>;
}
function EditRemove({ actions, name, keyName, id }: { actions: CredentialActions; name: string; keyName: string; id: string }) { return <><IconButton icon="edit" label={`Replace the token for ${name}`} onClick={() => actions.edit(keyName)} /><IconButton icon="remove" label={`Remove ${name}`} onClick={() => actions.remove(id)} /></>; }
function Organizations({ account, actions, close }: {
  account: GitHubAccount; actions: CredentialActions; close(): void;
}) {
  const [selected, setSelected] = useState(account.enabled_orgs ?? account.orgs);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function save(enabled: string[] | null) {
    setBusy(true);
    setError("");
    try {
      await actions.setOrganizations(account.id, enabled);
      close();
    } catch (cause) {
      setError(reason(cause));
      setBusy(false);
    }
  }

  return <div className="dgithub-orgs" role="group" aria-label={`Organizations for @${account.login}`}>
    <span>Personal repositories for @{account.login} stay enabled.</span>
    {account.orgs.map(org => <label key={org}>
      <Checkbox checked={selected.includes(org)} disabled={busy}
        change={on => setSelected(current => on ? [...current, org] : current.filter(name => name !== org))} />
      {org}
    </label>)}
    <span className="dmut">Beep will use this account for selected owners only. This removes its default GH_TOKEN from new processes. GitHub token permissions stay unchanged.</span>
    {error && <span className="derr" role="alert">{error}</span>}
    <div className="l2">
      <Button small look="primary" disabled={busy} onClick={() => void save(selected)}>Save selection</Button>
      <Button small disabled={busy} onClick={close}>Cancel</Button>
      {account.enabled_orgs != null && <Button small disabled={busy} onClick={() => void save(null)}>Restore unrestricted access</Button>}
    </div>
  </div>;
}

function Account({ account, state, machines, actions }: { account: GitHubAccount; state: CredState; machines: CredMachines; actions: CredentialActions }) {
  const [managing, setManaging] = useState(false);
  const usable = !account.unreadable, cli = state.cli, ghHere = cli?.github_accounts?.some(g => sameLogin(g.login, account.login)) || cli?.github?.state === "signed_in", what = account.login ? `@${account.login}` : "GitHub", orgs = account.enabled_orgs ?? account.orgs ?? [], more = orgs.slice(3);
  return <GitRow icon="github" name="GitHub" account={account.login ? `@${account.login}` : ""} usable={usable} tag={account.default && <GitChip title={account.enabled_orgs == null ? "GH_TOKEN on your machines" : "Default for enabled owners only"}>default</GitChip>} acts={<>{!usable && ghHere && <Use label="Use gh sign-in" busy={state.cliBusy === "github"} action={() => actions.useCli("github")} />}{!account.default && <DefaultButton action={() => actions.defaultAccount(account.id)} />}<EditRemove actions={actions} name={what} keyName={`github:${account.id}`} id={account.id} /></>} chips={<>{!usable && <GitChip kind="err">Re-enter this token</GitChip>}{usable && <Button small aria-expanded={managing} onClick={() => setManaging(!managing)}>Manage organizations</Button>}{account.enabled_orgs != null && <GitChip>{orgs.length ? `${orgs.length} of ${account.orgs.length} enabled` : "Personal only"}</GitChip>}{orgs.slice(0, 3).map(org => <GitChip key={org}>{org}</GitChip>)}{more.length > 0 && <GitChip title={more.join(", ")}>+{more.length}</GitChip>}<CliChip cli="gh" machines={machines} /></>}>
    {managing && <Organizations account={account} actions={actions} close={() => setManaging(false)} />}
    {!usable && state.cliError?.key === "github" && <span className="derr">{state.cliError.message}</span>}
  </GitRow>;
}
function Choices({ state, accounts, actions }: { state: CredState; accounts: GitHubAccount[]; actions: CredentialActions }) { return <>{ghChoices(state.cli, accounts).map(g => <div className="dline dsm" key={g.login}><span className="dmut">gh on {hostName()} as @{g.login}</span>{g.active && <span className="dsub">active</span>}<span className="dpush"><Use label="Use" busy={state.cliBusy === `gh:${g.login}`} action={() => actions.useAccount(g.login)} /></span></div>)}</>; }
function GithubForm({ state, actions, id }: { state: CredState; actions: CredentialActions; id: string }) { return <Form state={state} actions={actions} title="GitHub" subtitle={id === "new" ? "Another account" : "Replace the token"}>Make one on <Link href={GITHUB_TOKEN_PAGE} actions={actions}>GitHub</Link> with repo access, or run <code>gh auth login</code> in Terminal and use that sign-in instead.</Form>; }
function Github({ state, machines, actions, part }: { state: CredState; machines: CredMachines; actions: CredentialActions; part: "rows" | "adding" }) {
  const accounts = githubAccounts(state), edit = state.edit, gh = state.cli?.github, choices = ghChoices(state.cli, accounts);
  if (!accounts.length && part === "adding") return null;
  if (!accounts.length && edit?.kind === "github") return <GithubForm state={state} actions={actions} id={edit.id ?? "new"} />;
  if (!accounts.length) {
    const several = choices.length > 1 && !state.ghFlow;
    const account = several ? `gh on ${hostName()} has ${choices.length} accounts` : gh?.state === "signed_in" ? gh.account ? `gh on ${hostName()} as @${gh.account}` : `gh signed in on ${hostName()}` : "";
    const paste = <Button look={gh || several ? "quiet" : "secondary"} small onClick={() => actions.edit("github")}>Paste a token</Button>;
    return <GitRow icon="github" name="GitHub" account={account} usable={false} acts={state.ghFlow ? <Button look="quiet" small onClick={e => { e.currentTarget.disabled = true; actions.cancelSignIn(); }}>Cancel</Button> : <>{!several && gh?.state === "signed_in" && <Use label="Use gh sign-in" busy={state.cliBusy === "github"} action={() => actions.useCli("github")} />}{!several && gh?.state === "signed_out" && <Button look="primary" small onClick={actions.signIn}>Sign in with GitHub</Button>}{paste}</>} chips={<CliChip cli="gh" machines={machines} />}>
      {!several && !state.ghFlow && gh?.state === "signed_out" && <span className="dsub">Opens GitHub in your browser, then saves the sign-in here</span>}{!several && !state.ghFlow && gh?.state === "missing" && <span className="dsub">Make a token on <Link href={GITHUB_TOKEN_PAGE} actions={actions}>GitHub</Link>, then paste it.<br />Or install GitHub CLI (<code>brew install gh</code>) and sign in here</span>}{several && <div className="dgrid6"><Choices state={state} accounts={accounts} actions={actions} /></div>}<Waiting state={state} actions={actions} />{state.cliError?.key === "github" && <span className="derr">{state.cliError.message}</span>}
    </GitRow>;
  }
  const adding = edit?.kind === "github" && (!edit.id || edit.id === "new");
  if (part === "rows") return <>{accounts.map(account => edit?.kind === "github" && edit.id === account.id ? <GithubForm key={account.id} state={state} actions={actions} id={account.id} /> : <Account key={account.id} account={account} state={state} machines={machines} actions={actions} />)}</>;
  return <>{adding ? <GithubForm state={state} actions={actions} id="new" /> : (state.ghAdd || state.ghFlow) && <div className="dcred-form"><div className="dline"><b>Add another GitHub account</b><span className="dpush"><Button look="quiet" small onClick={e => { if (state.ghFlow) { e.currentTarget.disabled = true; actions.cancelSignIn(); } else actions.addAccount(false); }}>Cancel</Button></span></div><div className="dgrid6 dind">{state.ghFlow ? <Waiting state={state} actions={actions} /> : <><Choices state={state} accounts={accounts} actions={actions} /><div className="dline tight">{(gh?.state === "signed_in" || gh?.state === "signed_out") && <Button small onClick={actions.signIn}>Sign in with GitHub</Button>}<Button look={gh?.state === "signed_in" || gh?.state === "signed_out" ? "quiet" : "secondary"} small onClick={() => actions.edit("github:new")}>Paste a token</Button></div>{gh?.state === "missing" ? <span className="dsub">Make a token on <Link href={GITHUB_TOKEN_PAGE} actions={actions}>GitHub</Link> while signed in as the other account, then paste it</span> : (gh?.state === "signed_in" || gh?.state === "signed_out") && <span className="dsub">Sign in adds the account to gh here too.{(() => { const saved = accounts.filter(a => state.cli?.github_accounts?.some(g => sameLogin(g.login, a.login))).map(a => `@${a.login}`); return saved.length ? ` ${saved.join(", ")} ${saved.length > 1 ? "are" : "is"} in Beep already.` : ""; })()}</span>}</>}{state.cliError?.key === "github" && <span className="derr">{state.cliError.message}</span>}</div></div>}</>;
}
function Forgejo({ credential, state, machines, actions }: { credential: Extract<Credential, { kind: "forgejo" }>; state: CredState; machines: CredMachines; actions: CredentialActions }) {
  const name = hostOf(credential.url), key = `forgejo:${credential.url}`, usable = !credential.unreadable, check = state.checks?.[credential.id];
  if (state.edit?.kind === "forgejo" && state.edit.id === credential.id) { const page = forgejoTokenPage(credential.url); return <Form state={state} actions={actions} title={name} subtitle="Replace the token">{page && <>Make one at <Link href={page} actions={actions}>{hostOf(page)}</Link>, with repository and issue access.</>}</Form>; }
  const login = credential.account || (check?.state === "valid" ? check.account : ""), error = state.cliError?.key === key ? state.cliError.message : check?.state === "refused" ? check.message : "";
  return <GitRow icon="forgejo" name={name} account={usable && login ? `@${login}` : ""} usable={usable} acts={<>{!usable && teaHas(state.cli, credential.url) && <Use label="Use teacli sign-in" busy={state.cliBusy === key} action={() => actions.useCli(key)} />}<EditRemove actions={actions} name={name} keyName={`forgejo:${credential.id}`} id={credential.id} /></>} chips={<>{!usable && <GitChip kind="err">Re-enter this token</GitChip>}{usable && <CheckChip check={check} name={name} known={!!credential.account} />}<CliChip cli="teacli" machines={machines} /></>}>{error && <span className="derr">{error}</span>}</GitRow>;
}
function ApiKeyRow({ credential, state, actions }: { credential: ApiKey; state: CredState; actions: CredentialActions }) {
  const provider = state.providers?.find(p => p.provider === credential.provider), name = provider?.name ?? credential.provider;
  if (state.edit?.kind === "api_key" && state.edit.id === credential.id) return <Form state={state} actions={actions} title={name} subtitle="Replace the key">{null}</Form>;
  return <GitRow icon="key" name={name} account={`…${credential.last4}`} usable={!credential.unreadable} acts={<><IconButton icon="edit" label={`Replace the key for ${name}`} onClick={() => actions.edit(`api_key:${credential.id}`)} /><IconButton icon="remove" label={`Remove ${name}`} onClick={() => actions.remove(credential.id)} /></>} chips={<>{credential.unreadable && <GitChip kind="err">Re-enter this key</GitChip>}<GitChip title="The env var your machines get">{credential.env_var}</GitChip></>} />;
}
function CredentialsView({ state, machines, actions }: { state: CredState; machines: CredMachines; actions: CredentialActions }) {
  if (state.list === undefined) return <SkeletonRows widths={[78, 56]} />;
  if (state.list === null) return <div className="dmuted">Could not load your credentials.</div>;
  const addingForgejo = state.edit?.kind === "forgejo" && !state.edit.id, accounts = githubAccounts(state);
  const canAddGithub = accounts.length > 0 && !(state.edit?.kind === "github" && (!state.edit.id || state.edit.id === "new")) && !state.ghAdd && !state.ghFlow;
  const keys = apiKeys(state), addingKey = state.edit?.kind === "api_key" && !state.edit.id;
  return <div className="dcreds"><div className="dcred-head">Git hosts</div><Github state={state} machines={machines} actions={actions} part="rows" />
    {state.list.filter((credential): credential is Extract<Credential, { kind: "forgejo" }> => credential.kind === "forgejo").map(credential => <Forgejo key={credential.id} credential={credential} state={state} machines={machines} actions={actions} />)}
    {teaOffers(state.cli, state.list).map(server => { const key = `forgejo:${server.url}`; return <GitRow key={key} icon="forgejo" name={hostOf(server.url)} account={`teacli on ${hostName()}`} usable={false} acts={<Use label="Use teacli sign-in" busy={state.cliBusy === key} action={() => actions.useCli(key)} />}><span className="dsub">Signed in with teacli here, not in Beep yet</span>{state.cliError?.key === key && <span className="derr">{state.cliError.message}</span>}</GitRow>; })}
    <Github state={state} machines={machines} actions={actions} part="adding" />
    {addingForgejo && <Form state={state} actions={actions} title="New Forgejo/Gitea server" subtitle="one token per server, teacli on every machine">Make one on your server at <code>/user/settings/applications</code>, with repository and issue access. Or run <code>{"teacli login https://<server> --token <token>"}</code> on {hostName()} and use that sign-in.</Form>}
    {(canAddGithub || !addingForgejo) && <div className="dline tight wrap dmt6">{canAddGithub && <Button small onClick={() => actions.addAccount(true)}>+ Add another GitHub account</Button>}{!addingForgejo && <Button small onClick={() => actions.edit("forgejo")}>+ Add a Forgejo/Gitea server</Button>}</div>}
    <div className="dcred-head">API keys</div>
    {!keys.length && !addingKey && <span className="dsub">Your machines get each key as an env var, for flsh's image, video, 3D and speech tools. Keys your machines' coding agents are signed in with are added here too.</span>}
    {keys.map(credential => <ApiKeyRow key={credential.id} credential={credential} state={state} actions={actions} />)}
    {addingKey ? <Form state={state} actions={actions} title="New API key">{null}</Form> : unsavedProviders(state).length > 0 && <div className="dline tight wrap dmt6"><Button small onClick={() => actions.edit("api_key")}>+ Add an API key</Button></div>}
  </div>;
}

/// Settings, Credentials (`credentials.ts` holds its logic).
export const CRED: CredState = { list: undefined, github: undefined, edit: null, busy: false, error: "", cli: undefined, cliBusy: "", cliError: null, ghFlow: null, ghAdd: false, checks: {} };

const redrawCreds = () => { if (setShown()) renderCreds(); };

/// Asks gh and teacli on this Mac what they are signed in to, then redraws.
async function loadCliLogins() {
  try {
    CRED.cli = await invoke<CliLogins>("cli_logins");
  } catch (e) {
    console.warn(e);
    CRED.cli = null;
  }

  redrawCreds();
}

/// Checks each saved Forgejo token Beep could not check when it was saved,
/// once per token: from this device, else from a machine with teacli.
function checkForgejo(list: Credential[]) {
  const checks = (CRED.checks ??= {});

  for (const c of list) {
    if (c.kind !== "forgejo" || c.unreadable || c.account || checks[c.id]) continue;
    checks[c.id] = { state: "checking" };
    invoke<CredCheck>("check_credential", { id: c.id })
      .then(check => { checks[c.id] = check; })
      .catch(e => { console.warn(e); delete checks[c.id]; })
      .finally(redrawCreds);
  }
}

/// Lists the credentials again and redraws their section.
export async function loadCreds() {
  loadCliLogins();

  try {
    // When the accounts cannot be read, the credentials list has the one
    // GitHub token.
    const accounts = invoke<GitHubAccount[]>("list_github_accounts").catch(e => { console.warn(e); return undefined; });
    const providers = CRED.providers ? Promise.resolve(CRED.providers) : invoke<ApiProvider[]>("api_providers");
    const [list, github, known] = await Promise.all([invoke<Credential[]>("list_credentials"), accounts, providers]);
    CRED.list = list;
    CRED.github = github;
    CRED.providers = known;
    checkForgejo(list);
  } catch (e) {
    console.warn(e);
    CRED.list ??= null;
  }

  redrawCreds();
}

/// Runs gh's browser sign-in: Beep shows the code gh prints (and copies
/// it), GitHub opens in the browser, and once the code is entered there the
/// token is saved with no further click. Cancel or a failure shows why.
async function signInGh(redraw: () => void) {
  if (CRED.ghFlow) return;
  CRED.ghFlow = { code: "", url: "", copied: false };
  CRED.cliError = null;
  redraw();
  const onCode = new Channel<GhFlow>();
  onCode.onmessage = async ({ code, url }) => {
    if (!CRED.ghFlow) return;
    CRED.ghFlow = { code, url, copied: false };
    redraw();
    await copy(code);

    if (CRED.ghFlow?.code === code) {
      CRED.ghFlow.copied = true;
      redraw();
    }
  };

  try {
    await invoke("gh_sign_in", { onCode });
  } catch (e) {
    CRED.cliError = { key: "github", message: String(e) };
  }

  CRED.ghFlow = null;
  CRED.ghAdd = !!CRED.cliError;
  await loadCreds();
}

// Credentials render inside the Settings owner. Leaving drops what a pending save would write back.
let credsShown = false;
let credEditVersion = 0;
const credsEntered = () => { credsShown = true; };
const credsLeft = () => { credsShown = false; credEditVersion++; };
export function credentialsContent() {
  const machines = MACHINES.list;
  return <Mounted entered={credsEntered} left={credsLeft}><CredentialsView state={CRED} machines={machines} actions={credActions} /></Mounted>;
}
export function renderCreds() {
  if (credsShown) settingsChanged();
}
async function useLogin(busy: string, errorKey: string, act: () => Promise<unknown>) {
  if (CRED.cliBusy) return;
  CRED.cliBusy = busy; CRED.cliError = null; redrawCreds();
  try { await act(); } catch (error) { CRED.cliError = { key: errorKey, message: String(error) }; }
  CRED.cliBusy = ""; await loadCreds();
}
async function credentialCommand(command: string, args: Record<string, unknown>) {
  try { await invoke(command, args); } catch (error) { console.warn(error); }
  await loadCreds();
}
const credActions: CredentialActions = {
  edit(key) { credEditVersion++; CRED.edit = editFor(key, CRED.list); CRED.error = ""; redrawCreds(); },
  cancel() { credEditVersion++; CRED.edit = null; CRED.error = ""; redrawCreds(); },
  async save(url, secret, clear) {
    if (CRED.busy) return;
    if (CRED.edit?.kind === "forgejo" && !CRED.edit.id) CRED.edit.url = url;
    const draft = credentialDraft(CRED.edit, url, secret);
    if (draft.error) { CRED.error = draft.error; redrawCreds(); return; }
    const version = credEditVersion, kind = CRED.edit?.kind;
    CRED.busy = true; CRED.error = ""; redrawCreds();
    try {
      await invoke("save_credential", { credential: draft.credential });
      if (version === credEditVersion) { if (kind === "github") CRED.ghAdd = false; CRED.edit = null; }
    } catch (error) { if (version === credEditVersion) CRED.error = String(error); }
    CRED.busy = false;
    if (version === credEditVersion) clear();
    await loadCreds();
  },
  remove(id) { return credentialCommand("remove_credential", { id }); },
  useCli(key) { const host = cliHost(key); if (host) void useLogin(key, key, () => invoke("use_cli_login", { host })); },
  signIn() { void signInGh(redrawCreds); },
  cancelSignIn() { invoke("cancel_gh_sign_in").catch(console.warn); },
  addAccount(open) { CRED.ghAdd = open; CRED.cliError = null; redrawCreds(); },
  useAccount(login) { void useLogin(`gh:${login}`, "github", async () => { await invoke("use_gh_account", { login }); CRED.ghAdd = false; }); },
  async setOrganizations(id, enabled) {
    await invoke("set_github_orgs", { id, enabled });
    await loadCreds();
  },
  defaultAccount(id) { return credentialCommand("set_default_github_account", { id }); },
  open(url) { invoke("open_url", { url }).catch(console.warn); },
};

/// Settings, Agent accounts (`agentaccounts.ts` holds its logic).
const ACC: AgentAccountsState & {
  busy: string;
  codex: Record<string, CodexFlow>;
  poll: { stop: () => void; check: () => Promise<void> } | null;
} = { data: undefined, edit: null, busy: "", error: "", claudeFlow: false, claudeError: "", codex: {}, poll: null };

/// Redraws Agent accounts, unless a token is being typed there.
function redrawAgents() {
  if (setShown()) renderAgents();
}

/// Takes `data` as the accounts, with each machine's own sign-in as it last reported it.
function takeAccounts(data: AgentAccounts, machines: readonly Machine[]) {
  ACC.data = data;
  if (!data) return;

  data.claude_logins = new Map(machines.flatMap(m => {
    const login = m.env?.logins?.find(l => l.tool === "claude");
    return login ? [[m.id, login] as const] : [];
  }));
  data.agy_machines = machines.flatMap(m => {
    const login = m.env?.logins?.find(l => l.tool === "agy");
    return login ? [{ id: m.id, name: m.name, online: m.online, signed_in: login.signed_in }] : [];
  });
}

/// Reads the accounts, for the first draw and after a sign-in on a machine. Tokens saved or revoked here
/// come back as a push.
async function loadAgentAccounts() {
  try {
    const [data, machines] = await Promise.all([
      invoke<AgentAccounts>("agent_accounts"),
      ensureMachines().catch((): Machine[] => []),
    ]);
    takeAccounts(data, machines);
  } catch (e) {
    console.warn(e);
    ACC.data ??= null;
  }

  redrawAgents();
}

/// The accounts the push last gave, read when none came yet.
export function ensureAgentAccounts() {
  if (!ACC.data) void loadAgentAccounts();
}

// A machines change moves the sign-ins drawn beside the accounts, so it takes them again.
subscribeChanges([topic("accounts"), topic("machines")], { deliver: "each", receive: event => {
  const pushed = pushedView<AgentAccounts>(event.data, "agent_accounts");

  if (pushed && "error" in pushed) { console.warn("agent accounts:", pushed.error); return; }
  if (pushed) takeAccounts(pushed.value, MACHINES.list ?? []);
  else if (ACC.data) takeAccounts(ACC.data, MACHINES.list ?? []);
  else return;

  redrawAgents();
} }, { wait: AMBIENT_MS });

/// How a Codex sign-in stands (CodexStateView).
interface CodexState {
  state: "waiting" | "signed_in" | "failed" | "gone";
  message: string | null;
}

/// Sign-in tasks announce completion over the node stream, which is followed only while one
/// runs. Settings off screen hears nothing, so showing it again checks once.
function followCodex() {
  if (ACC.poll) return;
  /// Asks for the final state of the sign-ins of `only`, or of every machine that waits.
  const check = async (only?: string) => {
    const waiting = Object.entries(ACC.codex).filter(([id, f]) => f.task !== undefined && (only === undefined || id === only));

    if (!Object.values(ACC.codex).some(f => f.task !== undefined)) {
      ACC.poll?.stop();
      ACC.poll = null;
      return;
    }

    if (!waiting.length || !setShown()) return;

    // The machines are asked together: a slow one does not hold the others.
    const answers = await Promise.all(waiting.map(async ([id, f]): Promise<{ id: string; f: typeof f; st: CodexState } | { id: string; f: typeof f; error: string }> => {
      try {
        return { id, f, st: await invoke<CodexState>("codex_login_state", { machineId: id, task: f.task }) };
      } catch (e) {
        return { id, f, error: String(e) };
      }
    }));
    for (const answer of answers) {
      const { id, f } = answer;
      if (ACC.codex[id] !== f) continue;

      if ("error" in answer) {
        ACC.codex[id] = { error: answer.error };
      } else if (answer.st.state !== "waiting") {
        if (answer.st.state === "failed") ACC.codex[id] = { error: answer.st.message || "Codex could not sign in." };
        else delete ACC.codex[id];
      }
    }

    redrawAgents();
  };
  // The node's task list says while the sign-in runs; once it has ended or is gone, its state is asked once.
  const stop = subscribeEach(topic("processes"), event => {
    const f = ACC.codex[event.machine_id];
    if (f?.task !== undefined && codexTaskRunning(event.data, f.task) === false) return check(event.machine_id);
  }, { when: setShown });
  ACC.poll = { stop, check: () => check() };
  void check();
}

if (typeof document !== "undefined") onShownChange(shown => { if (shown) void ACC.poll?.check(); });

let agentsShown = false;
let agentEditVersion = 0;
const agentsEntered = () => { agentsShown = true; void ACC.poll?.check(); };
const agentsLeft = () => { agentsShown = false; agentEditVersion++; };
export function agentAccountsContent() {
  return <Mounted entered={agentsEntered} left={agentsLeft}><AgentAccountsView state={ACC} ago={ms => formatAgo(ms, "chat")} now={Date.now()} actions={agentActions} opens={nativeFiles()} /></Mounted>;
}
function renderAgents() {
  if (agentsShown) settingsChanged();
}

async function signOutMachine(tool: SignOutTool, machine: { id: string; name: string; online: boolean }): Promise<string | null> {
  if (!machine.online) return null;
  const k = `${tool}:${machine.id}`;
  if (ACC.signingOut?.[k]) return null;
  (ACC.signingOut ??= {})[k] = true;
  redrawAgents();
  try {
    const view = await invoke<SignInView>("machine_sign_in", { machineId: machine.id, tool, step: { step: "sign_out" } });
    if (view.state === "failed") return `${machine.name}: ${view.reason || `${tool} could not sign out.`}`;
    return null;
  } catch (error) {
    return `${machine.name}: ${reason(error)}`;
  } finally {
    delete ACC.signingOut?.[k];
    redrawAgents();
  }
}
const agentActions: AgentAccountActions = {
  add(agent) { agentEditVersion++; ACC.add = agent ? { agent, error: "" } : null; ACC.edit = null; renderAgents(); },
  async addSave(name, secret) {
    const add = ACC.add;
    if (ACC.busy || !add) return;
    const named = accountName(name), draft = tokenDraft(add.agent, secret);
    if (named.name === null || !draft.agent) { add.error = named.error ?? draft.error ?? ""; renderAgents(); return; }
    if (draft.agent === "codex" && draft.secret.startsWith("sk-")) { add.error = "A named Codex account takes a ChatGPT personal access token. An API key goes in Codex's own row above."; renderAgents(); return; }
    ACC.busy = "add"; add.error = ""; renderAgents();
    try { await invoke("save_agent_token", { agentSlug: draft.agent, name: named.name, secret: draft.secret }); if (ACC.add === add) ACC.add = null; }
    catch (error) { add.error = String(error); }
    ACC.busy = ""; redrawAgents();
  },
  async addSign(name) {
    const add = ACC.add;
    if (ACC.claudeFlow || !add) return;
    const named = accountName(name);
    if (named.name === null) { add.error = named.error; renderAgents(); return; }
    ACC.claudeFlow = true; add.error = ""; renderAgents();
    try {
      if (ACC.data?.native_profiles) await invoke("agent_profile", { agent: add.agent, name: named.name, logout: false });
      else await invoke("claude_sign_in", { name: named.name });
      forgetIdentity(add.agent, named.name);
      if (ACC.add === add) ACC.add = null;
      void readUsage(true);
    } catch (error) { add.error = String(error); }
    ACC.claudeFlow = false; redrawAgents();
  },
  async removeNamed(agent, name) {
    ACC.busy = `remove:${agent}/${name}`; renderAgents();
    ACC.namedError = null;
    try {
      if (ACC.data?.named.some(row => row.agent === agent && row.name === name && !row.token)) await invoke("agent_profile", { agent, name, logout: true });
      else await invoke("revoke_agent_token", { agentSlug: agent, name });
      forgetIdentity(agent, name);
      void readUsage(true);
    }
    catch (error) { ACC.namedError = { agent, text: String(error) }; }
    ACC.busy = ""; redrawAgents();
  },
  edit(agent) { agentEditVersion++; ACC.edit = agent; ACC.add = null; ACC.error = ""; renderAgents(); },
  cancel() { agentEditVersion++; ACC.edit = null; ACC.error = ""; renderAgents(); },
  async save(secret, clear) {
    if (ACC.busy) return;
    const draft = tokenDraft(ACC.edit, secret);
    if (!draft.agent) { ACC.error = draft.error; renderAgents(); return; }
    const version = agentEditVersion;
    ACC.busy = draft.agent; ACC.error = ""; renderAgents();
    try { await invoke("save_agent_token", { agentSlug: draft.agent, secret: draft.secret }); if (version === agentEditVersion) ACC.edit = null; }
    catch (error) { if (version === agentEditVersion) ACC.error = String(error); }
    ACC.busy = "";
    if (version === agentEditVersion) clear();
    redrawAgents();
  },
  async revoke(agent) {
    ACC.busy = `revoke:${agent}`; renderAgents();
    try { await invoke("revoke_agent_token", { agentSlug: agent }); }
    catch (error) { if (agent === "claude") ACC.claudeError = String(error); else ACC.error = String(error); }
    ACC.busy = ""; redrawAgents();
  },
  async claudeSign() {
    if (ACC.claudeFlow) return;
    agentEditVersion++; ACC.claudeFlow = true; ACC.claudeError = ""; ACC.edit = null; ACC.add = null; renderAgents();
    try { await invoke("claude_sign_in"); } catch (error) { ACC.claudeError = String(error); }
    ACC.claudeFlow = false; redrawAgents();
  },
  claudeCancel() { invoke("cancel_claude_sign_in").catch(console.warn); },
  machineSign(tool, machine) {
    if (!machine.online) return;

    openSignIn(machine, tool);
  },
  async machineSignOut(tool, machine) {
    if (ACC.signOutError) delete ACC.signOutError[tool];
    const error = await signOutMachine(tool, machine);
    if (error) {
      (ACC.signOutError ??= {})[tool] = error;
      redrawAgents();
    }
  },
  async machineSignOutAll(tool, machines) {
    if (ACC.signOutError) delete ACC.signOutError[tool];
    const errors = (await Promise.all(machines.map(m => signOutMachine(tool, m)))).filter((e): e is string => !!e);
    if (errors.length) {
      (ACC.signOutError ??= {})[tool] = errors.join(" · ");
      redrawAgents();
    }
  },
  async codexSign(id) {
    if (ACC.codex[id]?.starting || ACC.codex[id]?.task !== undefined) return;
    ACC.codex[id] = { starting: true }; redrawAgents();
    try {
      const flow = await invoke<CodexLogin>("codex_login_start", { machineId: id });
      ACC.codex[id] = { ...flow, copied: false }; redrawAgents(); followCodex();
      await copy(flow.code);
      const now = ACC.codex[id];
      if (now?.task === flow.task) { now.copied = true; invoke("open_url", { url: flow.url }).catch(console.warn); }
    } catch (error) { ACC.codex[id] = { error: String(error) }; }
    redrawAgents();
  },
  async codexCancel(id) {
    const flow = ACC.codex[id];
    if (flow?.task !== undefined) await invoke("codex_login_cancel", { machineId: id, task: flow.task }).catch(console.warn);
    delete ACC.codex[id]; redrawAgents();
  },
  open(url) { invoke("open_url", { url }).catch(console.warn); },
};
