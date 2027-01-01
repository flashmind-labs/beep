import { Segmented } from "../../ui/aria-kit.tsx";
import { copy } from "../../ui/clipboard.ts";
import { getItem, removeItem, setItem } from "../../ui/storage.ts";
import { Button, IconButton, CopyButton, NO_AUTO, SkeletonRows, Spinner } from "../../ui/kit.tsx";
import { invoke } from "../../ui/tauri.ts";
import { useProfileIdentity } from "../../stores/settings/profile-identity.ts";
import { useLayoutEffect, useRef, useState } from "react";
import type { MouseEvent as ReactMouseEvent, ReactNode } from "react";
import { HarnessIcon, Icon } from "../../ui/icons.tsx";
import { openMenu, type MenuItem } from "../../ui/menu.tsx";
import { onPhone } from "../../ui/platform.ts";
import type { NamedAccount, AccountAgent, AgentAccounts, AgentAccountsState, SignOutTool } from "../../stores/settings/agentaccounts.ts";

type Machine = AgentAccounts["machines"][number];
type MachineRef = { id: string; name: string; online: boolean };
type DotTone = "ok" | "warn" | "off";
type Actions = { add: (agent: AccountAgent | null) => void; addSave: (name: string, secret: string) => void; addSign: (name: string) => void; removeNamed: (agent: AccountAgent, name: string) => void; edit: (agent: "claude" | "codex") => void; cancel: () => void; save: (secret: string, clear: () => void) => void; revoke: (agent: "claude" | "codex") => void; claudeSign: () => void; claudeCancel: () => void; machineSign: (tool: "claude" | "agy", machine: MachineRef) => void; machineSignOut: (tool: SignOutTool, machine: MachineRef) => void; machineSignOutAll: (tool: SignOutTool, machines: readonly MachineRef[]) => void; codexSign: (id: string) => void; codexCancel: (id: string) => void; open: (url: string) => void };
function Row({ name, tone, onMenu, children }: { name: string; tone: DotTone; onMenu?: (event: ReactMouseEvent) => void; children: ReactNode }) {
  return <div className={`dline dsm dpy${onMenu ? " dsigned" : ""}`} onClick={onMenu} onContextMenu={onMenu}><span className={`ddot ${tone}`} /><span>{name}</span><span className="dacts dmut">{children}</span></div>;
}
function signOutMenu(event: ReactMouseEvent, tool: SignOutTool, machine: MachineRef, signedOnline: readonly MachineRef[], state: AgentAccountsState, actions: Actions) {
  const busy = !!state.signingOut?.[`${tool}:${machine.id}`];
  const anyBusy = signedOnline.some(m => !!state.signingOut?.[`${tool}:${m.id}`]);
  const items: MenuItem[] = [{ label: "Sign out", warn: true, disabled: busy, on: () => actions.machineSignOut(tool, machine) }];
  if (signedOnline.length > 1) {
    items.push({ kind: "separator" }, { label: `Sign out on all ${signedOnline.length} machines`, warn: true, disabled: anyBusy, on: () => actions.machineSignOutAll(tool, signedOnline) });
  }
  openMenu(event.nativeEvent, machine.name, items);
}
function SignOutButton({ tool, machine, state, actions }: { tool: SignOutTool; machine: MachineRef; state: AgentAccountsState; actions: Actions }) {
  const busy = !!state.signingOut?.[`${tool}:${machine.id}`];
  return <Button look="quiet" danger small disabled={busy} onClick={e => { e.stopPropagation(); actions.machineSignOut(tool, machine); }}>{busy ? "Signing out…" : "Sign out"}</Button>;
}
function SignOutAllButton({ tool, machines, state, actions }: { tool: SignOutTool; machines: readonly MachineRef[]; state: AgentAccountsState; actions: Actions }) {
  if (machines.length < 2) return null;
  const busy = machines.some(m => !!state.signingOut?.[`${tool}:${m.id}`]);
  return <Button look="quiet" danger small disabled={busy} onClick={() => actions.machineSignOutAll(tool, machines)}>{busy ? "Signing out…" : "Sign out all"}</Button>;
}
function Form({ state, agent, actions }: { state: AgentAccountsState; agent: "claude" | "codex"; actions: Actions }) {
  const input = useRef<HTMLInputElement>(null), clear = () => { if (input.current) input.current.value = ""; };
  useLayoutEffect(() => { input.current?.focus(); }, []);
  return <div className="dgrid8 dmt6"><div className="dline"><input ref={input} id="agSecret" type="password" {...NO_AUTO} placeholder={agent === "claude" ? "Token from claude setup-token" : "OpenAI API key"} aria-label={agent === "claude" ? "Claude Code token" : "Codex API key"} className="dsecret" onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); actions.save(e.currentTarget.value, clear); } }} /><Button look="primary" id="agSave" disabled={!!state.busy} onClick={() => actions.save(input.current?.value ?? "", clear)}>{state.busy === agent ? "Saving…" : "Save"}</Button><Button look="quiet" id="agCancel" onClick={actions.cancel}>Cancel</Button></div><span className="dsub">{agent === "claude" ? <>Run <code>claude setup-token</code> in Terminal and paste the token it prints.</> : "An OpenAI API key. Codex uses it on every machine instead of signing in."}</span><span className="derr" id="agErr">{state.error || ""}</span></div>;
}
type BillingKind = "renews" | "expires" | "cancels" | "downgrades";
const billingLabels = { renews: "Renews", expires: "Expires", cancels: "Cancels", downgrades: "Downgrades" };
function billingKind(value: string | null): BillingKind {
  return value === "expires" || value === "cancels" || value === "downgrades" ? value : "renews";
}
const providers = { claude: "Claude Code", codex: "Codex", agy: "Antigravity" };

