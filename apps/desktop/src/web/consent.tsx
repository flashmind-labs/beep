// What `/authorize` shows the logged in owner: who asks to connect, and the choice. It is part
// of the login page, so it loads none of the app.
import { type FormEvent, useEffect, useState } from "react";
import { answerAssistant, readAsked, type Access, type Asked } from "./login-api.ts";

export function Field(props: { label: string; name: string; type?: string; autoComplete: string; minLength?: number }) {
  return (
    <label>
      {props.label}
      <input name={props.name} type={props.type ?? "text"} autoComplete={props.autoComplete} minLength={props.minLength}
        inputMode={props.autoComplete === "one-time-code" ? "numeric" : undefined} required autoCapitalize="none" spellCheck={false} />
    </label>
  );
}

const PERMISSIONS: readonly { access: Access; title: string; says: string }[] = [
  { access: "read", title: "Read", says: "It can see your files, git history, transcripts, logs, pull requests, issues and CI logs, which can hold secrets." },
  { access: "control", title: "Control", says: "The same as your login: it runs commands on every machine, this server included." },
];

/// The fields of an answer that are the owner's: a link cannot give them.
const OWN = ["allow", "access", "password", "code"];
const query = () => Object.fromEntries([...new URLSearchParams(location.search)].filter(([name]) => !OWN.includes(name)));

/// `check` reads the login again, after the server said it may have ended.
export function Consent({ check }: { check(): void }) {
  const [parameters] = useState(query);
  const [asked, setAsked] = useState<Asked | null>(null);
  const [access, setAccess] = useState<Access>("read");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    void readAsked(parameters).then(reply => {
      if (reply.kind === "done") return setAsked(reply.value);
      setError(reply.error);
      if (reply.status === 401) check();
    });
  }, []);

  const answer = async (allow: boolean, secrets: Record<string, string>) => {
    setBusy(true);
    setError("");
    const reply = await answerAssistant({ ...parameters, ...secrets, allow, access: allow ? access : "read" });
    if (reply.kind === "done") return location.assign(reply.value);
    setBusy(false);
    setError(reply.error);
    if (reply.status === 401) check();
  };

  const allow = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const fields = new FormData(event.currentTarget);
    const secrets = ["password", "code"].flatMap(name => {
      const value = fields.get(name);
      return typeof value === "string" ? [[name, value]] : [];
    });
    void answer(true, Object.fromEntries(secrets));
  };

  if (!asked) return <main><h1>Connect an assistant</h1>{error && <p className="error" role="alert">{error}</p>}</main>;

  return (
    <main>
      <h1>Connect an assistant</h1>
      <p className="client" title={asked.name}><bdi>{asked.name}</bdi></p>
      <p className="returns">It returns to <b><bdi>{asked.returnsTo}</bdi></b></p>
      {asked.local && <p className="warning">This address is on your own computer. Allow it only if you started this yourself.</p>}
      <form onSubmit={allow}>
        <fieldset>
          <legend>Permission (it asks for {PERMISSIONS.find(p => p.access === asked.access)?.title})</legend>
          {PERMISSIONS.map(permission => (
            <label className="choice" key={permission.access}>
              <input type="radio" name="access" checked={access === permission.access} onChange={() => setAccess(permission.access)} />
              <span><b>{permission.title}</b><small>{permission.says}</small></span>
            </label>
          ))}
        </fieldset>
        {access === "control" && <Field label="Password" name="password" type="password" autoComplete="current-password" />}
        {access === "control" && asked.code && <>
          <Field label="Code from the authenticator app" name="code" autoComplete="one-time-code" />
          <p>Use a new code, not the one you logged in with.</p>
        </>}
        {error && <p className="error" role="alert">{error}</p>}
        <button type="submit" disabled={busy}>Allow</button>
        <button type="button" className="secondary" disabled={busy} onClick={() => void answer(false, {})}>Deny</button>
      </form>
    </main>
  );
}
