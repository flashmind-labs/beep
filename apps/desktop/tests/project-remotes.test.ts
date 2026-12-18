import test from "node:test";
import assert from "node:assert/strict";
import {
  buildSaveRequest,
  canSaveRemote,
  defaultRepoName,
  describeMachineOutcomes,
  describePushOutcome,
  editExistingRemote,
  pickMoveOrigin,
  pickRemoteHost,
  pickRemoteMode,
  startRemoteForm,
  submitLabel,
  validRemoteName,
  validRemoteUrl,
  type ProjectRemote,
} from "../src/stores/project/remotes-state.ts";
import type { Forge } from "../src/stores/addproject/newproject-state.ts";

const FORGES: Forge[] = [
  { host: "github.com", github: true, owners: ["octo", "team"], error: null },
  { host: "forge.example.com", github: false, owners: ["me"], error: null },
];

const ORIGIN: ProjectRemote = {
  name: "origin",
  url: "https://github.com/octo/widget.git",
  conflicts: [],
  machines: ["build-box"],
};

test("local projects start on origin in create mode when a forge is available", () => {
  const form = startRemoteForm("local/my-app", [], FORGES);
  assert.equal(form.name, "origin");
  assert.equal(form.mode, "create");
  assert.equal(form.host, "github.com");
  assert.equal(form.owner, "octo");
  assert.equal(form.repo, "my-app");
  assert.equal(form.push, true);
  assert.equal(canSaveRemote(form), true);
  assert.equal(submitLabel(form, [], false), "Create & add remote");
});

test("projects with origin leave remote name empty for adding another remote", () => {
  const form = startRemoteForm("octo/widget", [ORIGIN], FORGES);
  assert.equal(form.name, "");
  assert.equal(form.moveOrigin, false);
  assert.equal(canSaveRemote(form), false);

  // Typing "origin" on the way to "origin-mirror" keeps Add another remote mode active.
  const typedOrigin = { ...form, name: "origin" };
  assert.equal(typedOrigin.moveOrigin, false);
  assert.equal(pickMoveOrigin(typedOrigin, false).name, "origin");

  const moving = pickMoveOrigin(form, true);
  assert.equal(moving.moveOrigin, true);
  assert.equal(moving.name, "origin");
  const backToAdd = pickMoveOrigin(moving, false);
  assert.equal(backToAdd.moveOrigin, false);
  assert.equal(backToAdd.name, "");

  const named = { ...form, name: "mirror" };
  assert.equal(canSaveRemote(named), true);
  assert.deepEqual(buildSaveRequest(named), {
    name: "mirror",
    source: { kind: "create", host: "github.com", owner: "octo", repo: "widget", private: true },
    push: true,
  });
});

test("editing an existing remote pre-fills its URL and switches mode cleanly", () => {
  const start = startRemoteForm("octo/widget", [ORIGIN], FORGES);
  const editing = editExistingRemote(start, ORIGIN, FORGES);
  assert.equal(editing.editing, "origin");
  assert.equal(editing.name, "origin");
  assert.equal(editing.mode, "url");
  assert.equal(editing.url, ORIGIN.url);
  assert.equal(editing.push, false);
  assert.equal(submitLabel(editing, [ORIGIN], false), "Update origin");

  const createMove = pickRemoteMode(editing, FORGES, "create");
  assert.equal(createMove.push, true);
  assert.equal(submitLabel(createMove, [ORIGIN], false), "Create & move origin");

  const switched = pickRemoteHost(createMove, FORGES, "forge.example.com");
  assert.equal(switched.owner, "me");
});

test("validates remote names and URLs", () => {
  assert.equal(defaultRepoName("local/my-app"), "my-app");
  assert.equal(validRemoteName("origin"), true);
  assert.equal(validRemoteName("team/mirror"), true);
  assert.equal(validRemoteName(""), false);
  assert.equal(validRemoteName("-bad"), false);
  assert.equal(validRemoteName("bad..name"), false);

  assert.equal(validRemoteUrl("https://github.com/org/repo.git"), true);
  assert.equal(validRemoteUrl("git@forge.example.com:org/repo.git"), true);
  assert.equal(validRemoteUrl("org/repo"), true);
  assert.equal(validRemoteUrl("not a url"), false);
});

test("formats machine and push outcomes", () => {
  assert.deepEqual(
    describeMachineOutcomes([
      { machine: "box-a", status: "updated", message: null },
      { machine: "box-b", status: "pending_offline", message: null },
      { machine: "box-c", status: "failed", message: "Not a git repository" },
    ]),
    [
      "Updated on box-a.",
      "Queued for box-b when back online.",
      "box-c: Not a git repository",
    ],
  );

  assert.deepEqual(describePushOutcome({ kind: "pushed", machine: "box-a", branch: "main" }), {
    tone: "ok",
    text: "Pushed main from box-a.",
  });
  assert.deepEqual(describePushOutcome({ kind: "empty_repo" }), {
    tone: "muted",
    text: "No commits yet, so nothing was pushed.",
  });
  assert.deepEqual(describePushOutcome({ kind: "failed", machine: "box-a", message: "denied" }), {
    tone: "bad",
    text: "Remote saved, but push from box-a failed: denied",
  });
});
