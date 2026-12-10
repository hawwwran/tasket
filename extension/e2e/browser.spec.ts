// Working from the browser (plan, Phase 7), end to end: an agent's question shows beside
// the element it is about, the toolbar counts what waits, and the side panel answers. The
// side panel is opened as a page of its own: a headless Chromium shows none.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { hand, ONE_PIXEL, overlayParts, start, type Harness } from "./harness";

let harness: Harness;

test.beforeAll(async () => {
  harness = await start();
});

test.afterAll(() => harness?.stop());

const api = <T = any>(method: string, path: string, body?: unknown) =>
  harness.api<T>(method, path, body);

function agentOf(session: string) {
  return api("POST", "/agents/register", {
    client: "claude-code",
    session_key: session,
    cwd: "/work/shop-web",
    project: "shop-web",
  });
}

/** What the pins draw on the page: `pin queued #3`, `note Paul asks ...`. */
async function drawn(page: Page): Promise<string[]> {
  const parts = await overlayParts(harness.context, page);
  return parts.map((part) => `${part.classes.join(" ")} ${part.text.replace(/\s+/g, " ")}`);
}

async function toolbarCount(): Promise<string> {
  const worker = await harness.serviceWorker();
  return worker.evaluate(() => (globalThis as any).chrome.action.getBadgeText({}));
}

