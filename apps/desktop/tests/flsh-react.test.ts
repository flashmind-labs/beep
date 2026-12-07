import test from "node:test";
import assert from "node:assert/strict";
import { createElement } from "react";
import { EMPTY, routingCatalog, type FlshSettings } from "../src/stores/settings/flsh-state.ts";
import { startDom } from "./start-react-env.ts";

test("flsh settings keep edits and focus during save, and each part saves alone", async () => {
  let saved: FlshSettings = { ...EMPTY }, finish: () => void = () => {}, submitted: unknown = null, reads = 0;
  const { dom, close } = startDom(async (cmd, args) => {
    if (cmd === "flsh_settings_get") { reads++; return saved; }
    if (cmd === "flsh_settings_save") { submitted = args.settings; return new Promise<void>(resolve => { finish = resolve; }); }
    if (cmd === "flsh_openrouter_model_providers") {
      return [
        { tag: "google-vertex/global", provider_name: "Google", quantization: "unknown", prompt_price: "0.000004", completion_price: "0.00002", cache_read_price: "0.0000002", status: 0 },
        { tag: "amazon-bedrock", provider_name: "Amazon Bedrock", quantization: "unknown", prompt_price: "0.000004", completion_price: "0.00002", cache_read_price: "0.0000002", status: 0 },
      ];
    }
    return null;
  });
  const { act, render, fireEvent, waitFor, cleanup, within } = await import("@testing-library/react");
  const { FlshCompactView, RoutingView } = await import("../src/screens/settings/flsh-view.tsx");
  const { invoke } = await import("../src/ui/tauri.ts");
  const { flshPanel } = await import("../src/stores/settings/flsh.ts");
  const panel = flshPanel(invoke);
  const catalog = routingCatalog([], []);
  try {
    // The flsh part: idle timeout and auto-compact.
    const view = render(createElement(FlshCompactView, { panel }));
    await waitFor(() => assert.ok(view.getByLabelText("Auto-compact threshold")));
    const input = view.getByLabelText("Auto-compact threshold") as HTMLInputElement;
    fireEvent.change(view.getByLabelText("Stream idle timeout (seconds)"), { target: { value: "120" } });
    input.focus();
    fireEvent.change(input, { target: { value: "300k" } });
    input.setSelectionRange(1, 3);
    fireEvent.click(view.getByRole("button", { name: "Save" }));
    assert.deepEqual(submitted, { ...EMPTY, stream_idle_timeout_secs: 120, autocompact: { enabled: true, tokens: 300000 } });
    fireEvent.change(input, { target: { value: "400k" } });
    input.setSelectionRange(1, 3);
    saved = { ...EMPTY, stream_idle_timeout_secs: 120, autocompact: { enabled: true, tokens: 300000 } };
    await act(async () => { finish(); await Promise.resolve(); });
    await waitFor(() => assert.equal((view.getByLabelText("Auto-compact threshold") as HTMLInputElement).value, "400k"));
    assert.equal(view.getByLabelText("Auto-compact threshold"), input);
    assert.equal(dom.window.document.activeElement, input);
    assert.equal(input.selectionStart, 1); assert.equal(input.selectionEnd, 3);
    view.unmount();
    const reopened = render(createElement(FlshCompactView, { panel }));
    assert.equal((reopened.getByLabelText("Auto-compact threshold") as HTMLInputElement).value, "400k");
    assert.equal(reads, 2, "remount reuses the loaded state");
    fireEvent.click(reopened.getByRole("button", { name: "Discard" }));
    assert.equal((reopened.getByLabelText("Auto-compact threshold") as HTMLInputElement).value, "300000");
    // A compact model takes no vendor wildcard, and the problem stays in this part.
    fireEvent.click(reopened.getByRole("button", { name: "Add model" }));
    fireEvent.click(reopened.getByRole("button", { name: /Model 1/ }));
    fireEvent.change(reopened.getByLabelText("Search Model 1"), { target: { value: "openrouter:deepseek/*" } });
    fireEvent.click(reopened.getByRole("option", { name: /openrouter:deepseek\/\*/ }));
    assert.match(reopened.container.textContent ?? "", /whole vendor/);
    assert.equal((reopened.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled, true);
    reopened.unmount();

    // The routing part carries no compaction, and its save keeps the saved flsh part.
    const routing = render(createElement(RoutingView, { panel, catalog }));
    assert.equal(routing.queryByLabelText("Auto-compact threshold"), null);
    assert.equal(routing.queryByLabelText("Stream idle timeout (seconds)"), null);
    fireEvent.click(routing.getByRole("button", { name: "Add model" }));
    assert.equal(routing.queryByLabelText("Auto-compact for model 1"), null);
    fireEvent.click(routing.getByRole("button", { name: /Model 1/ }));
    fireEvent.change(routing.getByLabelText("Search Model 1"), { target: { value: "openrouter:vendor/fp4-only" } });
    fireEvent.click(routing.getByRole("option", { name: /openrouter:vendor\/fp4-only/ }));
    fireEvent.click(within(routing.getByRole("group", { name: "Quantizations for model 1" })).getByRole("button", { name: "Custom" }));
    fireEvent.click(within(routing.getByRole("group", { name: "Allowed quantizations for model 1" })).getByRole("button", { name: "fp4" }));
    fireEvent.click(routing.getByRole("button", { name: /Allowed providers for model 1/ }));
    await waitFor(() => assert.ok(routing.getByRole("checkbox", { name: /Google/ })));
    fireEvent.click(routing.getByRole("checkbox", { name: /Google/ }));
    // The open provider list hides the rest of the page from the accessibility tree.
    fireEvent.click(routing.getByRole("button", { name: "Save", hidden: true }));
    assert.deepEqual(submitted, { ...saved, models: [{ model: "openrouter:vendor/fp4-only", inherits_compaction: true, enabled: true, tokens: null, quantizations: ["fp4"], only: ["google-vertex/global"] }] });
    await act(async () => { finish(); await Promise.resolve(); });

    // The unsaved flsh edit above does not leak into a routing save, nor the routing one into a flsh save.
    saved = { ...saved, models: [{ model: "openrouter:vendor/fp4-only", inherits_compaction: true, enabled: true, tokens: null, quantizations: ["fp4"], only: ["google-vertex/global"] }] };
    routing.unmount();

    // Allow unknown for vendors writes openrouter:<vendor>/* rules.
    saved = { ...EMPTY, quantizations: ["fp8"] };
    const wildcardView = render(createElement(RoutingView, { panel: flshPanel(invoke), catalog }));
    await waitFor(() => assert.ok(wildcardView.getByRole("group", { name: "Vendors allowed unknown quantization" })));
    fireEvent.click(within(wildcardView.getByRole("group", { name: "Vendors allowed unknown quantization" })).getByRole("button", { name: "openai" }));
    fireEvent.click(wildcardView.getByRole("button", { name: "Add model" }));
    fireEvent.click(wildcardView.getByRole("button", { name: /Model 1/ }));
    fireEvent.change(wildcardView.getByLabelText("Search Model 1"), { target: { value: "openrouter:deepseek/*" } });
    fireEvent.click(wildcardView.getByRole("option", { name: /openrouter:deepseek\/\*/ }));
    fireEvent.click(within(wildcardView.getByRole("group", { name: "Quantizations for model 1" })).getByRole("button", { name: "Custom" }));
    fireEvent.click(within(wildcardView.getByRole("group", { name: "Allowed quantizations for model 1" })).getByRole("button", { name: "bf16" }));
    fireEvent.click(wildcardView.getByRole("button", { name: "Save" }));
    assert.deepEqual(submitted, {
      ...saved,
      models: [
        { model: "openrouter:deepseek/*", inherits_compaction: true, enabled: true, tokens: null, quantizations: ["bf16"], only: null },
        { model: "openrouter:openai/*", inherits_compaction: true, enabled: true, tokens: null, quantizations: ["unknown"], only: null },
      ],
    });
    await act(async () => { finish(); await Promise.resolve(); });
  } finally {
    cleanup();
    close();
  }
});
