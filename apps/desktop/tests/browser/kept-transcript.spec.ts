import { expect, test, type Page } from "@playwright/test";
import { exampleSession, openDesktop } from "./harness.ts";

const running = exampleSession();
const cursor = { start: 0, next: 2, fingerprint: "kept" };

const calls = (page: Page, command: string) => page.evaluate(name => window.__navigation.calls().filter(call => call.command === name).map(call => call.args), command);

test("a deleted session's kept log is not drawn again", async ({ page }) => {
  const ended = { ...running, title: "First notification", status: "ended", question: null };
  await openDesktop(page, false, { agent_deletable: true, agent_delete: null, center_home: { machines: [], projects: [], running: [ended], needs_you: [] } });
  const body = page.locator("#agbody");
  await page.evaluate(session => window.__navigation.open({ agent: session }), ended);
  await expect(body).toHaveCount(1);
  await body.evaluate(b => { b.dataset.kept = "old"; });
  await page.evaluate(session => window.__navigation.open({ agent: session }), { ...ended, id: "notice-two" });
  await expect(body).not.toHaveAttribute("data-kept", "old");

  await page.evaluate(() => window.__navigation.open("home"));
  await page.locator(".cwin").getByText("First notification").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Delete" }).click();
  await expect.poll(() => calls(page, "agent_delete")).toHaveLength(1);

  await page.evaluate(session => window.__navigation.open({ agent: session }), ended);
  await expect(body).toHaveCount(1);
  await expect(body).not.toHaveAttribute("data-kept", "old");
});

test("an evicted session drops its stale kept log, reloads from disk and resumes from its cursor", async ({ page }) => {
  await openDesktop(page, false, { agent_sessions: [] });
  await page.evaluate(kept => {
    const invoke = window.__TAURI__.core.invoke;
    const huge = "x".repeat(33 * 1024 * 1024);
    let evicted = false;
    window.__navigation.hold("agent_follow");
    window.__TAURI__.core.invoke = async <T>(command: string, args: Record<string, unknown> = {}) => {
      if (command === "transcript_kept" && args.session === "notice-one") {
        if (!evicted) return null as T;
        const base = await invoke<Record<string, unknown>>("agent_view", { session: "notice-one" });
        return {
          page: {
            ...base,
            session: { ...(base.session as object), status: "idle", last_activity: 2 },
            entries: [{ kind: "user", text: "First question" }, { kind: "assistant", text: "Finished answer" }],
            earlier: 0,
          },
          cursor: kept,
        } as T;
      }

      if (command !== "agent_follow") return invoke<T>(command, args);
      const channel = args.onEvent as { onmessage(value: unknown): void };
      const base = await invoke<Record<string, unknown>>("agent_view", { session: args.session });

      if (args.session === "notice-two") {
        evicted = true;
        channel.onmessage({
          kind: "snapshot",
          resumed: false,
          cursor: { start: 0, next: 1, fingerprint: "two" },
          page: { ...base, entries: [{ kind: "user", text: "Other session", pad: huge }], earlier: 0 },
          modes: null,
          tasks: [],
        });
        return invoke<T>(command, args);
      }

      if (!evicted) {
        channel.onmessage({
          kind: "snapshot",
          resumed: false,
          cursor: { start: 0, next: 1, fingerprint: "0" },
          page: { ...base, session: { ...(base.session as object), status: "working" }, entries: [{ kind: "user", text: "First question" }], earlier: 0 },
          modes: null,
          tasks: [],
        });
      }

      return invoke<T>(command, args);
    };
  }, cursor);

  await page.evaluate(session => window.__navigation.open({ agent: session }), running);
  await expect(page.locator("#agbody")).toContainText("First question");
  await expect(page.getByRole("button", { name: "Stop" })).toBeVisible();

  await page.evaluate(session => window.__navigation.open({ agent: session }), { ...running, id: "notice-two" });
  await expect(page.locator("#agbody")).toContainText("Other session");
  await expect.poll(() => calls(page, "agent_unfollow")).toHaveLength(1);

  // Reopening while the listing still says working reloads the finished disk page and resumes deltas from its cursor.
  await page.evaluate(session => window.__navigation.open({ agent: session }), running);
  await expect(page.locator("#agbody")).toContainText("Finished answer");
  await expect(page.getByRole("button", { name: "Stop" })).toHaveCount(0);

  const follows = (await calls(page, "agent_follow")).filter(args => args.session === "notice-one");
  expect(follows).toHaveLength(2);
  expect(follows[1].after).toEqual(cursor);
  expect((await calls(page, "agent_view")).filter(args => "last" in args)).toHaveLength(0);
});
