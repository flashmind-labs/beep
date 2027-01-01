import { expect, test } from "@playwright/test";
import { openDesktop, openExample } from "./harness.ts";

test("Markdown h3 item replies render an inline dropdown switcher with Find and Copy", async ({ page }, info) => {
  const table = (cpu: string, gpu: string) =>
    `<table><thead><tr><th>Hardware</th><th>Spec</th></tr></thead><tbody><tr><td>CPU</td><td>${cpu}</td></tr><tr><td>GPU</td><td>${gpu}</td></tr></tbody></table>`;
  const markdown = [
    "Three hosts accepted SSH.",
    "",
    "### compute-01 · No GPU",
    "| Hardware | Spec |\n| --- | --- |\n| CPU | Xeon 8462Y+ |\n| GPU | None |",
    "",
    "### compute-02 · 8x H100",
    "| Hardware | Spec |\n| --- | --- |\n| CPU | EPYC 9654 |\n| GPU | 8x H100 80 GB |",
    "",
    "### compute-03 · 4x L40S",
    "| Hardware | Spec |\n| --- | --- |\n| CPU | Xeon 6542Y |\n| GPU | 4x L40S 48 GB |",
    "",
    "---",
    "",
    "The fourth host rejected the login. Which username does it use?",
  ].join("\n");
  const html = [
    "<p>Three hosts accepted SSH.</p>",
    "<h3>compute-01 · No GPU</h3>",
    table("Xeon 8462Y+", "None"),
    "<h3>compute-02 · 8x H100</h3>",
    table("EPYC 9654", "8x H100 80 GB"),
    "<h3>compute-03 · 4x L40S</h3>",
    table("Xeon 6542Y", "4x L40S 48 GB"),
    "<hr>",
    "<p>The fourth host rejected the login. Which username does it use?</p>",
  ].join("");

  await openDesktop(page, false, {
    agent_view: {
      session: { status: "idle", title: "Host audit" },
      entries: [
        { kind: "user", text: "Check all hosts" },
        { kind: "agent", text: markdown, html },
      ],
    },
  });
  await openExample(page, { status: "idle", title: "Host audit" });

  const body = page.locator("#agbody");
  const nav = body.getByRole("navigation", { name: "Items in this reply" });
  const trigger = nav.locator(".ditems-now");
  const visibleTables = body.locator(".dcoderen.agent .reply-body table:visible");

  await expect(nav).toContainText("1 of 3");
  await expect(trigger).toContainText("compute-01");
  await expect(trigger).toContainText("No GPU");
  await expect(visibleTables).toHaveCount(1);
  await expect(visibleTables.first()).toContainText("Xeon 8462Y+");
  await expect(body.locator("p", { hasText: "Three hosts accepted SSH." })).toBeVisible();
  await expect(body.locator("p", { hasText: "Which username does it use?" })).toBeVisible();

  // Stepping updates the active item while keeping intro and closing prose visible.
  await nav.getByRole("button", { name: "Next item" }).click();
  await expect(nav).toContainText("2 of 3");
  await expect(trigger).toContainText("compute-02");
  await expect(visibleTables).toHaveCount(1);
  await expect(visibleTables.first()).toContainText("8x H100 80 GB");

  // Escape closes only the open React Aria popover without leaving the session.
  await trigger.click();
  await expect(page.getByRole("menuitemradio", { name: /Show all/ })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menuitemradio", { name: /Show all/ })).toBeHidden();
  await expect(page.locator("#agtitle")).toHaveText("Host audit");

  // Show all reveals every item and heading; picking one returns to single-item view.
  await trigger.click();
  await page.getByRole("menuitemradio", { name: /Show all/ }).click();
  await expect(visibleTables).toHaveCount(3);
  await expect(body.locator(".dcoderen.agent .reply-body h3:visible")).toHaveCount(3);

  await trigger.click();
  await page.getByRole("menuitemradio", { name: /compute-01/ }).click();
  await expect(visibleTables).toHaveCount(1);
  await expect(visibleTables.first()).toContainText("Xeon 8462Y+");

  // Find reaches hidden items (both table cells and heading names) and switches the dropdown.
  const findKey = info.project.name === "Windows" ? "Control+f" : "Meta+f";
  await page.keyboard.press(findKey);
  const searchBar = page.getByRole("search", { name: "Search conversation" });
  const searchBox = searchBar.getByRole("textbox");

  await searchBox.fill("4x L40S 48 GB");
  await expect(searchBar).toContainText("1 of 1");
  await expect(trigger).toContainText("compute-03");
  await expect(visibleTables).toHaveCount(1);
  await expect(visibleTables.first()).toContainText("4x L40S 48 GB");

  await searchBox.fill("compute-02");
  await expect(searchBar).toContainText("1 of 1");
  await expect(trigger).toContainText("compute-02");
  await expect(visibleTables.first()).toContainText("8x H100 80 GB");

  // Switcher UI text is excluded from Find matches.
  await searchBox.fill("Show all");
  await expect(searchBar).toContainText("No matches");
  await page.keyboard.press("Escape");

  // Selection copy across the switcher strips UI controls.
  const copiedSelection = await body.locator(".dcoderen.agent").evaluate(reply => {
    const walker = document.createTreeWalker(reply, NodeFilter.SHOW_TEXT);
    const texts: Text[] = [];
    while (walker.nextNode()) {
      if (walker.currentNode instanceof Text) texts.push(walker.currentNode);
    }
    const start = texts.find(t => t.data.includes("Three hosts"));
    const end = texts.find(t => t.data.includes("Which username"));
    const selection = window.getSelection();
    if (!start || !end || !selection) return "";
    selection.setBaseAndExtent(start, 0, end, end.length);
    const clipboardData = new DataTransfer();
    const event = new ClipboardEvent("copy", { bubbles: true, cancelable: true, clipboardData });
    reply.dispatchEvent(event);
    return clipboardData.getData("text/plain");
  });
  expect(copiedSelection).toContain("Three hosts accepted SSH.");
  expect(copiedSelection).toContain("Which username does it use?");
  expect(copiedSelection).not.toContain("2 of 3");
  expect(copiedSelection).not.toContain("Show all");
});

test("Long h2 replies show a section list and open in Read mode with page keys, pull navigation, and Find", async ({ page, browserName }, info) => {
  test.skip(browserName === "webkit", "Fails on main too: WebKit shows no section list on the first reply.");
  const diagram = `<pre><code class="language-mermaid">graph LR\nA[Peer] --&gt; B[Node]</code></pre>`;
  const longHtml = (name: string, withDiagram = false) =>
    [1, 35, 1, 35]
      .map((paragraphs, index) => `<h2>${name} ${index + 1}</h2>${withDiagram && index === 1 ? diagram : ""}${`<p>${"Detail sentence here. ".repeat(16)}</p>`.repeat(paragraphs)}`)
      .join("");

  await openDesktop(page, false, {
    agent_view: {
      session: { status: "idle", title: "Geography notes" },
      entries: [
        { kind: "user", text: "Hello", html: "<p>Hello</p>" },
        { kind: "agent", text: "Hi", html: "<p>Hi</p>" },
        { kind: "user", text: "About rivers", html: "<p>About rivers</p>" },
        { kind: "agent", text: "Rivers", html: `<p>${"a ".repeat(400)}</p>${longHtml("River", true)}` },
        { kind: "user", text: "About lakes", html: "<p>About lakes</p>" },
        { kind: "agent", text: "Lakes", html: longHtml("Lake") },
        { kind: "user", text: "Thanks", html: "<p>Thanks</p>" },
        { kind: "agent", text: "Welcome", html: "<p>Welcome</p>" },
      ],
    },
  });
  await openExample(page, { status: "idle", title: "Geography notes" });

  const body = page.locator("#agbody");
  const headings = body.locator("h2:visible");
  const prompts = body.locator(".dcoderen.user:visible");
  const leave = page.getByRole("button", { name: "Leave Read mode" });
  const pull = page.locator(".dpull");

  await expect(page.locator("#agtitle")).toHaveText("Geography notes");
  await body.evaluate(el => { el.scrollTop = 0; });
  await expect(body.getByRole("navigation", { name: "Sections of this reply" }).first()).toContainText("River 1");

  // Narrow viewport switches the section rail to a compact dropdown whose Popover closes on Escape without leaving the session.
  await page.setViewportSize({ width: 700, height: 900 });
  const narrowTrigger = body.locator(".dsections-trigger").first();
  await expect(narrowTrigger).toBeVisible();
  await narrowTrigger.click();
  await expect(page.getByRole("menuitemradio", { name: "River 3" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menuitemradio", { name: "River 3" })).toBeHidden();
  await expect(page.locator("#agtitle")).toHaveText("Geography notes");
  await page.setViewportSize({ width: 1280, height: 900 });

  // Beside the section list, the opening line wraps clear of the Copy button laid over its corner.
  const rivers = body.locator(".dcoderen.agent.sectioned").first();
  await expect(rivers.locator(".dsections-list")).toBeVisible();
  expect(await rivers.evaluate(card => {
    const copy = card.querySelector(".reply-copy")?.getBoundingClientRect(), text = card.querySelector(".reply-body p");
    if (!copy || !text) throw new Error("the reply has no Copy button or opening line");
    const range = document.createRange();
    range.selectNodeContents(text);
    return [...range.getClientRects()].filter(line => line.right > copy.left && line.top < copy.bottom && line.bottom > copy.top).length;
  })).toBe(0);

  const diagrams = body.locator('iframe[title="Mermaid diagram"]:visible');
  await expect(diagrams).toHaveCount(1);
  await expect(diagrams).not.toHaveCSS("height", "320px");

  const scroll = () => body.evaluate(el => ({ top: el.scrollTop, end: el.scrollHeight - el.clientHeight }));
  const wheel = async (screens: number) => {
    await body.evaluate((el, screens) => {
      for (let step = 0; step < 10; step++) {
        el.dispatchEvent(new WheelEvent("wheel", { deltaY: (el.clientHeight * screens) / 10, bubbles: true, cancelable: true }));
      }
    }, screens);
  };
  const pause = async () => {
    const since = await page.evaluate(() => performance.now());
    await page.waitForFunction(start => performance.now() - start > 180, since);
  };

  // Open the first long reply in Read mode.
  await body.getByRole("button", { name: "Read mode" }).first().click();
  await expect(leave).toBeVisible();
  await expect(headings).toHaveCount(1);
  await expect(prompts).toHaveCount(0);
  await expect(page.locator(".dread-head")).toContainText("About rivers");
  while (await page.locator(".dread-foot button.prev:not(:disabled)").count()) {
    await page.locator(".dread-foot button.prev").click();
  }
  await expect(headings).toHaveText(["River 1"]);
  await expect(diagrams).toHaveCount(0);

  // Arrow keys turn pages when the message field is empty, and leave caret motion alone when text is typed.
  await page.keyboard.press("ArrowRight");
  await expect(headings).toHaveText(["River 2"]);
  await expect(diagrams).toHaveCount(1);

  await page.locator("#agmsg").fill("draft");
  await page.locator("#agmsg").focus();
  await page.keyboard.press("ArrowRight");
  await expect(headings).toHaveText(["River 2"]);
  await page.locator("#agmsg").fill("");
  await page.keyboard.press("ArrowRight");
  await expect(headings).toHaveText(["River 3"]);
  await page.keyboard.press("ArrowLeft");
  await expect(headings).toHaveText(["River 2"]);
  expect((await scroll()).top).toBe(0);
  expect((await scroll()).end).toBeGreaterThan(400);

  // A scroll gesture starting inside the page stays on it; a short pull past the bottom shows the pull bar without jumping.
  await wheel(1);
  await body.evaluate(el => { el.scrollTop = el.scrollHeight; });
  await wheel(1);
  await expect(headings).toHaveText(["River 2"]);
  await expect(pull).toHaveCount(0);

  await pause();
  await wheel(0.3);
  await expect(pull).toContainText("About lakes");
  await expect(headings).toHaveText(["River 2"]);

  // Pulling far enough moves to the next long reply, and pulling back returns to the remembered page at its end.
  await wheel(0.35);
  await expect(headings).toHaveText(["Lake 1"]);

  await pause();
  await wheel(-0.3);
  await expect(pull).toContainText("About rivers");
  await wheel(-0.35);
  await expect(headings).toHaveText(["River 2"]);
  const { top, end } = await scroll();
  expect(end - top).toBeLessThan(2);

  // Pulling forward through Lake and then past Lake jumps to the short reply and exits Read mode.
  await pause();
  await wheel(0.65);
  await expect(headings).toHaveText(["Lake 1"]);
  await pause();
  await wheel(0.65);
  await expect(leave).toHaveCount(0);
  await expect(body.locator("p", { hasText: "Welcome" })).toBeInViewport();

  // Escape in Read mode returns to the section being read without leaving the session.
  await body.getByRole("button", { name: "Read mode" }).last().click();
  await expect(leave).toBeVisible();
  await body.getByRole("navigation", { name: "Sections of this reply" }).last().getByRole("button", { name: "Lake 3" }).click();
  await expect(headings).toHaveText(["Lake 3"]);
  await page.keyboard.press("Escape");
  await expect(leave).toHaveCount(0);
  await expect(page.locator("#agtitle")).toHaveText("Geography notes");
  await expect(body.getByRole("heading", { name: "Lake 3" })).toBeInViewport();

  // Find reaches pages hidden by Read mode (both same-reply pages and other turns).
  const findKey = info.project.name === "Windows" ? "Control+f" : "Meta+f";
  await body.getByRole("button", { name: "Read mode" }).last().click();
  await expect(leave).toBeVisible();
  await page.keyboard.press(findKey);
  const searchBox = page.getByRole("search", { name: "Search conversation" }).getByRole("textbox");
  await searchBox.fill("Lake 4");
  await expect(leave).toBeVisible();
  await expect(headings).toHaveText(["Lake 4"]);

  await searchBox.fill("River 4");
  await expect(leave).toHaveCount(0);
  await expect(body.getByRole("heading", { name: "River 4" })).toBeInViewport();
  await page.keyboard.press("Escape");
});

test("wide reply tables scroll to the last column inside the centered conversation", async ({ page }) => {
  await page.setViewportSize({ width: 1540, height: 880 });
  const session = { status: "idle", title: "Scorecard" };
  const columns = Array.from({ length: 12 }, (_, i) => "Benchmark result " + i);
  const html = "<table><thead><tr>" + columns.map(c => "<th>" + c + "</th>").join("") +
    "</tr></thead><tbody><tr>" + columns.map(() => "<td>0.123</td>").join("") + "</tr></tbody></table>";
  await openDesktop(page, false, { agent_view: { session, entries: [
    { kind: "user", text: "Compare results" }, { kind: "agent", text: columns.join(" | "), html },
  ] } });
  await openExample(page, session);
  const table = page.locator("#agbody .reply-body table");
  await expect(table).toBeVisible();
  for (const width of [1540, 840]) {
    await page.setViewportSize({ width, height: 880 });
    const bounds = await table.evaluate(el => {
      const reply = el.closest(".dcoderen.agent");
      if (!reply) throw new Error("Missing reply");
      return [el.clientWidth, el.scrollWidth, reply.clientWidth];
    });
    expect(bounds[0]).toBeLessThanOrEqual(bounds[2]);
    expect(bounds[1]).toBeGreaterThan(bounds[0]);
    await table.hover();
    await page.mouse.wheel(bounds[1], 0);
    await expect(table.locator("th").last()).toBeInViewport({ ratio: 0.98 });
  }
});
