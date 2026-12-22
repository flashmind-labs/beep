// What an update of a folder's `files` topic says changed in it. The node names the paths
// under the folder (`.git` for Git's metadata outside it, `.git/worktrees` for another
// worktree's), at most 256; an empty list means it
// does not say, as from a node from before it, and anything may have changed.

const record = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null;

/// The changed paths an update carries, in the views native code sends or as the node says them.
export function changedIn(data: unknown): string[] {
  return pathsIn(data, "changed");
}

/// Those of the changed paths Git ignores; none from a node from before it said.
export function ignoredIn(data: unknown): string[] {
  return pathsIn(data, "ignored");
}

function pathsIn(data: unknown, field: "changed" | "ignored"): string[] {
  const list = !record(data) ? null
    : Array.isArray(data[field]) ? data[field]
    : record(data.Sessions) && record(data.Sessions.Tree) ? data.Sessions.Tree[field] : null;

  return Array.isArray(list) ? list.filter((path): path is string => typeof path === "string") : [];
}

const GIT_READ = ["HEAD", "index", "packed-refs", "refs"];

/// Whether a change can alter what the folder's checkout shows: its files, or the Git state the
/// diff and history read (HEAD, the index and refs). The `ignored` paths cannot.
export function touchesRepo(paths: readonly string[], ignored: readonly string[] = []) {
  const unseen = new Set(ignored);

  return !paths.length || paths.some(path => {
    if (unseen.has(path)) return false;
    if (path === ".git") return true;
    if (!path.startsWith(".git/")) return true;
    return GIT_READ.some(name => path === `.git/${name}` || path.startsWith(`.git/${name}/`));
  });
}

/// Whether a change touches `file`, or a folder holding it or a file under it.
export function touches(paths: readonly string[], file: string) {
  return !paths.length || paths.some(path => path === file || file.startsWith(`${path}/`) || path.startsWith(`${file}/`));
}