test("a question about an element shows beside it and is answered in the side panel", async () => {
  const extension = await harness.paired();
  const agent = await agentOf("e2e-notes");
  const url = `${harness.shopUrl}/notes`;
  const filed = await api("POST", "/tasks", {
    body: "Remove the dots from the button",
    source: "browser",
    assignee: agent.name,
    context: {
      page: { url },
      element: { selector: "button.css-1x2y3z-SaveButton", tag: "button" },
    },
  });
  const other = await api("POST", "/tasks", {
    body: "Widen the note field",
    source: "browser",
    assignee: agent.name,
    context: { page: { url }, element: { selector: "input[name=note]", tag: "input" } },
  });
  await api("POST", "/tasks/next", { agent: agent.id, task: filed.id });
  // About the element a dev build marks with this place in the source; the page is the task's.
  const question = "Three dots, or the one-character ellipsis too?";
  await api("POST", `/tasks/${filed.id}/comments`, {
    body: question,
    by: agent.id,
    question: true,
    element: "src/orders/SaveButton.tsx:12",
  });

  const page = await harness.context.newPage();
  await page.goto(url);
  const tabId = await harness.tabOf(url);
  const popup = await harness.context.newPage();
  await popup.goto(`${extension}/popup.html?tab=${tabId}`);
  await popup.locator("#pins").check();

  // The task with the question has the note for a pin; the other task keeps its badge.
  await page.bringToFront();
  const note = `note ${agent.name} asks ${question} Alt+click to answer`;
  await expect
    .poll(() => drawn(page), { timeout: 10_000 })
    .toEqual([`pin queued #${other.id}`, note]);
  const save = (await page.getByRole("button", { name: "Save..." }).boundingBox())!;
  const card = (await overlayParts(harness.context, page)).find(
    (part) => part.classes[0] === "note",
  )!;
  expect(Math.abs(card.x - (save.x + save.width + 8))).toBeLessThan(2);
  expect(Math.abs(card.y - save.y)).toBeLessThan(2);
  await expect.poll(toolbarCount).toBe("1");

  // Hidden on every site with one switch, and back.
  await popup.bringToFront();
  await popup.locator("#hidden").check();
  await page.bringToFront();
  await expect.poll(() => drawn(page)).toEqual([]);
  await popup.bringToFront();
  await popup.locator("#hidden").uncheck();
  await page.bringToFront();
  await expect.poll(() => drawn(page)).toHaveLength(2);

  // A plain click goes through the note to the page; with Alt it opens the note's task.
  const inNote = [card.x + 20, card.y + 12] as const;
  await page.mouse.click(...inNote);
  await page.keyboard.down("Alt");
  await page.mouse.move(inNote[0] + 2, inNote[1]);
  await page.mouse.click(...inNote);
  await page.keyboard.up("Alt");

  const panel = await harness.context.newPage();
  await panel.goto(`${extension}/sidepanel.html`);
  await expect(panel.locator(".title")).toHaveText(`#${filed.id} Remove the dots from the button`);
  await expect(panel.locator(".chip.ask")).toHaveText("question for you");
  const asked = panel.locator(".said.asks");
  await expect(panel.locator(".turn", { has: asked }).locator(".who")).toHaveText(agent.name);
  await expect(asked.locator(".what")).toHaveText("question");
  await expect(asked).toContainText(question);
  const { comments } = await api("GET", `/tasks/${filed.id}`);
  await expect(asked.locator(".mono")).toHaveText(`c${comments[0].id}`);

  // A reply names the comment it answers; the answer queues the task for its agent again.
  await asked.hover();
  await asked.getByRole("button", { name: "Reply" }).click();
  await expect(panel.getByText(`Replying to c${comments[0].id}`)).toBeVisible();
  await panel.getByPlaceholder("Your answer").fill(`Both. See c${comments[0].id}.`);
  await panel.getByRole("button", { name: "Answer" }).click();
  const answered = panel.locator(".said.mine:not(.opening)");
  await expect(answered.locator(".what")).toHaveText(`answer to c${comments[0].id}`);
  await expect(answered.locator("a")).toHaveText(`c${comments[0].id}`);
  const after = await api("GET", `/tasks/${filed.id}`);
  expect(after.task.status).toBe("queued");
  expect(after.comments[1]).toMatchObject({ kind: "answer", reply_to: comments[0].id });

  // Answered, the note gives way to the task's badge, and nothing waits.
  await page.bringToFront();
  await expect
    .poll(async () => (await drawn(page)).sort(), { timeout: 10_000 })
    .toEqual([`pin queued #${filed.id}`, `pin queued #${other.id}`]);
  await expect.poll(toolbarCount).toBe("");

  // A question about an element the page does not have leaves its task the badge, marked
  // for the comment not read yet.
  await api("POST", "/tasks/next", { agent: agent.id, task: other.id });
  await api("POST", `/tasks/${other.id}/comments`, {
    body: "Which field?",
    by: agent.id,
    question: true,
    element: "src/orders/Gone.tsx:3",
  });
  await expect
    .poll(async () => (await drawn(page)).sort(), { timeout: 10_000 })
    .toEqual([`pin blocked fresh #${other.id}`, `pin queued #${filed.id}`]);
  // Answered, so that nothing waits when the next test counts.
  await api("POST", `/tasks/${other.id}/comments`, { body: "The note field." });
});

