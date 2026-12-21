import test from "node:test";
import assert from "node:assert/strict";
import { artifactVersion, collectArtifacts, goneArtifacts, madeFiles, madeGroup, readPlace, relativeTo, toolArtifacts } from "../src/stores/agentpane/artifacts-state.ts";

const CWD = "/srv/project";
const LINK = "https://claude.ai/code/artifact/0000-placeholder";

test("an Artifact call read from Claude Code's transcript gives its file and link", () => {
  const got = toolArtifacts(`Artifact: /srv/project/docs/plan.md [completed]\n${LINK}`, CWD);
  assert.deepEqual(got.files, [{ path: "/srv/project/docs/plan.md", url: LINK, published: true }]);
  // Before its result, or from a node that does not add the link.
  assert.deepEqual(toolArtifacts("Artifact: /srv/project/docs/plan.md", CWD).files, [{ path: "/srv/project/docs/plan.md", url: null, published: true }]);
});

test("a Write of an .html file is an artifact; other files are not", () => {
  assert.deepEqual(toolArtifacts("Write: /srv/project/out/chart.html", CWD).files, [{ path: "/srv/project/out/chart.html", url: null, published: false }]);
  assert.deepEqual(toolArtifacts("Write out/chart.html [completed]\n(changed /srv/project/out/chart.html)", CWD).files,
    [{ path: "/srv/project/out/chart.html", url: null, published: false }]);
  assert.deepEqual(toolArtifacts("File ../../.gemini/brain/1/mock.html [completed]\n[diff] /tmp/agent-out/mock.html +12 -0\n+<html>\n [diff] /tmp/agent-out/fake.html +1 -0", CWD).files,
    [{ path: "/tmp/agent-out/mock.html", url: null, published: false }]);
  assert.deepEqual(toolArtifacts("File ../../.gemini/brain/1/mock.html [completed]\nShowing lines 1-12 of 12\n1: <html>", CWD).files, []);
  assert.deepEqual(toolArtifacts("Write: /srv/project/src/main.rs", CWD).files, []);
  assert.deepEqual(toolArtifacts("Bash: open chart.html", CWD).files, []);
});

test("diff output, snake_case file-edit titles, and File titles with edit tool names are artifacts", () => {
  const outside = "/tmp/agy-brain/session/mock.html";
  assert.deepEqual(
    toolArtifacts(`File ../../tmp/agy-brain/session/mock.html [completed]\n[diff] ${outside} +42 -0\n+<!doctype html>\n [diff] /tmp/ignored.html +1 -0`, CWD).files,
    [{ path: outside, url: null, published: false }],
  );
  assert.deepEqual(
    toolArtifacts(`write_file: ${outside}`, CWD).files,
    [{ path: outside, url: null, published: false }],
  );
  assert.deepEqual(
    toolArtifacts(`edit_file: ${outside}`, CWD).files,
    [{ path: outside, url: null, published: false }],
  );
  assert.deepEqual(
    toolArtifacts(`File ${outside} [completed]\nWrote file`, CWD, "write_file").files,
    [{ path: outside, url: null, published: false }],
  );
  assert.deepEqual(
    toolArtifacts(`File ${outside} [completed]\nShowing lines 1-20`, CWD, "read_file").files,
    [],
  );
  const all = collectArtifacts(
    [
      { kind: "user", text: "make a mock" },
      { kind: "tool", text: `File ../../tmp/agy-brain/session/mock.html [completed]\n[diff] ${outside} +42 -0\n+<p>hi</p>`, tool: { name: "write_file" } },
    ],
    0,
    CWD,
  );
  assert.deepEqual(all.map(a => [a.path, a.name, a.kind]), [[outside, "mock.html", "html"]]);
});

test("a call that failed or has not finished wrote nothing yet", () => {
  assert.deepEqual(toolArtifacts("Write: /srv/project/a.html (failed)", CWD).files, []);
  assert.deepEqual(toolArtifacts("Write a.html [in_progress]", CWD).files, []);
  assert.deepEqual(toolArtifacts("Artifact /srv/project/a.html [failed]\nerror", CWD).files, []);
});

test("artifacts come newest first, and the newest republish of a file wins", () => {
  const entries = [
    { kind: "user", text: "make a report" },
    { kind: "tool", text: "Write: /srv/project/report.html" },
    { kind: "tool", text: `Artifact: /srv/project/report.html [completed]\n${LINK}` },
    { kind: "tool", text: "Write: /tmp/agent-out/notes.md" },
    { kind: "agent", text: "Done." },
    { kind: "user", text: "make the title bigger" },
    { kind: "tool", text: "Edit /srv/project/report.html [completed]\n(changed /srv/project/report.html)" },
  ];
  const all = collectArtifacts(entries, 10, CWD);
  assert.deepEqual(all.map(a => [a.name, a.kind, a.at, a.turn, a.turnNo, a.versions, a.published, a.url]), [
    ["report.html", "html", 16, 15, 2, 3, true, LINK],
    ["notes.md", "md", 13, 10, 1, 1, false, null],
  ]);
  // Written again, its version changes, so the tab reads it again.
  const before = collectArtifacts(entries.slice(0, 5), 10, CWD)[0];
  assert.notEqual(artifactVersion(before), artifactVersion(all[0]));
});

