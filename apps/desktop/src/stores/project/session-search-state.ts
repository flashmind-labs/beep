import type { SessionRow } from "./projects-state.ts";

export interface SessionSearchResult {
  row: SessionRow;
  snippet: string | null;
}

export interface RemoteSessionEntry {
  session?: SessionRow | null;
  snippet?: string | null;
}

const sessionIdentity = (row: Pick<SessionRow, "machine_id" | "id">) => `${row.machine_id}\0${row.id}`;

/// Filters already-loaded sessions locally by every whitespace-separated word
/// against title, machine name, harness, and folder.
export function filterLoadedSessions(rows: readonly SessionRow[], query: string): SessionRow[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return [...rows];

  return rows.filter(row => {
    const haystack = `${row.title ?? ""} ${row.machine_name} ${row.agent} ${row.cwd}`.toLowerCase();
    return words.every(word => haystack.includes(word));
  });
}

/// Merges local filtered rows with remote cross-machine search hits, newest
/// activity first. Live local metadata wins over archived index metadata while
/// preserving any remote text snippet.
export function mergeSearchSessions(
  local: readonly SessionRow[],
  remote: readonly RemoteSessionEntry[],
): SessionSearchResult[] {
  const byId = new Map<string, SessionSearchResult>();

  for (const row of local) {
    byId.set(sessionIdentity(row), { row, snippet: null });
  }

  for (const hit of remote) {
    const row = hit.session;
    if (!row) continue;
    const key = sessionIdentity(row);
    const existing = byId.get(key);
    const snippet = hit.snippet ?? null;

    if (existing) {
      if (snippet && !existing.snippet) byId.set(key, { row: existing.row, snippet });
    } else {
      byId.set(key, { row, snippet });
    }
  }

  return [...byId.values()].sort(
    (a, b) => (b.row.last_activity || 0) - (a.row.last_activity || 0) || a.row.id.localeCompare(b.row.id),
  );
}
