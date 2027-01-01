import { defineConfig } from "@playwright/test";

const executablePath = process.env.CHROMIUM_BIN;

export default defineConfig({
  testDir: "./tests/browser",
  fullyParallel: true,
  forbidOnly: Boolean(process.env.CI),
  retries: 0,
  // Screenshots are never committed: a machine records its own on the first run.
  updateSnapshots: "missing",
  use: {
    browserName: "chromium",
    viewport: { width: 1280, height: 900 },
    launchOptions: executablePath ? { executablePath } : {},
    // A trace costs each test a third more time: `TRACE=1` keeps those of failed tests.
    trace: process.env.TRACE ? "retain-on-failure" : "off",
  },
  projects: [
    { name: "macOS", use: { userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 Chrome/145.0.0.0 Safari/537.36" } },
    {
      name: "Windows",
      // Repeat flows that exercise Windows-specific shortcuts or controls.
      grep: /@windows/,
      use: { userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/145.0.0.0 Safari/537.36" },
    },
    // Input and selection in WebKit, the engine of the app on macOS, iOS and Linux.
    { name: "WebKit", testMatch: /(?:reply-pagination|agentpicker-react|cursor-skin|file-editor|sheet-editor|image-attachments|attach-draw|terminal|selection-feedback|device-react|compose-pills|zoom-focus-chat|web-preview|web-back|web-real)\.spec\.ts/, use: { browserName: "webkit" } },
  ],
});
