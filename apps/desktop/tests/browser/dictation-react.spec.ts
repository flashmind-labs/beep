import { expect, test, type Page } from "@playwright/test";
import { openDesktop, openExample, openStartForm, projectName, sessionSettled } from "./harness.ts";

const hosts = [{ machine_id: "build-box", machine_name: "build-box", agents: ["codex", "claude"], workspace: "/srv/project", home: "/path/to/work", capabilities: [] }];

/// A microphone that plays a tone, and a dictation the test speaks into with `window.say(event)`.
/// Its sound is what `window.hear(level)` gives: a tenth of a second at that level.
async function fakeDictation(page: Page) {
  await page.evaluate(() => {
    navigator.mediaDevices.getUserMedia = async () => {
      const context = new AudioContext(), tone = context.createOscillator(), out = context.createMediaStreamDestination();
      tone.connect(out);
      tone.start();
      return out.stream;
    };
    const processor = AudioContext.prototype.createScriptProcessor;
    AudioContext.prototype.createScriptProcessor = function (...args) {
      const node = processor.apply(this, args), rate = this.sampleRate;
      Object.defineProperty(node, "onaudioprocess", {
        set(heard: (event: unknown) => void) {
          Reflect.set(window, "hear", (level: number) => heard({ inputBuffer: { getChannelData: () => new Float32Array(rate / 10).fill(level) } }));
        },
      });
      return node;
    };
    const invoke = window.__TAURI__.core.invoke;
    window.__TAURI__.core.invoke = async <T>(command: string, args?: Record<string, unknown>) => {
      if (command !== "dictation_start") return invoke<T>(command, args);
      const channel = args?.onEvent;
      if (typeof channel !== "object" || channel === null || !("onmessage" in channel)) throw new Error("no channel");
      Reflect.set(window, "say", (event: unknown) => { if (typeof channel.onmessage === "function") channel.onmessage(event); });
      await invoke(command, args);
      return "6f1d3b7e-6c55-4c1a-9a0e-3d2f1b0c9a11" as T;
    };
  });
}

test("on plain HTTP the mic button says what it needs", async ({ page }) => {
  await page.addInitScript(() => Object.defineProperty(window, "isSecureContext", { value: false }));
  await openDesktop(page, false, { agent_hosts: hosts, dictation_settings_get: { enabled: true, model: null } });
  await openStartForm(page);
  await page.getByRole("button", { name: "Dictate prompt" }).click();
  await expect(page.getByRole("status").filter({ hasText: "The microphone needs HTTPS or localhost." })).toBeVisible();
  expect(await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "dictation_start" || call.command === "dictation_mic_enter"))).toEqual([]);
});

test("the start composer writes what is said at the caret and stops on the mic", async ({ page }) => {
  await openDesktop(page, false, { agent_hosts: hosts, dictation_settings_get: { enabled: true, model: null } });
  await fakeDictation(page);
  await openStartForm(page);
  const box = page.locator("#agbox");
  const input = page.locator("#agprompt");
  await input.fill("Please ");
  const resting = (await box.boundingBox())!.height;
  const mic = page.getByRole("button", { name: "Dictate prompt" });
  await mic.click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "dictation_start" && call.args.model === null))).toBe(true);
  await page.evaluate(() => {
    const say = Reflect.get(window, "say");
    if (typeof say !== "function") throw new Error("not started");
    say({ kind: "ready" });
    say({ kind: "transcript", committed: "", partial: "fix the" });
    say({ kind: "transcript", committed: "fix the login", partial: "crash" });
  });
  await expect(input).toHaveValue("Please fix the login crash");
  await expect(page.locator(".dict-status.listening")).toBeVisible();
  await expect.poll(async () => (await box.boundingBox())?.height ?? 0).toBeGreaterThan(resting + 25);
  const hear = (level: number) => page.evaluate(level => { const hear = Reflect.get(window, "hear"); if (typeof hear === "function") hear(level); }, level);
  /// The sound sent so far, as the tenths of a second and last level of each chunk, and the stop.
  const sent = () => page.evaluate(() => window.__navigation.calls().flatMap(call => {
    if (call.command === "dictation_stop") return ["stop"];
    if (call.command !== "dictation_audio") return [];
    const bytes = Uint8Array.from(atob(String(call.args.pcmBase64)), c => c.charCodeAt(0));
    return [`${Math.round(bytes.length / 3200)} at ${(new DataView(bytes.buffer).getInt16(bytes.length - 2, true) / 32767).toFixed(1)}`];
  }));
  // While a chunk is on its way, what comes waits and then goes as one, before the stop.
  await page.evaluate(() => window.__navigation.hold("dictation_audio"));
  await expect.poll(() => page.evaluate(() => typeof Reflect.get(window, "hear"))).toBe("function");
  for (const level of [0.1, 0.2, 0.3]) await hear(level);
  expect(await sent()).toEqual(["1 at 0.1"]);
  await page.getByRole("button", { name: "Stop dictation (Esc cancels)" }).click();
  await expect(page.locator(".dict-status.listening")).toBeHidden();
  expect(await sent()).toEqual(["1 at 0.1"]);
  await page.evaluate(() => window.__navigation.release("dictation_audio"));
  await expect.poll(sent).toEqual(["1 at 0.1", "2 at 0.3", "stop"]);
  await page.evaluate(() => { const say = Reflect.get(window, "say"); if (typeof say === "function") say({ kind: "done", nothing_heard: false }); });
  await expect(page.getByRole("button", { name: "Dictate prompt" })).toBeEnabled();
  await expect(input).toHaveValue("Please fix the login crash");
  await expect.poll(async () => Math.abs(((await box.boundingBox())?.height ?? 999) - resting)).toBeLessThan(2);
});

