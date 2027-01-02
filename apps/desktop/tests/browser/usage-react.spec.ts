import { expect, test } from "@playwright/test";
import { asPhone, openDesktop } from "./harness.ts";

test("usage updates retain the open popover", async ({ page }) => {
  const spend = { cost_usd: 2 };
  const period = { total: spend, tokens: 0, projects: [spend], harnesses: [] };
  const usage = { limits: [{ agent: "codex", account: null, plan: "pro", machine_name: "Build box", as_of: 0, windows: [{ minutes: 300, used_percent: 20, resets_at: null, scope: null }] }], today: period, week: period, month: period };
  await openDesktop(page, false, {
    usage_get: usage, settings: { name: "Build box (2)", mesh_name: "Build box" },
    agent_profile_identity: { email: "personal@example.test", plan: "pro" },
  });
  const button = page.getByRole("button", { name: /Codex/ });
  await expect(button.locator(".us-plan")).toHaveAttribute("title", /personal@example\.test/);
  await expect(button).toHaveAccessibleName(/personal@example.test/);
  await button.click();
  const pop = page.getByRole("dialog", { name: "Plan usage and cost" });
  await expect(pop.getByText("personal@example.test")).toBeVisible();
  await expect(pop.getByRole("heading")).toContainText("ChatGPT Pro");
  await pop.evaluate(element => { element.dataset.identity = "kept"; });
  const next = { ...usage, limits: [{ ...usage.limits[0], windows: [{ ...usage.limits[0].windows[0], used_percent: 35 }] }] };
  await page.evaluate(value => { window.__navigation.respond("usage_get", value); window.__navigation.notify("usage"); }, next);
  await expect(pop.getByText("35% used")).toBeVisible();
  await expect(pop).toHaveAttribute("data-identity", "kept");
  await page.evaluate(() => window.__navigation.respond("agent_profile_identity", { email: "work@example.test", plan: "AI Ultra" }));
  const limits = ["claude", "codex", "agy"].flatMap(agent => [null, "Work"].map((account, index) => ({
    ...usage.limits[0], agent, account, email: agent === "agy" && !account ? "personal@alpha.test" : null, plan: null, machine_name: index || agent === "codex" ? "Build box" : "Other Mac", windows: [{ ...usage.limits[0].windows[0], used_percent: index ? 63 : 18 }],
  })));
  // Work is also connected on another machine. Preserve the distinct remote account.
  limits.push({ ...limits[5], machine_name: "Server", email: "work@example.test", account: null, as_of: 10 });
  // An older node sends no email: it joins the account of the same name, without replacing its numbers.
  limits.push({ ...limits[5], machine_name: "Old server", account: null, as_of: 200, windows: [{ ...usage.limits[0].windows[0], used_percent: 99 }] });
  limits.push({ ...limits[5], account: null, as_of: 100, windows: [{ ...usage.limits[0].windows[0], used_percent: 47 }] });
  await page.evaluate(value => { window.__navigation.respond("usage_get", value); window.__navigation.notify("usage"); }, { ...usage, limits });
  await expect(pop.locator(".us-email")).toHaveText(["work@example.test", "personal@example.test", "work@example.test", "personal@alpha.test", "work@example.test"]);
  await expect(pop.getByRole("heading").last()).toContainText("Antigravity · AI Ultra");
  // One account a harness, this computer's.
  await expect(page.locator(".us-pill .us-plan")).toHaveCount(3);
  await expect(page.locator(".us-pill .us-plan").last()).toHaveAttribute("title", /work@example\.test/);
  await expect(page.locator(".us-pill")).not.toHaveAccessibleName(/Default/);
  await expect(page.locator(".us-pill .us-reading b")).toHaveText(["63%", "18%", "47%"]);
  // A default account with nothing to show yields to another. This computer's reading without an
  // email keeps its own numbers, not those of a same-named login elsewhere.
  await page.evaluate(() => window.__navigation.respond("agent_profile_identity", { email: "", plan: "" }));
  const plan = (agent: string, account: string | null, machine_name: string, minutes: number, used: number, email: string | null = null) =>
    ({ ...usage.limits[0], agent, account, email, plan: null, machine_name, windows: [{ ...usage.limits[0].windows[0], minutes, used_percent: used }] });
  const unnamed = [plan("codex", null, "Build box", 300, 0), plan("codex", "Spare", "Other Mac", 10_080, 80),
    plan("agy", "Solo", "Build box", 10_080, 70), plan("agy", "Solo", "Server", 10_080, 10, "solo@example.test")];
  await page.evaluate(value => { window.__navigation.respond("usage_get", value); window.__navigation.notify("usage"); }, { ...usage, limits: unnamed });
  await expect(page.locator(".us-pill .us-reading b")).toHaveText(["80%", "70%"]);
  await expect(pop.getByText("70% used")).toBeVisible();
  await expect(pop.getByText("10% used")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(pop).toHaveCount(0);
});

const subscribed = (() => {
  const project = () => ({ cost_usd: 0 });
  const period = {
    total: { cost_usd: 0 },
    tokens: 39_300_000,
    daily: [{ first: "2026-03-06", last: "2026-03-06", project: "acme/widget", agent: null, cost_usd: 0, tokens: 38000000 }, { first: "2026-03-06", last: "2026-03-06", project: "acme/relay", agent: null, cost_usd: 0, tokens: 1300000 }],
    projects: [project(), project()],
    harnesses: [{ agent: "claude", subscription: true, cost_usd: null, tokens: 39_300_000, models: [{ name: "claude-sonnet", tokens: 39_300_000 }] }],
  };
  const window = (minutes: number, used: number, scope: string | null = null) => ({ minutes, used_percent: used, resets_at: null, scope });
  return {
    limits: [
      { agent: "claude", account: null, plan: "max", machine_name: "build-box", as_of: Date.now(), windows: [window(300, 0), window(10_080, 76), window(10_080, 3, "Fable")], credits: [] },
      { agent: "codex", account: null, plan: "pro", machine_name: "build-box", as_of: Date.now(), windows: [window(10_080, 20)], credits: [] },
      { agent: "agy", account: null, plan: null, machine_name: "build-box", as_of: Date.now(), windows: [
        window(300, 12, "Gemini Models"), window(300, 0, "Claude and GPT models"),
        window(10_080, 4, "Gemini Models"), window(10_080, 0, "Claude and GPT models"),
      ], credits: [] },
      { agent: "flsh", account: null, plan: null, machine_name: "build-box", as_of: Date.now(), windows: [], credits: [
        { provider: "openrouter", scope: "account", unit: "usd", remaining: "622.32", used: "377.68", total: "1000", remaining_short: "$622", remaining_full: "$622.32", used_full: "$377.68", total_full: "$1000.00", resets: null },
      ] },
    ],
    historical: [{ first: "2026-03-03", last: "2026-03-04", project: "acme/legacy", agent: "flsh", cost_usd: 3.25, tokens: 7000 }],
    today: period, week: period, month: period,
  };
})();

test("the desktop pill leads with longer-window usage and labels the five-hour reading", async ({ page }) => {
  await openDesktop(page, false, { usage_get: subscribed });
  const pill = page.getByRole("button", { name: /^Plan usage:/ });
  await expect(pill).toBeInViewport({ ratio: 1 });
  await expect(page.locator("#bell button")).toBeInViewport({ ratio: 1 });
  await expect(pill.locator(".us-plan")).toHaveText(["76%", "Fable3%", "20%", "4%5h12%"]);
  await expect(pill.getByText("5h", { exact: true })).toBeInViewport({ ratio: 1 });
  await expect(pill.locator(".us-reading").last()).toBeInViewport({ ratio: 1 });
  await expect(pill.locator(".us-plan svg")).toHaveCount(3);
  await expect(pill).not.toContainText("Gemini Models");
  await expect(pill.locator(".us-plan").last()).toHaveAttribute("title", "Antigravity 4% used (This week, Gemini Models), 12% used (5 hours, Gemini Models)");
  await expect(pill.locator(".us-plan").last().locator("image")).toHaveAttribute("href", "antigravity.svg");
  await expect(pill.locator(".bar")).toHaveCount(0);
  await expect(pill.locator("b.warn")).toHaveText("76%");
  // What is left of a balance is current use too.
  await expect(pill.locator(".us-x")).toHaveText(["$622 left"]);
  await expect(pill.locator(".us-x")).toHaveAttribute("title", "OpenRouter: $622.32 remaining");
  await expect(pill.locator(".us-x")).toBeInViewport({ ratio: 1 });
  expect(await pill.ariaSnapshot()).toMatchSnapshot("plan-usage-bar.txt");

  await pill.click();
  const pop = page.getByRole("dialog", { name: "Plan usage and cost" });
  await expect(pop.getByText("76% used")).toBeVisible();
  await expect(pop.getByText("5 hours", { exact: true }).locator("..")).toContainText("0% used");
  await expect(pop.getByText("5 hours, Gemini Models", { exact: true })).toBeVisible();
  await expect(pop.getByText("5 hours, Claude and GPT models", { exact: true })).toBeVisible();
  await expect(pop.getByText("This week, Gemini Models", { exact: true })).toBeVisible();
  await expect(pop.getByRole("table")).toHaveCount(0);
  expect(await pop.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
});

test("the Usage page splits a period by project, harness or model, zooms in on hours of it and steps back to earlier ones", async ({ page }) => {
  // The week from Monday, March 2, 2026; hour 48 is Wednesday's first.
  const cell = (project: string, agent: string, model: string, subscription: boolean, hours: [at: number, tokens: number, cost_usd: number][]) => ({
    project, agent, model, subscription, cost_usd: hours.reduce((sum, [, , cost]) => sum + cost, 0), tokens: hours.reduce((sum, [, tokens]) => sum + tokens, 0),
    hours: hours.map(([at, tokens, cost_usd]) => ({ at, tokens, cost_usd })),
  });
  const cells = [
    cell("acme/widget", "claude", "claude-opus", true, [[30, 20_000_000, 10], [57, 10_000_000, 5]]),
    cell("acme/relay", "claude", "claude-opus", true, [[57, 8_000_000, 6]]),
    cell("acme/relay", "flsh", "claude-sonnet", false, [[9, 2_000_000, 2.5]]),
  ];
  await openDesktop(page, false, {
    settings: { name: "build-box", version: "0.9.0" }, list_machines: [], usage_period: { cells },
    usage_get: { ...subscribed, clock: { day: "2026-03-06", hour: 15 } },
  });
  await page.getByRole("button", { name: /^Plan usage:/ }).click();
  await page.getByRole("dialog", { name: "Plan usage and cost" }).getByRole("button", { name: "Open usage" }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await expect(settings.getByRole("radiogroup", { name: "Period" }).getByRole("radio", { checked: true })).toHaveText("Week");
  await expect(settings.getByText("This week", { exact: true })).toBeVisible();

  const projects = settings.getByRole("table", { name: "By project" });
  const whole = ["ProjectShareSpendTokens", "acme/widget75%~$1530M", "acme/relay25%$2.50~$610M", "Total$2.5040M"];
  await expect(projects.getByRole("row")).toHaveText(whole);

  // Three hours on Wednesday from the keyboard, then all of it back.
  const chart = settings.getByRole("group", { name: "Tokens an hour, by project" });
  await chart.focus();
  for (let hour = 111; hour >= 58; hour--) await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("Shift+ArrowLeft");
  await expect(chart.getByRole("status")).toHaveText("Wed, Mar 4, 9 AMacme/widget10Macme/relay8M");
  await page.keyboard.press("Shift+ArrowLeft");
  await page.keyboard.press("Enter");
  await expect(projects.getByRole("row")).toHaveText(["ProjectShareSpendTokens", "acme/widget56%~$510M", "acme/relay44%~$68M", "Total$0.0018M"]);
  await settings.getByRole("button", { name: "Wed, Mar 4, 8 AM to 11 AM" }).click();
  await expect(projects.getByRole("row")).toHaveText(whole);

  // The same with a drag over Monday's first half.
  await chart.scrollIntoViewIfNeeded();
  const box = await chart.boundingBox();
  if (!box) throw new Error("the chart has no box");
  await page.mouse.move(box.x + 50, box.y + 100);
  await page.mouse.down();
  await page.mouse.move(box.x + 50 + box.width / 14, box.y + 120, { steps: 4 });
  await page.mouse.up();
  await expect(projects.getByRole("row")).toHaveText(["ProjectShareSpendTokens", "acme/relay100%$2.502M", "Total$2.502M"]);

  await settings.getByRole("button", { name: /^Mon, Mar 2, 12 AM to/ }).click();

  await page.evaluate(value => window.__navigation.respond("usage_period", value), { cells: [cells[2]] });
  await settings.getByRole("button", { name: "Previous week" }).click();
  await expect(settings.getByText("Last week", { exact: true })).toBeVisible();
  await expect(projects.getByRole("row")).toHaveText(["ProjectShareSpendTokens", "acme/relay100%$2.502M", "Total$2.502M"]);
  expect(await page.evaluate(() => window.__navigation.calls().filter(call => call.command === "usage_period").at(-1)?.args)).toEqual({ first: "2026-02-23", last: "2026-03-01" });
  await page.evaluate(value => window.__navigation.respond("usage_period", value), { cells });
  await settings.getByRole("button", { name: "Next week" }).click();
  await expect(projects.getByRole("row")).toHaveText(whole);

  await settings.getByRole("radio", { name: "Harness" }).click();
  await expect(settings.getByRole("table", { name: "By harness" }).getByRole("row")).toHaveText(["HarnessShareSpendTokens", "Claude Code95%~$2138M", "flsh5%$2.502M", "Total$2.5040M"]);
  await settings.getByRole("button", { name: /^Project/ }).click();
  await page.getByRole("menuitemradio", { name: "acme/widget" }).click();
  await expect(settings.getByRole("table", { name: "By harness" }).getByRole("row", { name: /flsh/ })).toHaveCount(0);
  await expect(settings.getByRole("table", { name: "Daily usage" }).getByRole("row", { name: /acme\/relay/ })).toHaveCount(0);
  await settings.getByRole("button", { name: /^Project/ }).click();
  await page.getByRole("menuitemradio", { name: "All projects" }).click();

  const daily = settings.getByRole("table", { name: "Daily usage" }), history = settings.getByRole("table", { name: "Historical spend (daily split unknown)" });
  await expect(daily.getByText("acme/legacy")).toHaveCount(0);
  expect(await daily.ariaSnapshot()).toMatchSnapshot("daily-spend-table.txt");
  expect(await history.ariaSnapshot()).toMatchSnapshot("historical-spend-table.txt");

  await settings.getByRole("radio", { name: "Limits" }).click();
  await expect(settings.getByText("76% used")).toBeVisible();
});

test("a phone's usage popup narrows spend to a harness or a project", async ({ page }) => {
  await asPhone(page);
  const cell = (project: string | null, agent: string, model: string, cost_usd: number, tokens: number, subscription = false) => ({ project, agent, model, subscription, cost_usd, tokens });
  const row = (project: string, cost_usd: number, tokens: number) => ({ first: "2026-03-06", last: "2026-03-06", project, agent: null, cost_usd, tokens });
  const cells = [
    cell("acme/widget", "claude", "claude-opus", 6, 6000), cell("acme/relay", "codex", "gpt-codex", 3, 3000),
    cell("acme/relay", "claude", "claude-opus", 1, 1000), cell("acme/widget", "claude", "claude-sonnet", 4, 40000, true),
  ];
  const period = {
    total: { cost_usd: 10 }, tokens: 50_000, projects: [], cells,
    daily: [row("acme/widget", 6, 46_000), row("acme/relay", 4, 4000)],
    harnesses: [
      { agent: "claude", subscription: false, cost_usd: 7, tokens: 7000, models: [{ name: "claude-opus", tokens: 7000 }] },
      { agent: "codex", subscription: false, cost_usd: 3, tokens: 3000, models: [{ name: "gpt-codex", tokens: 3000 }] },
      { agent: "claude", subscription: true, cost_usd: 4, tokens: 40_000, models: [{ name: "claude-sonnet", tokens: 40_000 }] },
    ],
  };
  await openDesktop(page, false, { mobile_paired: true, usage_get: { limits: [], today: period, week: period, month: period } });
  await page.getByRole("button", { name: "Cost today: $10.00" }).click();
  const pop = page.getByRole("dialog", { name: "Plan usage and cost" });
  const harness = pop.getByRole("group", { name: "Harness" }), project = pop.getByRole("group", { name: "Project" });
  await expect(pop.getByRole("table", { name: "By project" })).toHaveCount(0);
  await expect(pop.getByRole("table", { name: "Daily usage" })).toBeVisible();

  await harness.getByRole("button", { name: "Codex" }).click();
  await expect(pop.getByRole("table", { name: "Daily usage" })).toHaveCount(0);
  await expect(pop.getByRole("table", { name: "By harness" }).getByRole("row", { name: /Claude/ })).toHaveCount(0);
  await expect(pop.getByRole("table", { name: "By model" }).getByRole("row", { name: /gpt-codex/ })).toBeVisible();
  await expect(pop.getByRole("table", { name: "By project" }).getByRole("row", { name: /acme\/relay/ })).toBeVisible();
  await expect(pop.getByRole("table", { name: "By project" }).getByRole("row", { name: /acme\/widget/ })).toHaveCount(0);

  await harness.getByRole("button", { name: "All harnesses" }).click();
  await project.getByRole("button", { name: "acme/widget" }).click();
  await expect(pop.getByRole("table", { name: "Daily usage" }).getByRole("row", { name: /acme\/relay/ })).toHaveCount(0);
  await expect(pop.getByRole("table", { name: "By harness" }).getByRole("row", { name: /Claude Code, subscription/ })).toContainText("~$4");
  await expect(pop.getByRole("row", { name: /^Total / })).toContainText("$6.00");
  expect(await pop.getByRole("table", { name: "By harness" }).ariaSnapshot()).toMatchSnapshot("filtered-by-harness.txt");

  await page.evaluate(value => { window.__navigation.respond("usage_get", value); window.__navigation.notify("usage"); }, { limits: [], today: { ...period, cells: cells.filter(c => c.project !== "acme/widget") }, week: period, month: period });
  await expect(project.getByRole("button", { name: "acme/widget" })).toHaveCount(0);
  await expect(pop.getByRole("table", { name: "By project" })).toHaveCount(0);
});
