// What run.sh checks once the web container is up: it drives the web version's own page in a
// browser and reads the containers with `docker exec`.
import { execFileSync, spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { chmodSync, copyFileSync, mkdirSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";

const { chromium } = createRequire(new URL("../../../apps/desktop/package.json", import.meta.url))("@playwright/test");
const { RUN, WEB_CONTAINER: WEB, WEB_PORT, NODE_IMAGE, PASSWORD, WEB_HTTPS } = process.env;
const URL_ = `http://127.0.0.1:${WEB_PORT}`;
const started = Date.now();
// The stand-in agent, under a whole `.local`, which the node's volume does not have yet.
const agentFolder = join(process.env.SCRATCH, "agent");
mkdirSync(join(agentFolder, ".local/bin"), { recursive: true });
copyFileSync(new URL("opencode", import.meta.url), join(agentFolder, ".local/bin/opencode"));
chmodSync(join(agentFolder, ".local/bin/opencode"), 0o755);

const docker = (...args) => execFileSync("docker", args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
/// A container writes its log to both streams.
const logs = container => {
  const { stdout, stderr } = spawnSync("docker", ["logs", container], { encoding: "utf8", maxBuffer: 256 * 1024 * 1024 });
  return stdout + stderr;
};
const inside = (container, script) => docker("exec", container, "sh", "-euc", script);
const sleep = ms => new Promise(done => setTimeout(done, ms));
const passed = name => console.log(`ok ${((Date.now() - started) / 1000).toFixed(1)}s  ${name}`);

async function until(what, check, seconds = 90) {
  const end = Date.now() + seconds * 1000;
  let last;
  for (;;) {
    try {
      const value = await check();
      if (value) return value;
      last = value;
    } catch (error) {
      last = error.message ?? error;
    }
    if (Date.now() > end) throw new Error(`not within ${seconds}s: ${what}; last: ${JSON.stringify(last)}`);
    await sleep(500);
  }
}

function healthy() {
  return until("the web container is healthy", () => docker("inspect", "-f", "{{.State.Health.Status}}", WEB) === "healthy", 120);
}

/// What a folder holds beside `.git` and the sync marker, and the commit it is on.
function checkout(container, folder) {
  return inside(container, `cd '${folder}' && git rev-parse HEAD && find . -path ./.git -prune -o -type f ! -name .beep-sync -print | LC_ALL=C sort | while read -r f; do sha256sum "$f"; done`);
}

function commit(container, folder, script, message) {
  inside(container, `cd '${folder}' && ${script} && git add -A && git -c user.name=e2e -c user.email=e2e@example.com commit -qm '${message}'`);
}

const zombies = () => inside(WEB, "ps -eo stat=,ppid=,comm= | awk '$1 ~ /^Z/'");

/// An assistant the owner allows to Read, over the HTTPS address. Gives how it calls a tool.
async function assistant(browser) {
  // Caddy signs with an authority of its own.
  const program = await browser.newContext({ ignoreHTTPSErrors: true });
  const answered = async (answer, status = 200) => {
    if (answer.status() !== status) throw new Error(`${answer.url()}: ${answer.status()} ${await answer.text()}`);
    return answer;
  };
  const resource = `${WEB_HTTPS}/mcp`;
  const redirect = "http://127.0.0.1:47199/callback";
  const registration = { client_name: "e2e", redirect_uris: [redirect] };
  const { client_id } = await (await answered(await program.request.post(`${WEB_HTTPS}/oauth/register`, { data: registration }), 201)).json();

  const verifier = randomBytes(32).toString("base64url");
  const asked = new URLSearchParams({
    response_type: "code", client_id, redirect_uri: redirect, scope: "beep:read", resource, state: "e2e",
    code_challenge: createHash("sha256").update(verifier).digest("base64url"), code_challenge_method: "S256",
  });
  const owner = await browser.newContext({ ignoreHTTPSErrors: true });
  const page = await owner.newPage();
  // Nothing listens where the client is answered.
  await page.route(`${redirect}*`, route => route.fulfill({ body: "answered" }));
  await page.goto(`${WEB_HTTPS}/authorize?${asked}`);
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Log in" }).click();
  await page.getByRole("button", { name: "Allow" }).click();
  await page.waitForURL(`${redirect}*`);
  const code = new URL(page.url()).searchParams.get("code");
  await owner.close();

  const form = { grant_type: "authorization_code", code, client_id, redirect_uri: redirect, code_verifier: verifier, resource };
  const { access_token } = await (await answered(await program.request.post(`${WEB_HTTPS}/oauth/token`, { form }))).json();

  return async (name, args = {}) => {
    const answer = await answered(await program.request.post(resource, {
      headers: { authorization: `Bearer ${access_token}`, accept: "application/json, text/event-stream", "mcp-protocol-version": "2025-06-18" },
      data: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } },
    }));
    const body = await answer.text();
    const data = body.split("\n").find(line => line.startsWith("data:") && line.includes("{"));
    const result = data && JSON.parse(data.slice(5)).result;
    if (!result || result.isError) throw new Error(`${name} ${JSON.stringify(args)}: ${body}`);
    return result.content[0].text;
  };
}

const browser = await chromium.launch();
try {
  const page = await browser.newPage();
  const invoke = (name, args = {}) => page.evaluate(
    ([name, args]) => window.__TAURI__.core.invoke(name, args).catch(error => { throw new Error(`${name}: ${JSON.stringify(error)}`); }),
    [name, args],
  );
  const open = async () => {
    await page.goto(URL_);
    await page.waitForFunction(() => "__TAURI__" in window);
  };

  await healthy();
  const code = logs(WEB).match(/use the setup code: (\S+)/)?.[1];
  if (!code) throw new Error("no setup code in the log");
  await page.goto(`${URL_}/login`);
  await page.getByLabel("Setup code").fill(code);
  await page.getByLabel("New password").fill(PASSWORD);
  await page.getByRole("button", { name: "Set password" }).click();
  await page.waitForURL(`${URL_}/`);
  await page.waitForFunction(() => "__TAURI__" in window);
  passed("set up and logged in");

  const nodes = {};
  let machines;
  let joined = 1;
  for (const name of ["node-a", "node-b"]) {
    const ticket = (await invoke("mesh_invite", { kind: "Node", temporary: false })).token;
    const container = `${RUN}-${name}`;
    const labels = ["--label", `beep.run=${RUN}`, "--label", "beep.temp=true", "--label", "beep.e2e=web"];
    docker("volume", "create", ...labels, container);
    docker("create", "--name", container, "--hostname", name, "--network", `${RUN}_default`, ...labels,
      "-v", `${container}:/data`, "-e", `BEEP_TICKET=${ticket}`, NODE_IMAGE);
    // The nodes have the stand-in agent too: the page then always has a device to pick.
    // Sent as a stream that names uid 1000, the node's user: `docker cp` of a folder keeps the
    // owner it has on this machine.
    const agent = execFileSync("tar", ["-C", agentFolder, "--owner=1000", "--group=1000", "--numeric-owner", "-c", ".local"]);
    execFileSync("docker", ["cp", "-", `${container}:/data`], { input: agent });
    docker("start", container);
    const owners = inside(container, "stat -c %u /data/.local /data/.local/bin /data/.local/bin/opencode");
    if (owners !== "1000\n1000\n1000") throw new Error(`the agent's files belong to ${owners}`);
    joined += 1;
    // The first join, right after the start, must work: no second ticket.
    machines = await until(`${name} is online`, async () => {
      if (logs(container).includes("could not join")) return "failed";
      const rows = await invoke("list_machines");
      return rows.filter(row => row.online).length === joined && rows;
    });
    if (machines === "failed") throw new Error(`${name} did not join: ${logs(container)}`);
    nodes[name] = { container };
  }
  const webId = machines.find(row => row.name === "web-box").id;
  for (const [name, node] of Object.entries(nodes)) node.id = machines.find(row => row.name === name)?.id;
  const [a, b] = [nodes["node-a"], nodes["node-b"]];
  if (!a.id || !b.id) throw new Error(`no node by its name: ${JSON.stringify(machines.map(row => row.name))}`);
  passed("two nodes joined the mesh the web made");

  const search = await invoke("machine_search", { machineId: webId });
  if (JSON.stringify(search).indexOf("/data/projects") < 0) throw new Error(`the web's projects folder is ${JSON.stringify(search)}`);
  passed("projects go to /data/projects");

  const created = await invoke("create_project", { name: "demo", repository: null, machineIds: [a.id] });
  const project = created.project;
  const folderA = created.imported[0].folder;
  commit(a.container, folderA, "mkdir -p src/deep && echo hello >README.md && echo 'fn main() {}' >src/deep/main.rs && head -c 3000000 /dev/urandom >blob.bin", "First files");
  passed(`made ${project} on node-a in ${folderA}`);

  const folderB = "/data/demo";
  await invoke("project_add_to_machine", { project, machineId: b.id, folder: folderB });
  // No one adds it to the web: a project two devices sync comes by itself.
  const folderWeb = `/data/projects/${project}`;
  const arrives = async what => {
    const want = checkout(a.container, folderA);
    await until(`${what} on node-b`, () => checkout(b.container, folderB) === want);
    await until(`${what} on the web`, () => checkout(WEB, folderWeb) === want);
  };
  await arrives("the project");
  passed("the project arrived with the same HEAD and files, on the web by itself");

  const said = await invoke("project_remove_from_machine", { project, machineId: webId, deleteFolder: true });
  if (!String(said).startsWith("Deleted ")) throw new Error(`taking it off said: ${said}`);
  docker("restart", WEB);
  await healthy();
  await open();
  await until("the nodes are online after the project was taken off", async () => (await invoke("list_machines")).filter(row => row.online).length === 3);
  // A project is added about 5 s after the records are quiet.
  await sleep(15_000);
  inside(WEB, `test ! -e '${folderWeb}'`);
  passed("taken off with its folder, it stays off after a restart");

  await invoke("web_sync_here", { project, folder: null });
  await arrives("the project synced here again");
  passed("Sync here brought it back");

  commit(a.container, folderA, "echo more >>README.md && echo new >src/new.txt", "A later change");
  await arrives("the commit");
  passed("a commit on node-a arrived");

  // It names folders only.
  const listed = await invoke("list_machine_folder", { machineId: webId, path: folderWeb });
  if (!listed.folders.includes("src")) throw new Error(`the web lists ${JSON.stringify(listed)}`);
  passed("the web lists a folder under /data/projects");

  await invoke("terminal_open", { terminal: { project: "", machineId: webId, name: "e2e", command: "echo from-a-terminal >/data/home/terminal", cwd: folderWeb, cols: 80, rows: 24 } });
  await until("a terminal of the web ran its command", () => inside(WEB, "cat /data/home/terminal") === "from-a-terminal", 30);
  passed("a terminal opens on the web");

  await invoke("agent_start", { machineId: webId, agent: "opencode", cwd: folderWeb, prompt: "go" });
  await until("the agent ran 100 commands", () => inside(WEB, "cat /data/home/commands-run") === "100");
  await until("no zombie is left", () => zombies() === "", 20);
  passed("100 finished agent commands left no zombie");
  const webSession = async () => (await invoke("agent_sessions")).find(row => JSON.stringify(row).includes(webId));
  const session = await until("the web lists the session", webSession);
  console.log(`session row: ${JSON.stringify(session)}`);

  const cookie = (await page.context().cookies()).find(c => c.name === "beep_session")?.value;
  docker("restart", WEB);
  await healthy();
  await open();
  if (page.url() !== `${URL_}/`) throw new Error(`after a restart the page is at ${page.url()}`);
  const kept = (await page.context().cookies()).find(c => c.name === "beep_session")?.value;
  if (!cookie || kept !== cookie) throw new Error("the login did not stay");
  await until("the nodes are online again", async () => (await invoke("list_machines")).filter(row => row.online).length === 3);
  await until("the session is there again", webSession);
  await arrives("the project after a restart");
  passed("a restart kept the login, the mesh and the session");

  // Last: allowing an assistant adds its device to the mesh.
  const tool = await assistant(browser);
  await until("the assistant lists the machines", async () => {
    const listed = await tool("list_machines");
    return ["web-box", "node-a", "node-b"].every(name => listed.includes(name));
  });
  // A node reads for another device only where it syncs or a session works.
  for (const [name, container, folder] of [["node-a", a.container, folderA], ["node-b", b.container, folderB]]) {
    const text = await tool("read_file", { project, machine: name, path: "README.md" });
    const want = inside(container, `cat '${folder}/README.md'`);
    if (text.trim() !== want) throw new Error(`read_file on ${name} gave ${JSON.stringify(text)}, not ${JSON.stringify(want)}`);
    const listed = await tool("list_files", { project, machine: name });
    const diff = await tool("work_diff", { project, machine: name });
    if (!listed.includes("README.md") || !diff.startsWith("against ")) throw new Error(`${name} lists ${listed} and diffs ${diff}`);
  }
  passed("an assistant read the project on both nodes over HTTPS");

  const zombie = zombies();
  if (zombie) throw new Error(`zombies: ${zombie}`);
  if (logs(WEB).includes("panicked")) throw new Error("a task panicked");
} finally {
  await browser.close();
}