test("a provider error shows beside the field and nothing is written", async ({ page }) => {
  await openDesktop(page, false, { agent_hosts: hosts, dictation_settings_get: { enabled: true, model: null } });
  await fakeDictation(page);
  await openStartForm(page);
  await page.getByRole("button", { name: "Dictate prompt" }).click();
  await expect.poll(() => page.evaluate(() => typeof Reflect.get(window, "say") === "function")).toBe(true);
  await page.evaluate(() => { const say = Reflect.get(window, "say"); if (typeof say === "function") say({ kind: "error", message: "Add your ElevenLabs API key in Settings first." }); });
  await expect(page.locator(".dict-status.error")).toHaveText("Add your ElevenLabs API key in Settings first.");
  await expect(page.locator("#agprompt")).toHaveValue("");
});

test("holding Option on screen runs push-to-talk and stops on release, while taps and combos do not", async ({ page }) => {
  await page.clock.install();
  // A project window has a second input beside the session: the filter over its sessions.
  await openDesktop(page, false, { agent_hosts: hosts, dictation_settings_get: { enabled: true, model: null }, center_window_alone: { kind: "project", project: projectName } });
  await fakeDictation(page);
  await openExample(page, { title: "Example" });
  await sessionSettled(page);

  const input = page.locator("#agmsg");
  await expect(input).toBeVisible();
  // Blur the composer to verify holding Option works anywhere on the session screen.
  await input.evaluate((el: HTMLTextAreaElement) => el.blur());

  // Quick tap of Option (< 220 ms) never starts dictation.
  await page.keyboard.down("Alt");
  await page.clock.runFor(60);
  await page.keyboard.up("Alt");
  await page.clock.runFor(260);
  expect(await page.evaluate(() => window.__navigation.calls().some(call => call.command === "dictation_start"))).toBe(false);

  // Holding Option while another input has focus leaves it alone.
  const filter = page.getByRole("searchbox", { name: "Filter sessions" });
  await filter.focus();
  await page.keyboard.down("Alt");
  await page.clock.runFor(300);
  await page.keyboard.up("Alt");
  expect(await page.evaluate(() => window.__navigation.calls().some(call => call.command === "dictation_start"))).toBe(false);
  await filter.evaluate((el: HTMLInputElement) => el.blur());

  // Holding Option alone on the session screen focuses the composer, listens, and stops on release.
  await page.keyboard.down("Alt");
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "dictation_start"))).toBe(true);
  await expect(input).toBeFocused();
  await page.evaluate(() => {
    const say = Reflect.get(window, "say");
    if (typeof say === "function") {
      say({ kind: "ready" });
      say({ kind: "transcript", committed: "push to talk works", partial: "" });
    }
  });
  await expect(input).toHaveValue("push to talk works");
  expect(await page.evaluate(() => window.__navigation.calls().some(call => call.command === "dictation_stop"))).toBe(false);

  await page.keyboard.up("Alt");
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "dictation_stop"))).toBe(true);
  await page.evaluate(() => { const say = Reflect.get(window, "say"); if (typeof say === "function") say({ kind: "done", nothing_heard: false }); });
  await expect(page.getByRole("button", { name: "Dictate prompt" })).toBeEnabled();
  await expect(input).toHaveValue("push to talk works");
});