function ProfileRow({ agent, account, actions, state }: { agent: AccountAgent; account: NamedAccount | null; actions: Actions; state: AgentAccountsState }) {
  const name = account?.name ?? null;
  const { info, key, plan } = useProfileIdentity(agent, name, state.data);
  const [editing, edit] = useState<BillingKind | null>(null);
  const email = info?.email;
  const title = email || name || (info === undefined ? "Checking account…" : "No email available");
  const alias = name === null ? "Default" : name.toLowerCase() === email?.toLowerCase() ? "" : name;
  const until = agent === "codex" ? info?.activeUntil : "";
  const login = agent === "claude" && info?.loginExpires ? new Date(info.loginExpires) : null;
  const date = info?.expires || getItem(key + ".date");
  const kind = info?.expires ? "expires" : billingKind(getItem(key + ".kind"));
  const checkedAt = Number(getItem(key + ".checked"));
  const checked = !info?.expires && !until && checkedAt > 0 && Number.isFinite(checkedAt) ? new Date(checkedAt) : null;
  const when = until ? new Date(until) : date ? new Date(date + "T12:00:00") : null;
  const dateLabel = when && Number.isFinite(when.valueOf()) ? when.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" }) : null;
  const past = when && when.valueOf() < new Date().setHours(0, 0, 0, 0);
  const prefix = until ? "Active until" : past ? "Recheck" : billingLabels[kind];
  const hint = checked ? "Checked manually on " + checked.toLocaleDateString() + (date ? ". Recheck with the provider for changes." : ". No current billing date reported.")
    : until ? "Current period from the saved Codex sign-in. Renewal status unknown."
    : info?.expires ? "Reported by the CLI" : date ? "Entered manually" : "The CLI did not report a billing date.";
  const loginHint = login && Number.isFinite(login.valueOf()) ? " · Login expires " + login.toLocaleDateString() : "";
  const signOut = account?.token ? "Remove" : "Sign out";
  const menu = (event: ReactMouseEvent) => {
    const items: MenuItem[] = until && plan ? [] : [{ label: "Edit subscription details", disabled: info === undefined, on: () => edit(kind) }];
    if (agent === "claude") items.push({ label: "Open Claude billing in browser", on: () => { void invoke("open_url", { url: "https://claude.ai/settings/billing" }).catch(console.warn); } });
    if (agent === "agy") items.push({ label: "Open Google subscriptions", on: () => { void invoke("open_url", { url: "https://myaccount.google.com/subscriptions" }).catch(console.warn); } });
    if (email) items.push({ label: "Copy email", on: () => { void copy(email); } });
    if (name) items.push({ kind: "separator" }, { label: signOut, warn: true, disabled: !!state.busy, on: () => actions.removeNamed(agent, name) });
    openMenu(event.nativeEvent, title, items);
  };
  return <div className="profile-entry">
    <div className="profile-line">
      <span className="profile-who"><span className="acct" title={title}>{title}</span>{alias && alias !== title && <span className="profile-alias" title={alias}>{alias}</span>}</span>
      <span className="profile-plan" title={info?.plan ? "Reported by the CLI" : plan ? "Entered manually" : "Plan unavailable"}>{plan || "—"}</span>
      <span className="profile-date" data-ending={!!date && !past && kind !== "renews"} title={hint + loginHint}>
        {dateLabel ? `${prefix} ${dateLabel}` : info === undefined ? "Checking…" : checked ? "No date listed" : "Date unavailable"}
        {checked && <small>Checked {checked.toLocaleDateString(undefined, { month: "short", day: "numeric" })}</small>}
      </span>
      <IconButton icon="more" label={`Options for ${title}`} look="quiet" small aria-haspopup="menu" onClick={menu} />
    </div>
    {editing && <form className="profile-edit" onSubmit={event => {
      event.preventDefault();
      const fields = new FormData(event.currentTarget);
      for (const field of ["plan", "date", "kind"]) {
        const value = fields.get(field);
        if (typeof value !== "string") continue;
        if (value.trim()) setItem(key + "." + field, value.trim());
        else removeItem(key + "." + field);
      }
      if (!info?.expires) setItem(key + ".checked", String(Date.now()));
      edit(null);
    }}>
      <span className="dsub">Save a billing date on this Mac. Check the provider again if your plan changes.</span>
      <div className="dline wrap">
        <input className="dname" name="plan" aria-label="Subscription plan" placeholder="Plan" maxLength={40} defaultValue={plan ?? ""} disabled={!!info?.plan} />
        <input type="hidden" name="kind" value={editing} />
        {!info?.expires && <Segmented<BillingKind> label="Billing date type" options={[
          {id:"renews", label:"Renews"}, {id:"expires", label:"Expires"},
          {id:"cancels", label:"Cancels"}, {id:"downgrades", label:"Downgrades"},
        ]} value={editing} onChange={edit} />}
        <input className="dname" name="date" aria-label="Billing date" type="date" defaultValue={date ?? ""} disabled={!!info?.expires} />
        <span className="dacts"><Button small look="quiet" onClick={() => edit(null)}>Cancel</Button><Button small look="primary" type="submit">Save</Button></span>
      </div>
    </form>}
  </div>;
}

