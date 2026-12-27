import { expect, test, type Page } from "@playwright/test";
import { openDesktop } from "./harness.ts";

const key = (provider: string) => ({ id: `k-${provider}`, kind: "api_key", provider, last4: "1234", account: null, env_var: provider.toUpperCase(), created_at: 1 });
const settings = { provider: null, openai_voice: null, gemini_model: null, gemini_voice: null, elevenlabs_agent: null, elevenlabs_voice: null };
const responses = {
  settings: { name: "build-box", version: "0.1", autostart: false, agent_notices: false },
  list_credentials: [key("openai"), key("elevenlabs")],
  voice_settings_get: settings,
  dictation_settings_get: { enabled: false, model: null },
  voice_elevenlabs_voices: [{ id: "v1", name: "Rachel", previewUrl: "https://example.test/rachel.mp3" }, { id: "v2", name: "Adam", previewUrl: null }],
  voice_gemini_models: [{ id: "gemini-live-a", name: "Gemini Live A" }],
};

async function openVoice(page: Page) {
  await openDesktop(page, false, responses);
  await page.locator("#side").getByRole("button", { name: "Settings", exact: true }).click();
  const sheet = page.getByRole("dialog", { name: "Settings" });
  await sheet.getByRole("button", { name: "Voice", exact: true }).click();
  return sheet;
}

const saves = (page: Page) => page.evaluate(() => window.__navigation.calls().filter(call => call.command === "voice_settings_save").map(call => call.args));

test("the voice page picks a provider and voice, and marks a missing key", async ({ page }) => {
  const sheet = await openVoice(page);
  await expect(sheet.getByRole("button", { name: "OpenAI voice" })).toBeVisible();
  expect(await sheet.locator("#set-voice").ariaSnapshot()).toMatchSnapshot("voice-settings.txt");

  await sheet.getByRole("button", { name: "Provider" }).click();
  await expect(page.getByRole("menuitemradio", { name: "Gemini No key" })).toBeVisible();
  await page.getByRole("menuitemradio", { name: "Gemini No key" }).click();
  await expect(sheet.getByText("No key")).toBeVisible();
  await sheet.getByRole("button", { name: "Open Keys" }).click();
  await expect(sheet.locator('[data-goto="creds"]')).toHaveAttribute("aria-current", "true");
  expect((await saves(page)).at(-1)).toMatchObject({ settings: { provider: "gemini" } });
});

test("ElevenLabs creates its agent once and previews a voice", async ({ page }) => {
  const sheet = await openVoice(page);
  await page.evaluate(() => { window.__navigation.respond("voice_create_agent", "agent_42"); });
  await sheet.getByRole("button", { name: "Provider" }).click();
  await page.getByRole("menuitemradio", { name: "ElevenLabs" }).click();
  await expect(sheet.getByText('Creates a "Beep voice" agent in your ElevenLabs account.')).toBeVisible();
  await page.evaluate(() => window.__navigation.respond("voice_settings_get", { provider: "elevenlabs", openai_voice: null, gemini_model: null, gemini_voice: null, elevenlabs_agent: "agent_42", elevenlabs_voice: null }));
  await sheet.getByRole("button", { name: "Create agent" }).click();
  await expect(sheet.getByText("agent_42")).toBeVisible();
  await expect(sheet.getByRole("button", { name: "Create agent" })).toHaveCount(0);
  await expect(sheet.getByRole("button", { name: "Play preview" })).toHaveCount(0);

  await sheet.getByRole("button", { name: "ElevenLabs voice" }).click();
  await page.getByRole("menuitemradio", { name: "Rachel" }).click();
  await expect(sheet.getByRole("button", { name: "Play preview" })).toBeVisible();
  expect((await saves(page)).at(-1)).toMatchObject({ settings: { elevenlabs_agent: "agent_42", elevenlabs_voice: "v1" } });
});
