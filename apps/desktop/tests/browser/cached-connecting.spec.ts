import { expect, test } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const agent = { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Fix the build script", cwd: "/srv/project", status: "working", doing: null, started_at: 1, last_activity: 1, external: false } as const;

test("a session drawn from what was kept says it is connecting until the first live update", async ({ page }) => {
  await openDesktop(page);
  await page.evaluate(() => {
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args: Record<string, unknown> = {}) => {
      if (command === "transcript_kept") {
        const base = await invoke<Record<string, unknown>>("agent_view", { session: "notice-one" });
        return { page: { ...base, entries: [{ kind: "user", text: "Kept question" }, { kind: "assistant", text: "Kept answer" }], earlier: 0 }, cursor: { start: 0, next: 2, fingerprint: "kept" } } as T;
      }

      if (command !== "agent_follow") return invoke<T>(command, args);
      const channel = args.onEvent as { onmessage(value: unknown): void };
      const base = await invoke<Record<string, unknown>>("agent_view", { session: "notice-one" });
      Reflect.set(window, "live", () => channel.onmessage({ kind: "delta", resumed: false, cursor: { start: 0, next: 3, fingerprint: "kept" }, page: { ...base, entries: [{ kind: "assistant", text: "Live answer" }], earlier: 2 }, modes: null, tasks: [] }));
      return new Promise<T>(() => {});
    };
  });

  await page.evaluate(session => window.__navigation.open({ agent: session }), agent);
  const body = page.locator("#agbody");
  await expect(body).toContainText("Kept answer");
  await expect(body.getByText("Connecting to build-box...")).toBeVisible();

  await page.evaluate(() => (Reflect.get(window, "live") as () => void)());
  await expect(body).toContainText("Live answer");
  await expect(body.getByText("Connecting to build-box...")).toHaveCount(0);
});