test("a question of its own and a new comment wait in the panels until seen", async () => {
  const extension = await harness.paired();
  const agent = await agentOf("e2e-inbox");
  const task = await api("POST", "/tasks", {
    body: "Tidy the footer",
    source: "app",
    assignee: agent.name,
  });
  await api("POST", "/tasks/next", { agent: agent.id, task: task.id });
  await api("POST", `/tasks/${task.id}/comments`, {
    body: "The footer has two copyright lines; I keep the newer.",
    by: agent.id,
  });
  const own = await api("POST", "/tasks", {
    body: "May I update the lock file while I am at it?",
    source: "mcp",
    by: agent.id,
    question: true,
  });

  const panel = await harness.context.newPage();
  await panel.goto(`${extension}/sidepanel.html`);
  // The panel may still show the task of the test before.
  const all = panel.getByRole("button", { name: "All" });
  const list = panel.getByRole("heading", { name: "Questions for you" });
  await expect(all.or(list)).toBeVisible();
  if (await all.isVisible()) await all.click();
  await expect(list).toBeVisible();
  await expect(panel.locator("li", { hasText: `${agent.name} asks` })).toContainText(
    "May I update the lock file",
  );
  const news = panel.locator("li", { hasText: `#${task.id} Tidy the footer` });
  await expect(news).toContainText("1 new");
  await expect.poll(toolbarCount).toBe("2");

  // Opened, the comment is marked new and counts as seen.
  await news.getByRole("button").click();
  await expect(panel.locator(".said .chip.work")).toHaveText("new");
  await expect.poll(async () => (await api("GET", `/tasks/${task.id}`)).task.new_comments).toBe(0);
  await panel.getByPlaceholder(`A comment for ${agent.name}`).fill("Keep the older one.");
  await panel.keyboard.press("Control+Enter");
  await expect(panel.locator(".said.mine:not(.opening)")).toContainText("Keep the older one.");

  // The question of its own is done with its answer.
  await panel.getByRole("button", { name: "All" }).click();
  await panel.locator("li", { hasText: `${agent.name} asks` }).getByRole("button").click();
  await expect(panel.locator(".title")).toHaveText(`#${own.id} ${agent.name} asks`);
  await panel.getByPlaceholder("Your answer").fill("Yes.");
  await panel.getByRole("button", { name: "Answer" }).click();
  await expect(panel.locator(".chip.done")).toHaveText("answered");
  expect((await api("GET", `/tasks/${own.id}`)).task.status).toBe("done");
  await expect.poll(toolbarCount).toBe("");

  // The toolbar panel lists the same questions, and a click chooses the side panel's task.
  const second = await api("POST", "/tasks", {
    body: "Is the staging database safe to reset?",
    source: "mcp",
    by: agent.id,
    question: true,
  });
  const page = await harness.context.newPage();
  await page.goto(`${harness.shopUrl}/inbox`);
  const popup = await harness.context.newPage();
  await popup.goto(`${extension}/popup.html?tab=${await harness.tabOf(`${harness.shopUrl}/inbox`)}`);
  await popup.locator("li", { hasText: "Is the staging database" }).getByRole("button").click();
  await expect(panel.locator(".title")).toHaveText(`#${second.id} ${agent.name} asks`);
});

test("a question's points are picked in a form and written out as the answer", async () => {
  const extension = await harness.paired();
  const agent = await agentOf("e2e-points");
  const task = await api("POST", "/tasks", {
    body: "Export the trips",
    source: "app",
    assignee: agent.name,
  });
  await api("POST", "/tasks/next", { agent: agent.id, task: task.id });
  await api("POST", `/tasks/${task.id}/comments`, {
    body: "Three things before I start.",
    by: agent.id,
    question: true,
    points: [
      {
        ask: "Which format",
        options: [{ text: "CSV", why: "Opens in a spreadsheet." }, { text: "JSON" }],
        recommended: [0],
      },
      {
        ask: "Which columns",
        many: true,
        options: [{ text: "Line" }, { text: "Stop" }, { text: "Delay" }],
        recommended: [0, 2],
      },
      { ask: "Which separator", options: [{ text: "Comma" }, { text: "Tab" }] },
    ],
  });

  const panel = await harness.context.newPage();
  await panel.goto(`${extension}/sidepanel.html?task=${task.id}`);
  const form = panel.locator("section.points");
  await expect(form).toContainText("3 points to decide");
  // The form shows the open question's points: the chat does not list them too.
  await expect(panel.locator(".points.listed")).toHaveCount(0);
  const box = panel.locator("footer");
  const answer = panel.getByRole("button", { name: "Answer" });
  await expect(box).toContainText("Pick in each point, or answer in words");

  // Points left open hold the answer back; a click on the picked option takes it back.
  await form.getByLabel("JSON").check();
  await expect(box).toContainText("2 points left");
  await expect(answer).toBeDisabled();
  await form.getByLabel("JSON").click();
  await expect(form.getByLabel("JSON")).not.toBeChecked();
  await expect(answer).toBeEnabled();

  await form.getByRole("button", { name: "Take the recommended" }).click();
  for (const picked of ["CSV", "Line", "Delay"]) await expect(form.getByLabel(picked)).toBeChecked();
  await expect(form.getByLabel("Stop")).not.toBeChecked();
  await expect(box).toContainText("1 point left");
  await form.getByLabel("A note on point 3").fill("A semicolon.");
  await panel.getByPlaceholder("A comment on the whole, if you have one").fill("Start with one line.");
  await answer.click();

  await expect(form).toBeHidden();
  const mine = panel.locator(".said.mine:not(.opening)");
  await expect(mine).toContainText("None of the options.");
  // Answered, the question lists its points to read.
  await expect(panel.locator(".said.asks .points.listed")).toContainText("Which separator");
  const detail = await api("GET", `/tasks/${task.id}`);
  expect(detail.task.status).toBe("queued");
  expect(detail.comments.at(-1).body).toBe(
    [
      "1. Which format",
      "   a) CSV",
      "2. Which columns",
      "   a) Line",
      "   c) Delay",
      "3. Which separator",
      "   None of the options.",
      "   Note: A semicolon.",
      "",
      "Start with one line.",
    ].join("\n"),
  );
});

