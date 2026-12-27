// The login page of `beep-web`: set the password with the code from the server's log, then
// log in, and out. It loads none of the app.
import { type FormEvent, type ReactNode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";

interface State {
  setup: boolean;
  code: boolean;
  loggedIn: boolean;
}

interface Enrollment {
  uri: string;
  svg: string;
}

type Answer = { kind: "done" } | { kind: "enroll"; enrollment: Enrollment } | { kind: "error"; error: string };

async function post(path: string, body: Record<string, string>): Promise<Answer> {
  try {
    const response = await fetch(path, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    const answer = response.status === 204 ? {} : await response.json() as { error?: string; uri?: string; svg?: string };
    if (!response.ok) return { kind: "error", error: answer.error ?? "Something went wrong." };
    if (answer.uri && answer.svg) return { kind: "enroll", enrollment: { uri: answer.uri, svg: answer.svg } };
    return { kind: "done" };
  } catch {
    return { kind: "error", error: "No answer from the server. Try again." };
  }
}

function Field(props: { label: string; name: string; type?: string; autoComplete: string; minLength?: number }) {
  return (
    <label>
      {props.label}
      <input name={props.name} type={props.type ?? "text"} autoComplete={props.autoComplete} minLength={props.minLength}
        inputMode={props.autoComplete === "one-time-code" ? "numeric" : undefined} required autoCapitalize="none" spellCheck={false} />
    </label>
  );
}

function Form(props: { action: string; error: string; busy: boolean; submit(fields: Record<string, string>): void; children: ReactNode }) {
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    props.submit(Object.fromEntries([...new FormData(event.currentTarget)].map(([name, value]) => [name, String(value)])));
  };

  return (
    <form onSubmit={submit}>
      {props.children}
      {props.error && <p className="error" role="alert">{props.error}</p>}
      <button type="submit" disabled={props.busy}>{props.action}</button>
    </form>
  );
}

function Login() {
  const [state, setState] = useState<State | null>(null);
  const [enrollment, setEnrollment] = useState<Enrollment | null>(null);
  const [given, setGiven] = useState<Record<string, string>>({});
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  const read = () => fetch("/api/login")
    .then(response => response.json() as Promise<State>)
    .then(setState, () => setError("No answer from the server. Reload the page."));
  useEffect(() => { void read(); }, []);

  const send = async (path: string, body: Record<string, string>) => {
    setBusy(true);
    setError("");
    const answer = await post(path, body);
    setBusy(false);
    if (answer.kind === "error") setError(answer.error);
    else if (answer.kind === "enroll") {
      setGiven(body);
      setEnrollment(answer.enrollment);
    } else if (path === "/api/logout") await read();
    else location.assign("/");
  };

  if (!state) return <main><h1>Beep</h1>{error && <p className="error" role="alert">{error}</p>}</main>;

  if (state.loggedIn) {
    return (
      <main>
        <h1>Beep</h1>
        <p>You are logged in.</p>
        <a href="/">Open Beep</a>
        <Form action="Log out" error={error} busy={busy} submit={() => void send("/api/logout", {})}>{null}</Form>
      </main>
    );
  }

  if (enrollment) {
    return (
      <main>
        <h1>Add the authenticator</h1>
        <p>Scan this code with an authenticator app. Then enter the code the app shows.</p>
        <img src={`data:image/svg+xml,${encodeURIComponent(enrollment.svg)}`} alt="QR code for the authenticator app" />
        <p className="uri">{enrollment.uri}</p>
        <Form key="totp" action="Finish" error={error} busy={busy} submit={fields => void send("/api/setup", { ...given, ...fields })}>
          <Field label="Code from the app" name="totp" autoComplete="one-time-code" />
        </Form>
      </main>
    );
  }

  if (state.setup) {
    return (
      <main>
        <h1>Set up Beep</h1>
        <p>The setup code is in the log of the server.</p>
        <Form key="setup" action="Set password" error={error} busy={busy} submit={fields => void send("/api/setup", fields)}>
          <Field label="Setup code" name="code" autoComplete="off" />
          <Field label="New password (12 characters or more)" name="password" type="password" autoComplete="new-password" minLength={12} />
        </Form>
      </main>
    );
  }

  return (
    <main>
      <h1>Log in to Beep</h1>
      <Form key="login" action="Log in" error={error} busy={busy} submit={fields => void send("/api/login", fields)}>
        <Field label="Password" name="password" type="password" autoComplete="current-password" />
        {state.code && <Field label="Code from the authenticator app" name="code" autoComplete="one-time-code" />}
      </Form>
    </main>
  );
}

const root = document.getElementById("login");
if (root) createRoot(root).render(<Login />);
