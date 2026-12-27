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
