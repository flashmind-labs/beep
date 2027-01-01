// Build only the main window. No dev server or network access.
import { context } from "esbuild";
import { chmodSync, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, watch, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

process.umask(0o077);
const dir = join(homedir(), "Library/Application Support/com.flashmind.beep.desktop.dev/live-ui");
const root = import.meta.dirname;
const file = name => join(dir, name);
const dist = join(root, "dist");
const mode = process.argv[2] ?? "on";
mkdirSync(dir, { recursive: true, mode: 0o700 });
chmodSync(dir, 0o700);

function owner() {
  try {
    const data = JSON.parse(readFileSync(file("owner"), "utf8"));
    if (!Number.isInteger(data.pid) || data.pid <= 1) return null;
    process.kill(data.pid, 0);
    return data;
  } catch { return null; }
}

const current = owner();
if (mode === "status") {
  console.log(current ? `Watching ${current.root} (pid ${current.pid})` : "Using embedded UI");
} else if (mode === "off") {
  if (current) writeFileSync(file("stop"), String(current.pid));
  else rmSync(file("revision"), { force: true });
} else if (mode === "on" && !current) {
  const child = spawn(process.execPath, [fileURLToPath(import.meta.url), "watch"], {
    detached: true, stdio: ["ignore", "ignore", "ignore", "ipc"], cwd: root,
  });
  child.once("message", message => {
    console.log(message);
    child.disconnect();
    child.unref();
  });
  child.once("exit", code => { process.exitCode = code || 0; });
} else if (current) {
  console.log(`Already watching ${current.root}. Use node apps/desktop/live.mjs off to switch checkouts.`);
} else if (mode === "watch") {
  rmSync(file("stop"), { force: true });
  if (existsSync(file("owner")) && !owner()) rmSync(file("owner"), { force: true });
  writeFileSync(file("owner"), JSON.stringify({ pid: process.pid, root }), { flag: "wx" });
  const publish = (name, data) => {
    writeFileSync(file(name + ".tmp"), data);
    renameSync(file(name + ".tmp"), file(name));
  };
  let ready = false;
  function signal(kind) {
    publish("revision", `${process.pid} ${Date.now()} ${kind}`);
  }
  process.on("exit", () => {
    if (owner()?.pid !== process.pid) return;
    for (const name of ["revision", "owner", "stop"]) rmSync(file(name), { force: true });
  });
  for (const sig of ["SIGINT", "SIGTERM"]) process.on(sig, () => process.exit(0));
  watch(dir, (_, name) => {
    if (name === "stop" && existsSync(file(name)) && readFileSync(file(name), "utf8") === String(process.pid)) process.exit(0);
  });
  function style(name) {
    if (name?.endsWith(".css") && existsSync(join(dist, name))) publish(name, readFileSync(join(dist, name)));
  }
  readdirSync(dist).forEach(style);
  let timer;
  watch(dist, (_, name) => {
    if (!name?.endsWith(".css")) return;
    style(name);
    clearTimeout(timer);
    if (ready) timer = setTimeout(() => signal("css"), 80);
  });
  const ctx = await context({
    absWorkingDir: root, entryPoints: ["src/shell/center/center.ts"], write: false,
    bundle: true, format: "esm", loader: { ".svg": "text" }, target: "safari16",
    define: { "process.env.NODE_ENV": '"production"' }, logLevel: "silent",
    plugins: [{ name: "live-ui", setup(build) {
      build.onEnd(result => {
        if (result.errors.length) {
          const error = result.errors.map(e => e.text).join("\n");
          publish("errors.log", error);
          if (!ready) { process.send?.(error); process.exit(1); }
          return;
        }
        rmSync(file("errors.log"), { force: true });
        publish("center.js", result.outputFiles[0].contents);
        signal("js");
        if (!ready) process.send?.("Watching " + root);
        ready = true;
      });
    } }],
  });
  await ctx.watch();
} else {
  throw new Error("Use node apps/desktop/live.mjs [on|off|status]");
}
