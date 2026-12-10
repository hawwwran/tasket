// Pictures of the extension's surfaces with a little life in them, for the README and for
// a look at a design change. Not a test: it runs only with TASKET_SHOTS set to the
// directory the pictures go to.

import { test, type Page } from "@playwright/test";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { hand, start, type Harness } from "./harness";

const OUT = process.env.TASKET_SHOTS;
let harness: Harness;

test.skip(!OUT, "set TASKET_SHOTS to a directory");
test.beforeAll(async () => {
  harness = await start();
  mkdirSync(OUT!, { recursive: true });
});
test.afterAll(() => harness?.stop());

async function shot(page: Page, name: string, width: number, height?: number): Promise<void> {
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    await page.setViewportSize({ width, height: height ?? 600 });
    await page.waitForTimeout(150);
    await page.screenshot({ path: join(OUT!, `${name}-${scheme}.png`), fullPage: !height });
  }
}

test("pictures", async () => {
  test.setTimeout(180_000);
  const { api, context, shopUrl } = harness;
  const origin = `chrome-extension://${new URL((await harness.serviceWorker()).url()).host}`;
  const options = await context.newPage();
  await options.goto(`${origin}/options.html`);
  await shot(options, "options-pair", 720, 520);
  const extension = await harness.paired();
  await options.reload();
  await shot(options, "options-paired", 720, 520);

  const register = (session: string, note: string) =>
    api("POST", "/agents/register", {
      client: "claude-code",
      session_key: session,
      cwd: "/work/shop-web",
      project: "shop-web",
    }).then(async (agent) => {
      await api("PATCH", `/agents/${agent.id}`, { note });
      return agent;
    });
  const first = await register("shots-1", "order form");
  const second = await register("shots-2", "checkout tests");
  const url = `${shopUrl}/orders?id=1042`;
  const about = (selector: string, tag: string) => ({
    page: { url, title: "Order 1042" },
    element: { selector, tag },
  });
  const dots = await api("POST", "/tasks", {
    body: "Remove the ... in the button",
    source: "browser",
    assignee: first.name,
    context: about("button.css-1x2y3z-SaveButton", "button"),
  });
  const wider = await api("POST", "/tasks", {
    body: "Make the note field wider, it cuts longer notes",
    source: "browser",
    assignee: first.name,
    context: about("input[name=note]", "input"),
  });
  await api("POST", "/tasks", {
    body: "Cancel should ask before it throws the changes away",
    source: "browser",
    project: "shop-web",
    context: about("button[type=button]", "button"),
  });
  await api("POST", "/tasks/next", { agent: first.id, task: wider.id });
  await api("POST", `/tasks/${wider.id}/comments`, {
    body: "The field shares its row with the PIN. I gave it the whole row.",
    by: first.id,
  });
  await api("POST", `/tasks/${wider.id}/complete`, { summary: "Note field takes the row.", by: first.id });
  await api("POST", "/tasks/next", { agent: first.id, task: dots.id });
  await api("POST", `/tasks/${dots.id}/comments`, {
    body: "The label comes from the translations, in four languages. I change all four.",
    by: first.id,
  });
  await api("POST", `/tasks/${dots.id}/comments`, { body: "Yes, all four." });
  await api("POST", `/tasks/${dots.id}/comments`, {
    body: "Czech has a one-character ellipsis instead of three dots. Remove that one too?",
    by: first.id,
    question: true,
    element: "src/orders/SaveButton.tsx:12",
  });
  await api("POST", "/tasks", {
    body: "The checkout tests need a card number. May I use the sandbox one from the README?",
    source: "mcp",
    by: second.id,
    question: true,
  });

  const page = await context.newPage();
  await page.goto(url);
  const tabId = await harness.tabOf(shopUrl);
  const popup = await context.newPage();
  await popup.goto(`${extension}/popup.html?tab=${tabId}`);
  await popup.selectOption("#project", "shop-web");
  await popup.getByRole("button", { name: "Save" }).click();
  await popup.locator("#pins").check();
  await popup.reload();
  await popup.locator("#pins").waitFor();
  await shot(popup, "panel", 360);

  await page.bringToFront();
  await page.waitForTimeout(4000);
  await shot(page, "page", 900, 420);
  // What the boxes are handed: a picture of the page's buttons, and a file.
  const buttons = await page.locator(".actions").screenshot();
  const files = [
    { name: "buttons.png", type: "image/png", base64: buttons.toString("base64") },
    { name: "translations.csv", type: "text/csv", base64: "c2F2ZTtVbG/Fvml0Cg==" },
  ];
  await page.keyboard.down("Alt");
  await page.mouse.move(500, 300);
  await shot(page, "page-alt", 900, 420);
  await page.keyboard.up("Alt");

  const panel = await context.newPage();
  await panel.goto(`${extension}/sidepanel.html`);
  await panel.getByRole("heading", { name: "Questions for you" }).waitFor();
  await shot(panel, "side-list", 400, 760);
  await panel.goto(`${extension}/sidepanel.html?task=${dots.id}`);
  await panel.locator(".said.asks").waitFor();
  await panel.locator(".said.asks").hover();
  await panel.locator(".said.asks").getByRole("button", { name: "Reply" }).click();
  await panel.locator("textarea").fill("Yes, that one too.");
  await shot(panel, "side-task", 400, 760);
  await hand(panel, "textarea", "paste", files);
  await panel.locator(".tray .thumb").waitFor();
  await shot(panel, "side-attach", 400, 760);
  await panel.getByRole("button", { name: "Answer" }).click();
  await panel.locator(".said.mine img.shot").last().waitFor();
  await shot(panel, "side-attached", 400, 760);

  const decide = await api("POST", "/tasks", {
    body: "Before I add the export to the orders page.",
    source: "mcp",
    by: second.id,
    question: true,
    points: [
      {
        ask: "Which format",
        options: [{ text: "CSV", why: "Opens in a spreadsheet as it is." }, { text: "JSON" }],
        recommended: [0],
      },
      {
        ask: "Which columns",
        many: true,
        options: [{ text: "Order" }, { text: "Customer" }, { text: "Note" }],
        recommended: [0, 1],
      },
    ],
  });
  await panel.goto(`${extension}/sidepanel.html?task=${decide.id}`);
  await panel.getByRole("button", { name: "Take the recommended" }).click();
  await panel.getByLabel("A note on point 2").fill("The note only when it is not empty.");
  await shot(panel, "side-question-form", 400, 760);
  await panel.getByRole("button", { name: "Answer" }).click();
  await panel.locator(".chip.done").waitFor();
  await shot(panel, "side-question-answered", 400, 760);

  await popup.bringToFront();
  await popup.getByRole("button", { name: "Pick element" }).click();
  await page.bringToFront();
  await page.locator("input[name=note]").hover();
  await shot(page, "picker", 900, 420);
  await page.locator("input[name=note]").click();
  await page.keyboard.type("Keep the note on one line");
  await shot(page, "picker-form", 900, 420);
  await hand(page, "tasket-picker", "paste", files);
  await shot(page, "picker-attach", 900, 420);
});