test("a repo file the agent only edited is no artifact; a published one or one outside the folder is", () => {
  const entries = [
    { kind: "user", text: "update the docs" },
    { kind: "tool", text: "Edit /srv/project/.worktrees/docs/README.md [completed]\n(changed /srv/project/.worktrees/docs/README.md)" },
    { kind: "tool", text: "Write: /srv/project/site/index.html" },
    { kind: "tool", text: "File docs/mock.html [completed]\n[diff] docs/mock.html +10 -0\n+<html>" },
    { kind: "tool", text: `Artifact: /srv/project/docs/plan.md [completed]\n${LINK}` },
    { kind: "tool", text: "File ../../.gemini/brain/1/mock.html [completed]\n[diff] /tmp/agent-out/mock.html +10 -0\n+<html>" },
    { kind: "tool", text: "File ../../.gemini/brain/1/read-only.html [completed]\nShowing lines 1-5 of 5\n1: <html>" },
    { kind: "tool", text: "Write: /tmp/agent-out/chart.svg" },
  ];
  assert.deepEqual(collectArtifacts(entries, 0, CWD).map(a => a.path), ["/tmp/agent-out/chart.svg", "/tmp/agent-out/mock.html", "/srv/project/docs/plan.md"]);
});

test("files a turn's commands made are listed from the node's note, inside the folder too, once", () => {
  const entries = [
    { kind: "user", text: "run the coverage" },
    { kind: "tool", text: "Bash: make coverage [completed]" },
    { kind: "tool", text: "Write: /srv/project/notes.md" },
    { kind: "other", text: "(made out/coverage.pdf)\n(made notes.md)\n(made flow.svg)" },
    { kind: "other", text: "[conversation compacted]" },
  ];
  const all = collectArtifacts(entries, 0, CWD);
  assert.deepEqual(all.map(a => [a.name, a.kind, a.made, a.versions]), [
    ["coverage.pdf", "pdf", true, 1],
    ["flow.svg", "svg", true, 1],
  ]);
  assert.equal(madeFiles("[conversation compacted]", CWD), null);
  assert.equal(madeFiles("(made a.pdf)\nsomething else", CWD), null);
});

test("a note of made files groups them by kind and counts each group", () => {
  const note = ["a.png", "b.jpg", "flow.svg", "notes.md", "data.csv", "out/report.pdf", "index.html", "ship.glb", "archive.zip", "a.png"]
    .map(n => `(made ${n})`).join("\n");
  const made = madeFiles(note, CWD)!;
  assert.equal(made.files.length, 9, "a file named twice is listed once");
  assert.deepEqual(made.files[5], { path: "/srv/project/out/report.pdf", name: "report.pdf" });
  assert.deepEqual(made.groups.map(g => [g.label, g.files.map(f => f.name)]), [
    ["Images", ["a.png", "b.jpg", "flow.svg"]],
    ["Documents", ["notes.md", "data.csv"]],
    ["PDFs", ["report.pdf"]],
    ["Web pages", ["index.html"]],
    ["3D models", ["ship.glb"]],
    ["Other", ["archive.zip"]],
  ]);
  assert.equal(made.counts, "3 images, 2 documents, 1 PDF, 1 web page, 1 3D model, 1 other file");
  assert.equal(madeFiles("(made a.png)\n(made b.png)\n(made c.md)\n(made d.md)", CWD)!.counts, "2 images, 2 documents");
  assert.equal(madeGroup("x.stl"), "models");
});

test("a file the machine no longer has is gone; an offline machine marks none", () => {
  const paths = ["/srv/project/out/coverage.pdf", "/srv/project/flow.svg"];
  assert.deepEqual([...goneArtifacts(paths, [true, false])], ["/srv/project/flow.svg"]);
  assert.equal(goneArtifacts(paths, null).size, 0);
  assert.equal(goneArtifacts(paths, [false]).size, 0, "an answer for other paths says nothing");
});

test("a file inside the session's folder is read from it; one outside from its own folder", () => {
  assert.deepEqual(readPlace("/srv/project/", "/srv/project/out/a.html"), { root: "/srv/project", path: "out/a.html", inside: true });
  assert.deepEqual(readPlace("/srv/project", "/srv/project-two/a.html"), { root: "/srv/project-two", path: "a.html", inside: false });
  assert.deepEqual(readPlace("/srv/project", "/tmp/a.html"), { root: "/tmp", path: "a.html", inside: false });
  assert.equal(relativeTo("/srv/project", "/srv/project/out/a.html"), "out/a.html");
  assert.equal(relativeTo("/srv/project", "/tmp/a.html"), null);
});
