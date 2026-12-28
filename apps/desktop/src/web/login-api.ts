// What the login page asks the server, and how it reads the answers.

export interface State {
  setup: boolean;
  code: boolean;
  loggedIn: boolean;
}

export interface Enrollment {
  uri: string;
  svg: string;
}

export type Answer =
  | { kind: "done" }
  | { kind: "enroll"; enrollment: Enrollment }
  /// The server lost this setup with a restart.
  | { kind: "restart"; error: string }
  | { kind: "error"; error: string };

/// The fields of a JSON object, none for anything else.
async function fields(response: Response): Promise<Map<string, unknown>> {
  const body: unknown = await response.json().catch(() => null);
  return new Map(typeof body === "object" && body !== null ? Object.entries(body) : []);
}

/// What the server holds, or null when it does not say.
export async function readState(ask: (path: string) => Promise<Response> = path => fetch(path)): Promise<State | null> {
  try {
    const response = await ask("/api/login");
    if (!response.ok) return null;
    const body = await fields(response);
    const setup = body.get("setup"), code = body.get("code"), loggedIn = body.get("loggedIn");
    return typeof setup === "boolean" && typeof code === "boolean" && typeof loggedIn === "boolean" ? { setup, code, loggedIn } : null;
  } catch {
    return null;
  }
}

export async function post(path: string, body: Record<string, string>, ask: (path: string, request: RequestInit) => Promise<Response> = (path, request) => fetch(path, request)): Promise<Answer> {
  try {
    const response = await ask(path, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    const answer = response.status === 204 ? new Map<string, unknown>() : await fields(response);
    if (!response.ok) {
      const said = answer.get("error");
      const error = typeof said === "string" ? said : "Something went wrong.";
      return { kind: answer.get("restart") === true ? "restart" : "error", error };
    }
    const uri = answer.get("uri"), svg = answer.get("svg");
    if (typeof uri === "string" && typeof svg === "string") return { kind: "enroll", enrollment: { uri, svg } };
    return { kind: "done" };
  } catch {
    return { kind: "error", error: "No answer from the server. Try again." };
  }
}

export type Access = "read" | "control";

/// What an assistant asks, as `/api/authorize` describes it.
export interface Asked {
  name: string;
  returnsTo: string;
  /// It returns to the computer the browser runs on.
  local: boolean;
  access: Access;
  /// Control needs an authenticator code too.
  code: boolean;
}

/// A status of 0 is no answer at all.
export type Reply<T> =
  | { kind: "done"; value: T }
  | { kind: "error"; error: string; status: number };

/// Posts `body` and reads the answer with `read`, which gives null for one it cannot use.
async function ask<T>(path: string, body: Record<string, string | boolean>, read: (answer: Map<string, unknown>) => T | null): Promise<Reply<T>> {
  try {
    const response = await fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
    const answer = await fields(response);
    const value = response.ok ? read(answer) : null;
    if (value !== null) return { kind: "done", value };
    const said = answer.get("error");
    return { kind: "error", error: typeof said === "string" ? said : "Something went wrong.", status: response.status };
  } catch {
    return { kind: "error", error: "No answer from the server. Try again.", status: 0 };
  }
}

export function readAsked(parameters: Record<string, string>): Promise<Reply<Asked>> {
  return ask("/api/authorize", parameters, answer => {
    const name = answer.get("name"), returnsTo = answer.get("returnsTo"), local = answer.get("local"), access = answer.get("access"), code = answer.get("code");
    return typeof name === "string" && typeof returnsTo === "string" && typeof local === "boolean" && (access === "read" || access === "control") && typeof code === "boolean"
      ? { name, returnsTo, local, access, code } : null;
  });
}

/// Whether the browser may be sent to `location`: HTTPS, or this computer. A `javascript:`
/// address would run in this page.
function returnable(location: string): boolean {
  try {
    const url = new URL(location);
    return url.protocol === "https:" || url.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  } catch {
    return false;
  }
}

/// The owner's choice, and the address the browser goes to with it.
export function answerAssistant(body: Record<string, string | boolean>): Promise<Reply<string>> {
  return ask("/api/authorize/answer", body, answer => {
    const location = answer.get("location");
    return typeof location === "string" && returnable(location) ? location : null;
  });
}
