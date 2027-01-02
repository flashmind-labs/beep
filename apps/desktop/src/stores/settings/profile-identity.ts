import { supportsNativeSession } from "../../ui/platform.ts";
import { useEffect, useState } from "react";
import { invoke } from "../../ui/tauri.ts";
import { getItem } from "../../ui/storage.ts";

type Identity = { email: string; plan: string; expires: string; activeUntil: string; loginExpires: string };

function identity(value: unknown): Identity | null {
  if (!value || typeof value !== "object" || !("email" in value) || typeof value.email !== "string") return null;
  const raw = "plan" in value && typeof value.plan === "string" ? value.plan : "";
  const plan = raw.replace(/[_-]+/g, " ").replace(/\b[a-z]/g, letter => letter.toUpperCase()).replace(/(\d)x\b/i, "$1×");
  const expires = "expires" in value && typeof value.expires === "string" ? value.expires.slice(0, 10) : "";
  const activeUntil = "active_until" in value && typeof value.active_until === "string" ? value.active_until : "";
  const loginExpires = "login_expires" in value && typeof value.login_expires === "string" ? value.login_expires : "";
  return { email: value.email, plan, expires, activeUntil, loginExpires };
}

// Share the same in-flight CLI lookup between Settings and Usage. Only
// display metadata lives here, in memory, for at most five minutes of reuse.
const reads = new Map<string, { at: number; result: Promise<Identity | null> }>();
export function forgetIdentity(agent: string, name: string | null) {
  reads.delete(JSON.stringify([agent, name]));
}

function readIdentity(agent: string, name: string | null) {
  const key = JSON.stringify([agent, name]);
  const cached = reads.get(key);
  if (cached && Date.now() - cached.at < 300_000) return cached.result;

  const result = invoke<unknown>("agent_profile_identity", { agent, name }).then(identity).catch(() => null);
  reads.set(key, { at: Date.now(), result });
  return result;
}

// Quota reports are keyed by the name in the mesh, which can differ from
// the system name when a laptop is renamed or has a duplicate hostname.
async function localMachine() {
  const local = await invoke<unknown>("settings");
  if (!local || typeof local !== "object") return null;
  if ("mesh_name" in local && typeof local.mesh_name === "string") return local.mesh_name;
  return "name" in local && typeof local.name === "string" ? local.name : null;
}

export function useProfileIdentity(agent: string, name: string | null, revision: unknown, machine?: string) {
  const [info, setInfo] = useState<Identity | null | undefined>(undefined);
  useEffect(() => {
    let active = true;
    async function load() {
      if (machine !== undefined) {
        if (!supportsNativeSession(agent)) return null;
        if (await localMachine() !== machine) return null;
      }
      return active ? readIdentity(agent, name) : null;
    }
    void load().catch(() => null).then(value => { if (active) setInfo(value); });
    return () => { active = false; };
  }, [agent, name, revision, machine]);

  const key = JSON.stringify(["beep.billing", agent, name, info?.email]);
  return { info, key, plan: info?.plan || (info?.email ? getItem(key + ".plan") : null) };
}

type PlanSource = { agent: string; account: string | null; machine_name: string };
const sourceKey = (source: PlanSource) => JSON.stringify([source.machine_name, source.agent, source.account]);

/// Resolve the native logins even when the usage popover has never been opened.
/// A paired machine's unnamed profile must never borrow the Mac's email.
/// `here` is this computer's name, null until read and where it has none.
export function usePlanEmails(sources: PlanSource[]) {
  const [emails, setEmails] = useState(new Map<string, string>());
  const [here, setHere] = useState<string | null>(null);
  useEffect(() => {
    const supported = sources.filter(s => supportsNativeSession(s.agent));
    if (!supported.length) return;
    let active = true;
    async function load() {
      const local = await localMachine();
      if (!active || !local) return;
      setHere(local);
      for (const source of supported) {
        if (source.machine_name !== local) continue;
        const key = sourceKey(source);
        void readIdentity(source.agent, source.account).then(info => {
          if (!active) return;
          setEmails(previous => {
            if (previous.get(key) === info?.email) return previous;
            const next = new Map(previous);
            if (info?.email) next.set(key, info.email);
            else next.delete(key);
            return next;
          });
        });
      }
    }
    void load().catch(() => {});
    return () => { active = false; };
  }, [sources]);
  return { here, emailOf: (source: PlanSource) => emails.get(sourceKey(source)) };
}
