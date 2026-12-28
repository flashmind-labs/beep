import { useEffect, useState } from "react";
import { Button, CopyButton, Group } from "../../ui/kit.tsx";
import { formatAgo, reason } from "../../ui/format.ts";
import type { Access } from "../../web/login-api.ts";
import { SettingRow } from "./overview-view.tsx";
import { call } from "./web-sessions.tsx";

/// One connected assistant, as `/api/assistants` lists it; `used` is in seconds since the Unix epoch.
interface Assistant {
  id: number;
  name: string;
  access: Access;
  used: number;
}

function assistants(value: unknown): Assistant[] {
  if (!Array.isArray(value)) throw new Error("The server sent no list of assistants.");
  return value.map((row: unknown) => {
    if (typeof row !== "object" || row === null
      || !("id" in row) || typeof row.id !== "number"
      || !("name" in row) || typeof row.name !== "string"
      || !("access" in row) || (row.access !== "read" && row.access !== "control")
      || !("used" in row) || typeof row.used !== "number") throw new Error("The server sent an assistant that cannot be read.");
    return { id: row.id, name: row.name, access: row.access, used: row.used };
  });
}

const PERMISSION: Record<Access, string> = { read: "Read", control: "Control" };
const LOOPBACK = ["localhost", "127.0.0.1", "[::1]"];

/// How an assistant connects to this server, and those that did.
export function WebAssistants() {
  const [rows, setRows] = useState<Assistant[] | null>(null);
  const [error, setError] = useState("");
  const load = () => call("/api/assistants").then(response => response.json()).then(assistants).then(found => { setRows(found); setError(""); }, (e: unknown) => setError(reason(e)));
  useEffect(() => { void load(); }, []);

  // The list is read again either way; why a Revoke failed stays over it.
  const revoke = (id: number) => void call(`/api/assistants/${id}`, "DELETE").then(load, (e: unknown) => load().then(() => setError(reason(e))));
  const address = `${location.origin}/mcp`;
  const command = `claude mcp add --transport http beep ${address}`;

  return <>
    <Group title="Connect an assistant">
      <SettingRow title="Address" note={<code className="dwrap">{address}</code>}><CopyButton text={address} /></SettingRow>
      <SettingRow title="Claude Code" note={<code className="dwrap">{command}</code>}><CopyButton text={command} /></SettingRow>
      {LOOPBACK.includes(location.hostname) && <div className="dlead">This address works on this computer only. A cloud assistant needs a public address.</div>}
    </Group>
    <Group title="Connected">
      {rows?.map(row => <SettingRow key={row.id} title={<bdi className="dwrap">{row.name}</bdi>} note={`${PERMISSION[row.access]} · Last used ${formatAgo(row.used * 1000, "since")}`}>
        <Button aria-label={`Revoke ${row.name}`} onClick={() => revoke(row.id)}>Revoke</Button>
      </SettingRow>)}
      {rows?.length === 0 && <div className="dlead">No assistant is connected.</div>}
      {error && <div className="derr" role="alert">{error}</div>}
    </Group>
  </>;
}
