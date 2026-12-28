import { useEffect, useState } from "react";
import { Button, Group } from "../../ui/kit.tsx";
import { formatAgo, reason } from "../../ui/format.ts";
import { SettingRow } from "./overview-view.tsx";

/// One open login, as `/api/sessions` lists it; `used` is in seconds since the Unix epoch.
interface Login {
  id: number;
  agent: string;
  used: number;
  current: boolean;
}

function logins(value: unknown): Login[] {
  if (!Array.isArray(value)) throw new Error("The server sent no list of logins.");
  return value.map((row: unknown) => {
    if (typeof row !== "object" || row === null
      || !("id" in row) || typeof row.id !== "number"
      || !("agent" in row) || typeof row.agent !== "string"
      || !("used" in row) || typeof row.used !== "number"
      || !("current" in row) || typeof row.current !== "boolean") throw new Error("The server sent a login that cannot be read.");
    return { id: row.id, agent: row.agent, used: row.used, current: row.current };
  });
}

/// The browser and system a user agent names, such as "Safari on iOS".
export function browserName(agent: string) {
  const first = (names: readonly (readonly [RegExp, string])[]) => names.find(([pattern]) => pattern.test(agent))?.[1];
  const browser = first([[/Edg\//, "Edge"], [/Firefox\//, "Firefox"], [/Chrome\//, "Chrome"], [/Safari\//, "Safari"]]) ?? "Browser";
  const system = first([[/iPhone|iPad|iPod/, "iOS"], [/Android/, "Android"], [/Windows/, "Windows"], [/Mac/, "macOS"], [/Linux/, "Linux"]]);
  return system ? `${browser} on ${system}` : browser;
}

export async function call(path: string, method = "GET") {
  const response = await fetch(path, { method });
  // The login ended: the server shows the login page.
  if (response.status === 401) location.assign("/login");
  if (!response.ok) throw new Error(`The server answered ${response.status}.`);
  return response;
}

/// The server this page runs on, and the browsers logged in to it.
export function WebSessions({ name, version }: { name: string; version: string }) {
  const [rows, setRows] = useState<Login[]>([]);
  const [error, setError] = useState("");
  const load = () => call("/api/sessions").then(response => response.json()).then(logins).then(found => { setRows(found); setError(""); }, (e: unknown) => setError(reason(e)));
  useEffect(() => { void load(); }, []);

  // The list is read again either way; why an End failed stays over it.
  const end = (id: number) => void call(`/api/sessions/${id}`, "DELETE").then(load, (e: unknown) => load().then(() => setError(reason(e))));
  const logOut = () => void call("/api/logout", "POST").then(() => location.assign("/login"), (e: unknown) => setError(reason(e)));

  return <>
    <Group title="This server">
      <SettingRow title={name} note={`Beep web ${version}`}>{null}</SettingRow>
    </Group>
    <Group title="Logins">
      {rows.map(row => <SettingRow key={row.id} title={browserName(row.agent)} note={`${row.current ? "This browser" : "Last used"} ${formatAgo(row.used * 1000, "since")}`}>
        {row.current ? <Button onClick={logOut}>Log out</Button> : <Button aria-label={`End ${browserName(row.agent)}`} onClick={() => end(row.id)}>End</Button>}
      </SettingRow>)}
      {error && <div className="derr" role="alert">{error}</div>}
    </Group>
  </>;
}