test("holding Option in Settings does not dictate into the session behind it", async ({ page }) => {
  await openDesktop(page, false, { agent_hosts: hosts, dictation_settings_get: { enabled: true, model: null }, settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false }, list_machines: [] });
  await fakeDictation(page);
  await openExample(page, { title: "Example" });
  await sessionSettled(page);
  await page.keyboard.press("Meta+,");
  const settings = page.getByRole("dialog", { name: "Settings" });
  // Out of the search field, which keeps the key for itself.
  await settings.getByRole("button", { name: "Appearance", exact: true }).click();

  await page.clock.install();
  await page.keyboard.down("Alt");
  await page.clock.runFor(300);
  await page.keyboard.up("Alt");
  expect(await page.evaluate(() => window.__navigation.calls().some(call => call.command === "dictation_start"))).toBe(false);
  await expect(page.locator("#agmsg")).not.toBeFocused();
});

test("pauses playing audio before opening the mic and resumes it only after leaving call mode", async ({ page }) => {
  await openDesktop(page, false, { agent_hosts: hosts, dictation_settings_get: { enabled: true, model: null } });
  await fakeDictation(page);
  await openStartForm(page);

  await page.evaluate(() => {
    const events: string[] = [];
    Reflect.set(window, "audioEvents", events);

    const makeTrack = (id: string, initiallyPaused: boolean) => {
      const audio = document.createElement("audio");
      audio.id = id;
      let isPaused = initiallyPaused;
      Object.defineProperty(audio, "paused", { get: () => isPaused });
      Object.defineProperty(audio, "ended", { get: () => false });
      audio.pause = () => {
        isPaused = true;
        events.push(`${id}:pause`);
      };
      audio.play = async () => {
        isPaused = false;
        events.push(`${id}:play`);
      };
      document.body.append(audio);
    };

    makeTrack("music-playing", false);
    makeTrack("music-already-paused", true);

    const getUserMedia = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
    navigator.mediaDevices.getUserMedia = async constraints => {
      events.push("mic:open");
      return getUserMedia(constraints);
    };

    window.__navigation.hold("dictation_mic_leave");
  });

  await page.getByRole("button", { name: "Dictate prompt" }).click();
  await expect.poll(() => page.evaluate(() => typeof Reflect.get(window, "say") === "function")).toBe(true);

  const startOrder = await page.evaluate(() => ({
    events: Reflect.get(window, "audioEvents") as string[],
    enterArgs: window.__navigation.calls().find(call => call.command === "dictation_mic_enter")?.args ?? null,
    callNames: window.__navigation.calls().map(call => call.command),
  }));
  expect(startOrder.events).toEqual(["music-playing:pause", "mic:open"]);
  expect(startOrder.enterArgs).toEqual({ pagePaused: true });
  expect(startOrder.callNames.indexOf("dictation_mic_enter")).toBeLessThan(startOrder.callNames.indexOf("dictation_start"));

  await page.evaluate(() => {
    const say = Reflect.get(window, "say");
    if (typeof say === "function") {
      say({ kind: "ready" });
      say({ kind: "transcript", committed: "hello", partial: "" });
    }
  });

  await page.getByRole("button", { name: "Stop dictation (Esc cancels)" }).click();
  await expect.poll(() => page.evaluate(() => window.__navigation.calls().some(call => call.command === "dictation_mic_leave"))).toBe(true);

  // While headphones are still in call mode (`dictation_mic_leave` held), music remains paused.
  expect(await page.evaluate(() => Reflect.get(window, "audioEvents"))).toEqual(["music-playing:pause", "mic:open"]);

  // Once the output device returns to non-call mode, only the track dictation paused resumes.
  await page.evaluate(() => window.__navigation.release("dictation_mic_leave"));
  await expect.poll(() => page.evaluate(() => Reflect.get(window, "audioEvents"))).toEqual([
    "music-playing:pause",
    "mic:open",
    "music-playing:play",
  ]);
});