function MacAccounts({ data, state, actions }: { data: AgentAccounts; state: AgentAccountsState; actions: Actions }) {
  return <div className="mac-accounts">
    {(["claude", "codex", "agy"] as const).map(agent => {
      const add = state.add?.agent === agent ? state.add : null;
      return <section key={agent} className="dbox profile-group">
        <div className="dline profile-heading"><HarnessIcon agent={agent} /><b className="dtitle">{providers[agent]}</b>
          {!add && <span className="dacts"><Button small look="quiet" disabled={state.claudeFlow} onClick={() => actions.add(agent)}><Icon name="plus" size={12} />Add account</Button></span>}
        </div>
        <ProfileRow agent={agent} account={null} state={state} actions={actions} />
        {data.named.filter(row => row.agent === agent).map(row => <ProfileRow key={row.name} agent={agent} account={row} state={state} actions={actions} />)}
        {state.namedError?.agent === agent && <div className="derr">{state.namedError.text}</div>}
        {add && <AddAccount key={agent} state={state} agent={agent} error={add.error} actions={actions} opens />}
      </section>;
    })}
  </div>;
}

/// The agent's named accounts, inside its card: one row each and the add form.
function NamedAccounts({ agent, state, data, ago, actions, opens }: { agent: AccountAgent; state: AgentAccountsState; data: AgentAccounts; ago: (ms: number) => string; actions: Actions; opens: boolean }) {
  const named = data.named.filter(account => account.agent === agent), add = state.add?.agent === agent ? state.add : null;
  const addButton = !add && <span className="dacts"><Button look="quiet" small onClick={() => actions.add(agent)}><Icon name="plus" size={12} />Add account</Button></span>;
  return <div className="daccounts">
    <div className={named.length ? "dline" : "dline daccounts-empty"}>
      {named.length > 0 && <span className="dfine">Other accounts</span>}
      {addButton}
    </div>
    {named.map(account => <div className="dline dsm dpy dnamed" key={account.name}>
      <span>{account.name}</span>

      <span className="dacts dmut">{account.token ? <><code>…{account.token.last4}</code> · added {ago(account.token.created_at)}</> : "On this Mac"}
        <Button look="quiet" danger small disabled={state.busy === `remove:${agent}/${account.name}`} onClick={() => actions.removeNamed(agent, account.name)}>{account.token ? "Remove" : "Sign out"}</Button>
      </span>
    </div>)}
    {state.namedError?.agent === agent && <div className="derr dmt6">{state.namedError.text}</div>}
    {add && <AddAccount state={state} agent={agent} error={add.error} actions={actions} opens={opens} />}
  </div>;
}
/// Native profiles use browser sign-in. Token accounts remain available for sharing.
function AddAccount({ state, agent, error, actions, opens }: { state: AgentAccountsState; agent: AccountAgent; error: string; actions: Actions; opens: boolean }) {
  const name = useRef<HTMLInputElement>(null), secret = useRef<HTMLInputElement>(null), signs = (agent !== "codex" || state.data?.native_profiles) && !onPhone() && opens;
  const [paste, setPaste] = useState(!signs);
  const save = () => actions.addSave(name.current?.value ?? "", secret.current?.value ?? "");
  const cancel = () => { if (state.claudeFlow) actions.claudeCancel(); actions.add(null); };
  const busy = !!state.busy || !!state.claudeFlow;
  useLayoutEffect(() => { name.current?.focus(); }, []);
  return <div className="dgrid8 dmt6">
    <div className="dline"><input ref={name} id="agName" type="text" {...NO_AUTO} placeholder="Name, such as Work" aria-label="Account name" className="dname" disabled={state.claudeFlow} onKeyDown={e => { if (e.key === "Enter" && !paste) { e.preventDefault(); actions.addSign(e.currentTarget.value); } }} />
      {paste && <input ref={secret} id="agNamedSecret" type="password" {...NO_AUTO} placeholder={agent === "claude" ? "Token from claude setup-token" : "ChatGPT personal access token"} aria-label={agent === "claude" ? "Claude Code token" : "Codex access token"} className="dsecret" disabled={state.claudeFlow} onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); save(); } }} />}
      {paste ? <Button look="primary" id="agNamedSave" disabled={busy} onClick={save}>{state.busy === "add" ? "Saving…" : "Save"}</Button>
        : <Button look="primary" id="agNamedSign" disabled={busy} onClick={() => actions.addSign(name.current?.value ?? "")}>Sign in</Button>}
      {agent !== "agy" && signs && !paste && <Button look="quiet" id="agNamedPaste" disabled={busy} onClick={() => setPaste(true)}>Paste a token instead</Button>}
      <Button look="quiet" onClick={cancel}>Cancel</Button></div>
    {state.claudeFlow ? <div className="dfine dline"><Spinner />Approve in your browser, signed in to the account this name is for.</div>
      : <span className="dsub">{agent === "agy" ? "Sign in through your browser. Beep stores the login in Keychain and uses a temporary RAM disk while the CLI runs." : !paste ? "Signs in through your browser. Use the account this name is for." : agent === "claude" ? <>Run <code>claude setup-token</code> while signed in to that account and paste what it prints.</> : "A ChatGPT personal access token for that subscription."}</span>}
    <span className="derr" id="agNamedErr">{error}</span></div>;
}
/// "Signed in on 1 of 3 machines", under an agent's name on a desktop.
function SignedOn({ machines, signed }: { machines: readonly Machine[]; signed(m: Machine): boolean }) {
  if (onPhone() || !machines.length) return null;
  return <span className="dsub">Signed in on {machines.filter(signed).length} of {machines.length} {machines.length === 1 ? "machine" : "machines"}</span>;
}
function ownLogin(data: AgentAccounts, m: Machine) { const login = data.claude_logins?.get(m.id); return !login ? "not checked" : !login.signed_in ? "not signed in" : login.account ? `signed in as ${login.account}` : "signed in"; }
function usedOn(m: Machine) { if (!m.online) return "offline · gets it when back"; return !m.claude_sessions ? "idle" : m.claude_sessions === 1 ? "1 session now" : `${m.claude_sessions} sessions now`; }
function timeLeft(expires: number, now: number) { const s = Math.floor((expires - now) / 1000); return s > 0 ? `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")} left` : "expired"; }
/// `opens` says that the browser `claude setup-token` opens is one the user sees.
export function AgentAccountsView({ state, ago, now, actions, opens = true }: { state: AgentAccountsState; ago: (ms: number) => string; now: number; actions: Actions; opens?: boolean }) {
  const data = state.data;
  if (data === null) return <div className="dmuted">Could not load your agent accounts.</div>;
  if (!data) return <SkeletonRows widths={[78, 56]} />;
  // `claude setup-token` opens a browser where it runs: a phone, and a browser elsewhere, paste its token.
  const pasted = onPhone() || !opens, flow = state.claudeFlow && !state.add, claude = data.claude, claudeMachines = data.machines.filter(m => m.claude), key = data.codex_key, codexMachines = data.machines.filter(m => m.codex);
  const claudeSignedOnline = claudeMachines.filter(m => m.online && !!data.claude_logins?.get(m.id)?.signed_in);
  const codexSignedOnline = codexMachines.filter(m => m.online && m.codex_signed_in === true);
  const agySignedOnline = (data.agy_machines ?? []).filter(m => m.online && m.signed_in);
  const mac = !!data.native_profiles && opens && !onPhone();
  const machines = <><div className="dbox">
    <div className="dline"><HarnessIcon agent="claude" /><span className="dstack"><b className="dtitle">Claude Code</b>{!flow && claude && !claude.unreadable ? <span className="dsub">signed in {ago(claude.created_at)} · <code>…{claude.last4}</code></span> : <SignedOn machines={claudeMachines} signed={m => !!data.claude_logins?.get(m.id)?.signed_in} />}</span>
      {flow ? <span className="dpush"><Button look="quiet" small onClick={e => { e.currentTarget.disabled = true; actions.claudeCancel(); }}>Cancel</Button></span> : claude && !claude.unreadable ? <span className="dacts">{!pasted && <Button disabled={state.claudeFlow} onClick={actions.claudeSign}>Replace</Button>}<Button danger disabled={state.busy === "revoke:claude"} onClick={() => actions.revoke("claude")}>Revoke</Button></span> : <span className="dacts"><SignOutAllButton tool="claude" machines={claudeSignedOnline} state={state} actions={actions} />{state.edit !== "claude" && <Button look={pasted ? "secondary" : "quiet"} onClick={() => actions.edit("claude")}>Paste a token</Button>}{!pasted && <Button look={claudeMachines.length ? "secondary" : "primary"} disabled={state.claudeFlow} onClick={actions.claudeSign}>{claudeMachines.length ? "Sign in for all" : "Sign in"}</Button>}</span>}</div>
    {flow ? <div className="dfine dline dmt6"><Spinner />Approve in your browser. Beep saves the token once you do.</div> : <>
      {!(claude && !claude.unreadable) && <>{claudeMachines.length > 0 && <div className="dmt6">{claudeMachines.map(m => { const signed = !!data.claude_logins?.get(m.id)?.signed_in, canSignOut = m.online && signed; return <Row key={m.id} name={m.name} tone={!m.online ? "off" : signed ? "ok" : "warn"} onMenu={canSignOut ? e => signOutMenu(e, "claude", m, claudeSignedOnline, state, actions) : undefined}>{ownLogin(data, m)}{m.online && !signed && <Button small onClick={() => actions.machineSign("claude", m)}>Sign in</Button>}{canSignOut && <SignOutButton tool="claude" machine={m} state={state} actions={actions} />}</Row>; })}</div>}<div className="dfine dmt6">{claude?.unreadable ? "Beep can no longer read the saved token. Sign in again." : pasted ? "Paste a token from claude setup-token to give every machine one token. Beep keeps it encrypted." : "Sign in for all to give every machine one token. Beep keeps it encrypted and never writes it to their disks."}</div></>}
      {state.edit === "claude" && <Form state={state} agent="claude" actions={actions} />}{state.claudeError && <div className="derr dmt6">{state.claudeError}</div>}{state.signOutError?.claude && <div className="derr dmt6">{state.signOutError.claude}</div>}
      {claude && !claude.unreadable && <><div className="dfine dmt6">Used on</div>{claudeMachines.length ? claudeMachines.map(m => <Row key={m.id} name={m.name} tone={m.online ? "ok" : "off"}>{usedOn(m)}</Row>) : <div className="dfine dpy">No machine has Claude Code yet.</div>}{state.edit !== "claude" && <Button look="quiet" small onClick={() => actions.edit("claude")}>Paste a token instead</Button>}</>}
    </>}
    {!mac && <NamedAccounts agent="claude" state={state} data={data} ago={ago} actions={actions} opens={opens} />}
  </div><div className="dbox"><div className="dline"><HarnessIcon agent="codex" /><span className="dstack"><b className="dtitle">Codex</b>{key && <span className="dsub">{!key.unreadable ? <>API key <code>…{key.last4}</code> on every machine · added {ago(key.created_at)}</> : "Beep can no longer read the saved API key"}</span>}</span><span className="dacts"><SignOutAllButton tool="codex" machines={codexSignedOnline} state={state} actions={actions} />{state.edit !== "codex" && (key ? <><Button small onClick={() => actions.edit("codex")}>Replace key</Button><Button look="quiet" danger small disabled={state.busy === "revoke:codex"} onClick={() => actions.revoke("codex")}>Remove key</Button></> : <Button onClick={() => actions.edit("codex")}>Use an API key</Button>)}</span></div>
    {state.edit === "codex" && <Form state={state} agent="codex" actions={actions} />}
    <div className="dmt6">{codexMachines.length ? codexMachines.map(m => { const flow = state.codex?.[m.id]; if (flow?.code) return <div className="dflow" key={m.id}><span>{m.name}: open <b>{flow.url.replace(/^https:\/\//, "")}</b> and enter</span><span className="dflowcode">{flow.code}</span><span className="dmuted"><Spinner />Waiting for you to approve · {timeLeft(flow.expires_at, now)}<span className="dacts"><CopyButton small text={flow.code} label={flow.copied ? "Copied" : "Copy code"} /><Button look="quiet" small onClick={() => actions.open(flow.url)}>Open page</Button><Button look="quiet" small onClick={e => { e.currentTarget.disabled = true; actions.codexCancel(m.id); }}>Cancel</Button></span></span></div>; const signed = !!m.codex_signed_in || !!(key && !key.unreadable), canSignOut = m.online && m.codex_signed_in === true; return <div key={m.id}><Row name={m.name} tone={!m.online ? "off" : signed ? "ok" : "warn"} onMenu={canSignOut ? e => signOutMenu(e, "codex", m, codexSignedOnline, state, actions) : undefined}>{!m.online ? "offline" : flow?.starting ? <><Spinner />starting sign-in</> : m.codex_signed_in ? <>signed in<SignOutButton tool="codex" machine={m} state={state} actions={actions} /></> : <>{m.codex_signed_in !== false && <span>not checked</span>}<Button small onClick={() => actions.codexSign(m.id)}>Sign in</Button></>}</Row>{flow?.error && <div className="derr dind">{flow.error}</div>}</div>; }) : <div className="dfine dpy">No machine has Codex yet.</div>}</div>
    {state.signOutError?.codex && <div className="derr dmt6">{state.signOutError.codex}</div>}
    {!mac && <NamedAccounts agent="codex" state={state} data={data} ago={ago} actions={actions} opens={opens} />}
  </div>{(!!data.agy_machines?.length || data.native_profiles) && <div className="dbox"><div className="dline"><HarnessIcon agent="agy" /><span className="dstack"><b className="dtitle">Antigravity</b>{!onPhone() && <span className="dsub">Signed in on {(data.agy_machines ?? []).filter(m => m.signed_in).length} of {(data.agy_machines ?? []).length} {(data.agy_machines ?? []).length === 1 ? "machine" : "machines"}</span>}</span>{agySignedOnline.length > 1 && <span className="dacts"><SignOutAllButton tool="agy" machines={agySignedOnline} state={state} actions={actions} /></span>}</div>
    <div className="dmt6">{(data.agy_machines ?? []).map(m => { const canSignOut = m.online && m.signed_in; return <Row key={m.id} name={m.name} tone={!m.online ? "off" : m.signed_in ? "ok" : "warn"} onMenu={canSignOut ? e => signOutMenu(e, "agy", m, agySignedOnline, state, actions) : undefined}>{m.signed_in ? "signed in" : "not signed in"}{m.online && !m.signed_in && <Button small onClick={() => actions.machineSign("agy", m)}>Sign in</Button>}{canSignOut && <SignOutButton tool="agy" machine={m} state={state} actions={actions} />}</Row>; })}</div>
    {state.signOutError?.agy && <div className="derr dmt6">{state.signOutError.agy}</div>}
  </div>}</>;
  if (!mac) return machines;
  return <><MacAccounts data={data} state={state} actions={actions} />
    <details className="profile-machines"><summary>Machine access and shared tokens</summary>{machines}</details></>;
}
export type AgentAccountActions = Actions;