test("the toolbar panel lists the page's open tasks and the side panel every task", async () => {
  const extension = await harness.paired();
  const agent = await agentOf("e2e-lists");
  const url = `${harness.shopUrl}/lists`;
  const filed = (body: string) =>
    api("POST", "/tasks", {
      body,
      source: "browser",
      assignee: agent.name,
      page: url,
      element: "h1",
    });
  const open = await filed("Open on the lists page");
  const done = await filed("Done on the lists page");
  await api("POST", "/tasks/next", { agent: agent.id, task: done.id });
  await api("POST", `/tasks/${done.id}/complete`, { summary: "Made it green", by: agent.id });

  const page = await harness.context.newPage();
  await page.goto(url);
  const popup = await harness.context.newPage();
  await popup.goto(`${extension}/popup.html?tab=${await harness.tabOf(url)}`);
  const openRow = `#${open.id} Open on the lists page`;
  await expect(popup.locator("li", { hasText: openRow })).toBeVisible();
  await expect(popup.locator("li", { hasText: "Done on the lists page" })).toHaveCount(0);

  // The toolbar panel's button turns the side panel to its list.
  const panel = await harness.context.newPage();
  await panel.goto(`${extension}/sidepanel.html?task=${open.id}`);
  await expect(panel.locator(".title")).toContainText("Open on the lists page");
  await popup.locator("#open-panel").click();
  await expect(panel.getByRole("heading", { name: "Open tasks" })).toBeVisible();
  await expect(panel.locator("li", { hasText: openRow })).toBeVisible();
  const closed = panel.locator("li", { hasText: `#${done.id} Done on the lists page` });
  await expect(closed).toHaveCount(0);
  await panel.locator("#closed").click();
  await expect(closed).toContainText("done");

  // A comment on the done task reopens it, first in its agent's queue.
  await closed.getByRole("button").click();
  const words = panel.getByPlaceholder(`A comment for ${agent.name} reopens the task`);
  await words.fill("Revert the change.");
  await panel.keyboard.press("Control+Enter");
  await expect(panel.getByText("reopened", { exact: true })).toBeVisible();
  // The summary stays in the chat as its agent's message, with a line where the comment
  // reopened the task.
  const summary = panel.locator(".chat .said", { hasText: "Made it green" });
  await expect(summary.locator(".what")).toHaveText("done");
  await expect(panel.locator(".chat .result")).toHaveCount(0);
  await expect(panel.locator(".mark")).toHaveText("Reopened by your comment");
  await expect(panel.locator(".chat > :last-child")).toContainText("Revert the change.");
  const reopened = (await api("GET", `/tasks/${done.id}`)).task;
  expect(reopened.status).toBe("queued");
  expect(reopened.result).toBe("Made it green");
});

