import test from "node:test";
import assert from "node:assert/strict";
import { containerRow, loopbackUrl, runningRow, runningTrees, shownCommand, type RunningProcess } from "../src/stores/agentpane/running-state.ts";

const process: RunningProcess = {
  pid: 42, command: "npm run dev", started_at: new Date(2026, 0, 2, 9, 4).getTime() / 1000,
  ports: [3000, 8080], left_group: true, parent: 0, pages: [],
};
const alone = (p: RunningProcess) => ({ root: p, children: [] });

test("running rows show a padded local time and escaped group label", () => {
  assert.deepEqual(runningRow(alone(process)), {
    command: "npm run dev", detail: "since 09:04 · left the group", page: null,
    ports: [{ label: ":3000", port: 3000 }, { label: ":8080", port: 8080 }],
  });
});

test("invalid ports are dropped and group members need no group label", () => {
  const row = runningRow(alone({ ...process, left_group: false, ports: [3000, -1, 0, 65536, 1.5] }));
  assert.equal(row.detail, "since 09:04");
  assert.deepEqual(row.ports, [{ label: ":3000", port: 3000 }]);
});

test("children group under the furthest listed ancestor and lend it their ports", () => {
  const rows = [
    { ...process, pid: 1, parent: 9, ports: [] },
    { ...process, pid: 2, parent: 1, ports: [] },
    { ...process, pid: 3, parent: 2, ports: [5173] },
    { ...process, pid: 4, parent: 9, ports: [] },
  ];
  const trees = runningTrees(rows);
  assert.deepEqual(trees.map(t => [t.root.pid, t.children.map(c => c.pid)]), [[1, [2, 3]], [4, []]]);
  const row = runningRow(trees[0] ?? alone(process));
  assert.equal(row.detail, "since 09:04 · 2 more processes · left the group");
  assert.deepEqual(row.ports, [{ label: ":5173", port: 5173 }]);
});

test("the page is the port the command names among those that answered with one", () => {
  const server = { ...process, command: "npx wrangler dev --port 8788 --ip 127.0.0.1", ports: [9229, 8788, 41243], pages: [41243, 8788] };
  assert.deepEqual(runningRow(alone(server)).page, { label: ":8788", port: 8788 });
  assert.deepEqual(runningRow(alone(server)).ports.map(p => p.port), [9229, 41243]);
  assert.deepEqual(runningRow(alone({ ...server, command: "npm run dev" })).page?.port, 41243);
  // A named port that does not answer with a page is not offered.
  assert.equal(runningRow(alone({ ...server, pages: [] })).page, null);
});

test("a parent cycle still ends", () => {
  const trees = runningTrees([{ ...process, pid: 1, parent: 2 }, { ...process, pid: 2, parent: 1 }]);
  assert.equal(trees.flatMap(t => [t.root, ...t.children]).length, 2);
});

test("shown commands drop shell wrappers and long paths", () => {
  const claude = "/usr/bin/zsh -c source /home/u/.claude/shell-snapshots/s.sh 2>/dev/null || true && eval 'git commit -m '\\''fix'\\''' \\< /dev/null && pwd -P";
  assert.equal(shownCommand(claude), "git commit -m 'fix'");
  assert.equal(shownCommand("/usr/bin/zsh -c source /home/u/.claude/shell-snapshots/s.sh && eval 'npm run te"), "npm run te");
  assert.equal(shownCommand("/bin/bash -lc npm test"), "npm test");
  assert.equal(shownCommand("node /home/u/app/node_modules/.bin/vitest run"), "node vitest run");
  assert.equal(shownCommand("/usr/bin/python3 /Users/u/x.py"), "python3 ~/x.py");
});

test("a container row shows its image and page first", () => {
  const container = { id: "c0ffee0123456789", name: "", image: "nginx", started_at: process.started_at, ports: [5432, 8080], pages: [8080] };
  assert.deepEqual(containerRow(container), {
    name: "c0ffee012345", detail: "nginx · since 09:04", page: { label: ":8080", port: 8080 },
    ports: [{ label: ":5432", port: 5432 }],
  });
});

test("loopback URLs extract their port and rewrite to the forwarded local port", () => {
  const ipv4 = loopbackUrl("http://127.0.0.1:8130/api/health?q=1#top");
  assert.equal(ipv4?.port, 8130);
  assert.equal(ipv4?.withPort(8130), "http://127.0.0.1:8130/api/health?q=1#top");
  assert.equal(ipv4?.withPort(54321), "http://127.0.0.1:54321/api/health?q=1#top");

  const host = loopbackUrl("http://localhost:3000/dashboard");
  assert.equal(host?.port, 3000);
  assert.equal(host?.withPort(4000), "http://localhost:4000/dashboard");

  const tls = loopbackUrl("https://localhost:8443/app");
  assert.equal(tls?.port, 8443);
  assert.equal(tls?.withPort(9443), "https://localhost:9443/app");

  const v6 = loopbackUrl("http://[::1]:5173/page");
  assert.equal(v6?.port, 5173);
  assert.equal(v6?.withPort(5173), "http://localhost:5173/page");

  const any = loopbackUrl("http://0.0.0.0:8080/test");
  assert.equal(any?.port, 8080);
  assert.equal(any?.withPort(9090), "http://localhost:9090/test");

  const defHttp = loopbackUrl("http://localhost/path");
  assert.equal(defHttp?.port, 80);
  assert.equal(defHttp?.withPort(80), "http://localhost/path");
  assert.equal(defHttp?.withPort(51000), "http://localhost:51000/path");

  const defHttps = loopbackUrl("https://localhost/path");
  assert.equal(defHttps?.port, 443);
  assert.equal(defHttps?.withPort(443), "https://localhost/path");

  for (const other of [
    "https://example.com:8130/",
    "http://localhost.example.com:8130/",
    "beep://session/abc",
    "mailto:user@localhost",
    "http://127.0.0.1:0/",
    "not a url",
  ]) {
    assert.equal(loopbackUrl(other), null, other);
  }
});
