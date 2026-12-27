import { expect, test } from "@playwright/test";
import { readFile } from "node:fs/promises";
import { openDesktop } from "./harness.ts";

test("message text, dialog text and editable fields allow selection", async ({ page }) => {
  await page.setContent(`<body>
    <div class="cc-view"><span id="label">Project settings</span><pre class="in-pre">Preview text</pre></div>
    <div class="dbody"><div class="dcard dcoder"><header id="header">Session title</header>
      <div class="dcoderlog"><div class="dcoderen agent"><time id="stamp">12:35</time><div class="reply-body"><p id="reply">Select this chat message</p></div></div>
        <div class="dcoderen user"><div class="said" id="prompt">Select this prompt</div></div>
        <div class="dcoderen tool"><div class="dmedia"><button><span id="control">Chat action</span></button></div></div>
      </div></div></div>
    <div role="dialog" aria-label="Example"><div class="am-msg" id="description">Select this dialog text</div><button id="action">Close</button></div>
    <input aria-label="Name" value="Editable text"><textarea aria-label="Prompt">Editable prompt</textarea>
    <div contenteditable="true" aria-label="Editor">Editable content</div>
  </body>`);
  for (const name of ["style.css", "center.css", "sheets.css", "diff.css"]) {
    const css = await readFile(new URL(`../../dist/${name}`, import.meta.url), "utf8");
    await page.addStyleTag({ content: css.replace(/@import[^;]+;/g, "") });
  }
  for (const selector of ["#label", ".in-pre", "#header", "#stamp", "#control", "#action"]) {
    for (const clickCount of [2, 3]) {
      await page.locator(selector).click({ clickCount });
      expect(await page.evaluate(() => getSelection()?.toString())).toBe("");
    }
  }
  for (const selector of ["#reply", "#prompt", "#description"]) {
    await page.locator(selector).dblclick({ position: { x: 8, y: 8 } });
    expect(await page.evaluate(() => getSelection()?.toString())).toBe("Select");
    await page.evaluate(() => getSelection()?.removeAllRanges());
  }
  for (const name of ["Name", "Prompt", "Editor"]) {
    const field = page.getByLabel(name, { exact: true });
    await expect(field).toHaveCSS("user-select", "text");
    await field.fill("Updated text");
    if (name === "Editor") await expect(field).toHaveText("Updated text");
    else await expect(field).toHaveValue("Updated text");
  }
});

test("selecting text in an agent reply offers Quote and appends a blockquote to the composer", async ({ page }) => {
  await openDesktop(page, false, {
    agent_view: {
      session: { status: "idle", question: null },
      entries: [
        { kind: "user", text: "Report on the fix.", html: "<p>Report on the fix.</p>", sent_at: 1794579242 },
        { kind: "agent", text: "Done: the redirect keeps the query string.\n\nOld mobile builds still send ?next=.", html: "<p>Done: the redirect keeps the query string.</p><p>Old mobile builds still send ?next=.</p>", sent_at: 1794579245 },
      ],
    },
  });
  await page.evaluate(() => window.__navigation.open({ agent: { kind: "agent", machine_id: "build-box", machine_name: "build-box", id: "notice-one", agent: "codex", title: "Example session", cwd: "/srv/project", status: "idle", doing: null, started_at: 1, last_activity: 1, external: false } }));

  const reply = page.locator(".dcoderen.agent");
  await expect(reply).toContainText("keeps the query string");

  await page.evaluate(() => {
    const p = document.querySelector(".dcoderen.agent p");
    const node = p?.firstChild;
    if (!node?.textContent) throw new Error("missing reply text");
    const at = node.textContent.indexOf("keeps the query string");
    const range = document.createRange();
    range.setStart(node, at);
    range.setEnd(node, at + "keeps the query string".length);
    const sel = getSelection();
    sel?.removeAllRanges();
    sel?.addRange(range);
  });

  const bar = page.getByRole("toolbar", { name: "Selection actions" });
  await expect(bar).toBeVisible();
  await bar.getByRole("button", { name: /^Quote/ }).click();

  const field = page.locator("#agmsg");
  await expect(field).toBeFocused();
  await expect(field).toHaveValue("> keeps the query string\n\n");
  await expect(bar).toHaveCount(0);

  // A second selection quoted with Q appends cleanly below the first.
  await page.evaluate(() => {
    const p = document.querySelectorAll(".dcoderen.agent p")[1];
    const node = p?.firstChild;
    if (!node?.textContent) throw new Error("missing second paragraph");
    const range = document.createRange();
    range.selectNodeContents(p);
    const sel = getSelection();
    sel?.removeAllRanges();
    sel?.addRange(range);
  });
  await expect(bar).toBeVisible();
  await page.keyboard.press("q");
  await expect(field).toHaveValue("> keeps the query string\n\n> Old mobile builds still send ?next=.\n\n");

  // Typing a message with "q" works normally once the reply selection is cleared.
  await page.keyboard.type("Why keep query?");
  await expect(field).toHaveValue("> keeps the query string\n\n> Old mobile builds still send ?next=.\n\nWhy keep query?");
});
