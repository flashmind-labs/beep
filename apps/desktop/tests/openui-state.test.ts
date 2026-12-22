import test from "node:test";
import assert from "node:assert/strict";
import { formatOpenUiForm, parseOpenUi } from "../src/ui/openui-state.ts";

test("parseOpenUi resolves forward references, charts, tables, and actions", () => {
  const source = [
    "root = Stack([head, metrics, chart, table, acts])",
    'head = Heading("Release check", "3 targets")',
    "metrics = Grid([m1])",
    'm1 = Stat("Tests", "418 / 419", "1 flaky", "warn")',
    'chart = BarChart("Latency", [Bar("markdown.rs", 7.1, 4.2, "ok")])',
    'table = Table(["Crate", "Delta"], [["markdown.rs", "-41%"]])',
    "acts = Actions([b1])",
    'b1 = Button("Cut release", @ToAssistant("Cut patch release 0.14.2"), "primary")',
  ].join("\n");

  const parsed = parseOpenUi(source);
  assert.equal(parsed.errors.length, 0);
  assert.equal(parsed.root?.kind, "stack");
  if (parsed.root?.kind !== "stack") return;
  assert.equal(parsed.root.children.length, 5);
  assert.deepEqual(parsed.root.children[0], { kind: "heading", title: "Release check", subtitle: "3 targets" });
  assert.equal(parsed.root.children[2].kind, "barchart");
  assert.equal(parsed.root.children[3].kind, "table");
  assert.equal(parsed.root.children[4].kind, "actions");
  if (parsed.root.children[4].kind === "actions") {
    assert.deepEqual(parsed.root.children[4].buttons[0], {
      kind: "button",
      label: "Cut release",
      prompt: "Cut patch release 0.14.2",
      variant: "primary",
    });
  }
});

test("parseOpenUi handles progressive streaming lines and cycles safely", () => {
  const partial = [
    "root = Stack([head, missingYet])",
    'head = Heading("Streaming',
  ].join("\n");
  const parsed = parseOpenUi(partial);
  assert.equal(parsed.root?.kind, "stack");
  if (parsed.root?.kind === "stack") {
    assert.equal(parsed.root.children.length, 1);
    assert.deepEqual(parsed.root.children[0], { kind: "heading", title: "Streaming", subtitle: null });
  }

  const cyclic = [
    "root = Stack([a])",
    "a = Card([b])",
    "b = Card([a])",
  ].join("\n");
  const safe = parseOpenUi(cyclic);
  assert.equal(safe.root?.kind, "stack");
});

test("parseOpenUi supports OpenUI 1.0 Form, FormControl, and SelectItem syntax", () => {
  const source = [
    'root = Form("signup", acts, [f1, f2])',
    'acts = Buttons([Button("Create account", @ToAssistant("Sign up"), "primary")])',
    'f1 = FormControl("Name", Input("name", "ignored", "Ada", "Your name", {required: true}))',
    'f2 = Select("plan", "Plan", [SelectItem("free", "Free"), SelectItem("pro", "Pro")], "Pro")',
  ].join("\n");
  const parsed = parseOpenUi(source);
  assert.equal(parsed.root?.kind, "form");
  if (parsed.root?.kind !== "form") return;
  assert.equal(parsed.root.submitLabel, "Create account");
  assert.equal(parsed.root.fields.length, 2);
  assert.equal(parsed.root.fields[0].label, "Name");
  assert.deepEqual(parsed.root.fields[1], {
    kind: "select",
    name: "plan",
    label: "Plan",
    options: ["Free", "Pro"],
    defaultValue: "Pro",
  });
  assert.equal(formatOpenUiForm("rollout", { target: "canary", rollback: true }), "Form rollout:\n- target: canary\n- rollback: yes");
});

test("parseOpenUi stops expanding statements that name each other many times", () => {
  const many = (name: string) => Array(100).fill(name).join(", ");
  const source = [
    `root = Stack([${many("a")}])`,
    `a = Stack([${many("b")}])`,
    `b = Stack([${many("c")}])`,
    `c = Stack([${many("d")}])`,
    'd = Text("x")',
  ].join("\n");
  const started = performance.now();
  assert.equal(parseOpenUi(source).root?.kind, "stack");
  assert.ok(performance.now() - started < 1000);
});