test("a deleted task leaves the side panel and the toolbar panel", async () => {
  const extension = await harness.paired();
  const agent = await agentOf("e2e-deleted");
  const url = `${harness.shopUrl}/deleted`;
  const filed = (body: string) =>
    api("POST", "/tasks", { body, source: "browser", assignee: agent.name, page: url });
  const kept = await filed("Kept on the page");
  const gone = await filed("Deleted while it is open");

  const page = await harness.context.newPage();
  await page.goto(url);
  const popup = await harness.context.newPage();
  const popupUrl = `${extension}/popup.html?tab=${await harness.tabOf(url)}`;
  await popup.goto(popupUrl);
  await expect(popup.locator("li", { hasText: `#${gone.id} ` })).toBeVisible();
  const panel = await harness.context.newPage();
  await panel.goto(`${extension}/sidepanel.html?task=${gone.id}`);
  await expect(panel.locator(".title")).toContainText("Deleted while it is open");

  await api("DELETE", `/tasks/${gone.id}`);

  // The open task is no more: the panel goes back to its list, which lacks it.
  await expect(panel.getByRole("heading", { name: "Open tasks" })).toBeVisible();
  await expect(panel.locator("li", { hasText: `#${kept.id} Kept on the page` })).toBeVisible();
  await expect(panel.locator("li", { hasText: `#${gone.id} ` })).toHaveCount(0);
  await popup.goto(popupUrl);
  await expect(popup.locator("li", { hasText: `#${kept.id} ` })).toBeVisible();
  await expect(popup.locator("li", { hasText: `#${gone.id} ` })).toHaveCount(0);
});

/** Uploads a file as a client does before it files what takes it, and gives its id. */
async function upload(name: string, bytes: Buffer): Promise<number> {
  const token = readFileSync(join(harness.dataDir, "token"), "utf8").trim();
  const address = `http://127.0.0.1:${harness.port}/attachments?name=${encodeURIComponent(name)}`;
  const response = await fetch(address, {
    method: "POST",
    headers: { Authorization: `Bearer ${token}` },
    body: new Uint8Array(bytes),
  });
  expect(response.status).toBe(201);
  return (await response.json()).id;
}

test("a click on an attachment downloads a file and opens a picture", async () => {
  const extension = await harness.paired();
  const log = await upload("build.log", Buffer.from("all green\n"));
  const shot = await upload("after.png", Buffer.from(ONE_PIXEL, "base64"));
  const task = await api("POST", "/tasks", {
    body: "Check the build",
    source: "cli",
    attachments: [log, shot],
  });
  const notes = await upload("notes.txt", Buffer.from("see line 3\n"));
  await api("POST", `/tasks/${task.id}/comments`, { body: "My notes", attachments: [notes] });

  const panel = await harness.context.newPage();
  await panel.goto(`${extension}/sidepanel.html?task=${task.id}`);

  // The task's own file and a comment's come as downloads under their names.
  for (const [name, holds] of [
    ["build.log", "all green\n"],
    ["notes.txt", "see line 3\n"],
  ] as const) {
    const line = panel.getByTitle(`Download ${name}`);
    await expect(line).toContainText(`${name} · 1 KiB`);
    const [download] = await Promise.all([panel.waitForEvent("download"), line.click()]);
    expect(download.suggestedFilename()).toBe(name);
    expect(readFileSync(await download.path(), "utf8")).toBe(holds);
  }

  // The picture opens in a tab of its own.
  const picture = panel.getByTitle("Open the picture in a new tab");
  await expect(picture.locator("img")).toHaveJSProperty("naturalWidth", 1);
  const [tab] = await Promise.all([harness.context.waitForEvent("page"), picture.click()]);
  await tab.waitForLoadState();
  expect(tab.url()).toMatch(/^blob:chrome-extension:/);
  expect(await tab.evaluate(() => document.images[0]?.naturalWidth)).toBe(1);
});

