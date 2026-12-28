// The login page of `beep-web`: set the password with the code from the server's log, then
// log in, and out. On `/authorize` it then asks about an assistant. It loads none of the app.
import { type FormEvent, type ReactNode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { Consent, Field } from "./consent.tsx";
import { clear } from "./kept.ts";
import { post, readState, type Enrollment, type State } from "./login-api.ts";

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

/// The app, on what the address asked of it: a click on a notification with an ended login
/// comes here with that. Nothing else of the address goes on, and the app checks it.
const app = () => `/${location.hash.startsWith("#open=") ? location.hash : ""}`;

// The server serves this page at `/authorize` too.
const consenting = location.pathname === "/authorize";

function Login() {
  const [state, setState] = useState<State | null>(null);
  const [enrollment, setEnrollment] = useState<Enrollment | null>(null);
  const [given, setGiven] = useState<Record<string, string>>({});
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  const read = async () => {
    const found = await readState();
    if (found) setState(found);
    else setError("The server did not answer. Reload the page.");
    return found;
  };
  // On `/authorize`, a login that is over clears too.
  const reread = async () => {
    const found = await read();
    if (consenting && found && !found.loggedIn) clear();
  };
  useEffect(() => {
    // Whoever logs in next gets nothing a page before kept, after a logout too. An owner
    // who is logged in and only approves an assistant keeps the app's drafts.
    if (!consenting) clear();
    void reread();
  }, []);

  const send = async (path: string, body: Record<string, string>) => {
    setBusy(true);
    setError("");
    const answer = await post(path, body);
    setBusy(false);
    if (answer.kind === "error") setError(answer.error);
    else if (answer.kind === "restart") {
      setEnrollment(null);
      setError(answer.error);
      await read();
    }
    else if (answer.kind === "enroll") {
      setGiven(body);
      setEnrollment(answer.enrollment);
    } else if (path === "/api/logout" || consenting) await read();
    else location.assign(app());
  };

  if (!state) return <main><h1>Beep</h1>{error && <p className="error" role="alert">{error}</p>}</main>;

  if (state.loggedIn && consenting) return <Consent check={() => void reread()} />;

  if (state.loggedIn) {
    return (
      <main>
        <h1>Beep</h1>
        <p>You are logged in.</p>
        <a href={app()}>Open Beep</a>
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