test("the side panel's box takes files chosen, pasted and dropped", async () => {
  const extension = await harness.paired();
  const task = await api("POST", "/tasks", { body: "Say how it went", source: "cli" });
  const panel = await harness.context.newPage();
  await panel.goto(`${extension}/sidepanel.html?task=${task.id}`);
  const waiting = panel.locator(".tray .item");
  const pdf = Buffer.from("%PDF-1.4\n% a report\n");

  // The paperclip opens the file chooser.
  const [chooser] = await Promise.all([
    panel.waitForEvent("filechooser"),
    panel.getByTitle("Attach files").click(),
  ]);
  await chooser.setFiles({
    name: "build.log",
    mimeType: "text/plain",
    buffer: Buffer.from("all green\n"),
  });
  await expect(waiting).toHaveText(["build.log · 1 KiB"]);

  // A picture pasted into the box waits as a thumbnail.
  const shot = { name: "after.png", type: "image/png", base64: ONE_PIXEL };
  expect(await hand(panel, "textarea", "paste", [shot])).toBe(true);
  await expect(panel.locator(".tray .thumb")).toHaveJSProperty("naturalWidth", 1);

  // A file dropped anywhere on the panel goes to the box.
  const report = { name: "report.pdf", type: "application/pdf", base64: pdf.toString("base64") };
  expect(await hand(panel, "body", "drop", [report])).toBe(true);
  await expect(waiting).toHaveText([/^build\.log/, /^after\.png/, /^report\.pdf · 1 KiB$/]);

  // With text in the clipboard too, as after copying cells, the paste is the text's.
  expect(await hand(panel, "textarea", "paste", [shot], "A1\tB1")).toBe(false);
  await expect(waiting).toHaveCount(3);

  // A file taken off again is not sent, and one over the limit is not taken.
  const notes = { name: "notes.txt", type: "text/plain", base64: "bm90ZXM=" };
  await hand(panel, "textarea", "paste", [notes]);
  await panel.getByTitle("Take notes.txt off").click();
  await expect(waiting).toHaveCount(3);
  const huge = Buffer.alloc(10 * 1024 * 1024 + 1).toString("base64");
  await hand(panel, "textarea", "paste", [{ name: "huge.bin", type: "", base64: huge }]);
  await expect(panel.locator("footer .error")).toHaveText(
    "Over 10 MiB, which Tasket does not take: huge.bin",
  );
  await expect(waiting).toHaveCount(3);

  // The files alone are a comment.
  await panel.getByRole("button", { name: "Comment" }).click();
  await expect(waiting).toHaveCount(0);
  const { comments } = await api("GET", `/tasks/${task.id}`);
  expect(comments).toHaveLength(1);
  expect(comments[0]).toMatchObject({ body: "", author: { kind: "user" } });
  expect(comments[0].attachments).toMatchObject([
    { name: "build.log", mime: "text/plain", size: 10 },
    { name: "after.png", mime: "image/png", width: 1, height: 1 },
    { name: "report.pdf", mime: "application/pdf", size: pdf.length },
  ]);
  const sent = Buffer.from(
    await api<ArrayBuffer>("GET", `/attachments/${comments[0].attachments[2].id}`),
  );
  expect(sent.equals(pdf)).toBe(true);

  // In the chat the picture shows and the files are lines.
  const said = panel.locator(`#c${comments[0].id}`);
  await expect(said.locator("img.shot")).toHaveJSProperty("naturalWidth", 1);
  await expect(said.getByTitle("Download build.log")).toBeVisible();
  await expect(said.getByTitle("Download report.pdf")).toBeVisible();

  // On the list nothing takes a drop, and the panel stays where it is.
  await panel.getByTitle("All tasks, questions and news").click();
  await expect(panel.getByRole("heading", { name: "Open tasks" })).toBeVisible();
  expect(await hand(panel, "body", "drop", [report])).toBe(true);
  await expect(panel.getByRole("heading", { name: "Open tasks" })).toBeVisible();
});
