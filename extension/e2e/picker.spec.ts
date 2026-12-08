// The case Tasket started from (plan section 1): on a page with a "Save..." button the
// user picks the button, types a comment and files it for an agent. Runs against a
// throwaway Tasket server and the extension's e2e build (`pnpm e2e`); the tasket binary
// comes from `cargo build`, or TASKET_BIN.

import { chromium, expect, test, type BrowserContext, type Worker } from "@playwright/test";
import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createServer as createViteServer } from "vite";
import tasketSource from "../../integrations/vite-plugin/index.js";

const HERE = import.meta.dirname;
const TASKET = process.env.TASKET_BIN ?? resolve(HERE, "../../target/debug/tasket");
const EXTENSION = resolve(HERE, "../.output/chrome-mv3-e2e");
const COMMENT = "Remove the ... in the button";

let dataDir: string;
let tasket: ChildProcess;
let port: number;
let token: string;
let shop: Server;
let shopUrl: string;
let context: BrowserContext;

test.beforeAll(async () => {
  dataDir = mkdtempSync(join(tmpdir(), "tasket-e2e-"));
  tasket = spawn(TASKET, ["serve", "--port", "0", "--no-notifications"], {
    env: { ...process.env, TASKET_DATA_DIR: dataDir },
    stdio: "ignore",
  });
  const info = join(dataDir, "server.json");
  for (let tries = 0; !existsSync(info); tries++) {
    if (tries > 100) throw new Error(`${TASKET} did not start`);
    await new Promise((done) => setTimeout(done, 100));
  }
  port = JSON.parse(readFileSync(info, "utf8")).port;
  token = readFileSync(join(dataDir, "token"), "utf8").trim();

  const page = readFileSync(join(HERE, "shop.html"));
  shop = createServer((_, response) => {
    response.writeHead(200, { "Content-Type": "text/html" }).end(page);
  });
  await new Promise<void>((done) => shop.listen(0, "127.0.0.1", done));
  shopUrl = `http://localhost:${(shop.address() as AddressInfo).port}`;

  context = await chromium.launchPersistentContext("", {
    channel: "chromium",
    headless: true,
    args: [`--disable-extensions-except=${EXTENSION}`, `--load-extension=${EXTENSION}`],
  });
});

test.afterAll(async () => {
  await context?.close();
  shop?.close();
  tasket?.kill();
  if (dataDir) rmSync(dataDir, { recursive: true, force: true });
});

async function api<T = any>(method: string, path: string, body?: unknown): Promise<T> {
  const response = await fetch(`http://127.0.0.1:${port}${path}`, {
    method,
    headers: {
      Authorization: `Bearer ${token}`,
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!response.ok) {
    throw new Error(`${method} ${path}: ${response.status} ${await response.text()}`);
  }
  const type = response.headers.get("content-type") ?? "";
  return (type.includes("json") ? response.json() : response.arrayBuffer()) as Promise<T>;
}

async function serviceWorker(): Promise<Worker> {
  return context.serviceWorkers()[0] ?? context.waitForEvent("serviceworker");
}

let paired = false;

/** Pairing, as the user does it: `tasket pair` shows a code, the options page takes it. */
async function pair(extension: string): Promise<void> {
  if (paired) return;
  const { code } = await api("POST", "/pair/codes");
  const options = await context.newPage();
  await options.goto(`${extension}/options.html`);
  await options.fill("#port", String(port));
  await options.fill("#code", code);
  await options.click("button[type=submit]");
  await expect(options.locator("#paired")).toHaveText(`Paired with Tasket on port ${port}.`);
  await options.close();
  paired = true;
}

/** The open tab at this address, as the panel is opened for it. */
async function tabOf(worker: Worker, url: string): Promise<number> {
  return worker.evaluate(async (url) => {
    const tabs: { id: number; url?: string }[] = await (globalThis as any).chrome.tabs.query({});
    return tabs.find((tab) => tab.url?.startsWith(url))!.id;
  }, url);
}

test("a picked element becomes a task with its context and a screenshot", async ({}, info) => {
  const worker = await serviceWorker();
  const extension = `chrome-extension://${new URL(worker.url()).host}`;
  await pair(extension);

  const agent = await api("POST", "/agents/register", {
    client: "claude-code",
    session_key: "e2e",
    cwd: "/work/shop-web",
    project: "shop-web",
  });
  await api("PATCH", `/agents/${agent.id}`, { note: "fixing the order form" });

  const page = await context.newPage();
  await page.goto(`${shopUrl}/orders?id=1042`);
  const tabId = await tabOf(worker, shopUrl);

  // The panel asks which project the new site is, then offers the agent.
  const popup = await context.newPage();
  await popup.goto(`${extension}/popup.html?tab=${tabId}`);
  await popup.selectOption("#project", "shop-web");
  await popup.getByRole("button", { name: "Save" }).click();
  await expect(popup.getByText("Project:")).toContainText("shop-web");
  await expect(popup.locator("#target option:checked")).toHaveText(
    `${agent.name} (fixing the order form)`,
  );
  await popup.getByRole("button", { name: "Pick element" }).click();

  await page.bringToFront();
  const picking = () => page.evaluate(() => !!document.querySelector("tasket-picker"));
  await expect.poll(picking).toBe(true);
  const save = page.getByRole("button", { name: "Save..." });
  await save.hover();
  await save.click();
  // The comment box has the focus; it sits in a closed shadow root.
  await page.keyboard.type(COMMENT);
  await page.keyboard.press("Control+Enter");

  await expect.poll(async () => (await api("GET", "/tasks")).length, { timeout: 15_000 }).toBe(1);
  const { task, attachments } = await api("GET", "/tasks/1");
  expect(task).toMatchObject({
    title: COMMENT,
    body: COMMENT,
    source: "browser",
    project: "shop-web",
    assignee_name: agent.name,
  });
  expect(task.context.page.url).toBe(`${shopUrl}/orders?id=1042`);
  expect(task.context.element).toMatchObject({
    tag: "button",
    role: "button",
    name: "Save...",
    text: "Save...",
  });
  expect(task.context.source).toEqual([
    { file: "src/orders/SaveButton.tsx", line: 12, column: 5 },
    { file: "src/orders/OrderForm.tsx", line: 88, column: 7 },
  ]);
  // No React on the page, so no components.
  expect(task.context.components).toBeUndefined();
  const found = (selector: string) => document.querySelector(selector)?.textContent;
  expect(await page.evaluate(found, task.context.element.selector)).toBe("Save...");
  expect(await page.evaluate(() => (window as any).saved)).toBe(0);

  expect(attachments).toHaveLength(1);
  const png = Buffer.from(await api<ArrayBuffer>("GET", `/attachments/${attachments[0].id}`));
  expect(png.subarray(1, 4).toString()).toBe("PNG");
  const [width, height] = [png.readUInt32BE(16), png.readUInt32BE(20)];
  // The button plus a 32 px margin on each side, at the test browser's 1:1 pixel ratio.
  expect(width).toBeGreaterThan(64);
  expect(width).toBeLessThan(400);
  expect(height).toBeGreaterThan(64);
  expect(height).toBeLessThan(200);
  writeFileSync(info.outputPath("crop.png"), png);

  // The panel lists the task for the page.
  const again = await context.newPage();
  await again.goto(`${extension}/popup.html?tab=${tabId}`);
  await expect(again.getByText(`#1 ${COMMENT}`)).toBeVisible();
  await expect(again.locator("li")).toContainText("queued");

  // Alt+Up from the PIN field picks its label; no field's value leaves the page.
  await again.getByRole("button", { name: "Pick element" }).click();
  await page.bringToFront();
  await expect.poll(picking).toBe(true);
  await page.locator("input[name=pin]").hover();
  await page.keyboard.press("Alt+ArrowUp");
  // A click without moving: a move would point the picker back at the field.
  await page.mouse.down();
  await page.mouse.up();
  await page.keyboard.type("Make the PIN field wider");
  await page.keyboard.press("Control+Enter");
  await expect.poll(async () => (await api("GET", "/tasks")).length, { timeout: 15_000 }).toBe(2);
  const label = (await api("GET", "/tasks/2")).task.context;
  expect(label.element.tag).toBe("label");
  expect(label.element.html).toContain('type="password"');
  expect(JSON.stringify(label)).not.toContain("4711");
});

const APP = resolve(HERE, "react");
/** The plugin's paths start at the repository, which holds the app. */
const IN_REPOSITORY = "extension/e2e/react/";

/** Where `needle` starts in a file of the React app, as Tasket's Vite plugin writes it. */
function at(file: string, needle: string): { file: string; line: number; column: number } {
  const text = readFileSync(join(APP, file), "utf8");
  const before = text.slice(0, text.indexOf(needle)).split("\n");
  return { file: IN_REPOSITORY + file, line: before.length, column: before.at(-1)!.length + 1 };
}

test("an element of a Vite dev build names its file and where it is used", async () => {
  const worker = await serviceWorker();
  const extension = `chrome-extension://${new URL(worker.url()).host}`;
  await pair(extension);
  const agent = await api("POST", "/agents/register", {
    client: "claude-code",
    session_key: "e2e-react",
    cwd: "/work/shop-web",
    project: "shop-web",
  });

  const vite = await createViteServer({
    configFile: false,
    root: APP,
    cacheDir: join(dataDir, "vite"),
    logLevel: "silent",
    plugins: [tasketSource()],
  });
  await vite.listen();
  const url = vite.resolvedUrls!.local[0]!;
  try {
    const page = await context.newPage();
    const complaints: string[] = [];
    page.on("console", (message) => {
      if (["error", "warning"].includes(message.type())) complaints.push(message.text());
    });
    await page.goto(url);
    const save = page.getByRole("button", { name: "Save..." });
    await expect(save).toBeVisible();
    // A component that renders its element without JSX passes the call site on.
    expect(await page.locator(".badge").getAttribute("data-tasket-call")).toBe(
      Object.values(at("src/OrderForm.tsx", "<Badge")).join(":"),
    );

    const popup = await context.newPage();
    await popup.goto(`${extension}/popup.html?tab=${await tabOf(worker, url)}`);
    await popup.selectOption("#project", "shop-web");
    await popup.getByRole("button", { name: "Save" }).click();
    const mine = popup.locator("#target option", { hasText: agent.name });
    await popup.selectOption("#target", (await mine.getAttribute("value"))!);
    await popup.getByRole("button", { name: "Pick element" }).click();

    await page.bringToFront();
    await expect.poll(() => page.evaluate(() => !!document.querySelector("tasket-picker"))).toBe(
      true,
    );
    await save.hover();
    await save.click();
    await page.keyboard.type("Say Save, without the dots");
    await page.keyboard.press("Control+Enter");

    const filed = async () =>
      (await api<{ id: number; title: string }[]>("GET", "/tasks")).find((task) =>
        task.title.startsWith("Say Save"),
      );
    await expect.poll(filed, { timeout: 15_000 }).toBeTruthy();
    const { task } = await api("GET", `/tasks/${(await filed())!.id}`);
    // The markup and attributes leave the source attributes to the source.
    expect(JSON.stringify(task.context.element)).not.toContain("data-tasket");
    // The file that writes the <button>, then the one that uses <SaveButton>.
    expect(task.context.source).toEqual([
      at("src/SaveButton.tsx", "<button"),
      at("src/OrderForm.tsx", "<SaveButton"),
    ]);
    // React's owner chain, read in the page's own world: who wrote it, who rendered that.
    expect(task.context.components).toEqual(["SaveButton", "OrderForm"]);
    // No prop on a Fragment, nothing else React or the page complains about.
    expect(complaints).toEqual([]);

    // The module's source map names the file where it is, for the browser's devtools:
    // Vite writes it relative to the module's own directory.
    const served = await (await fetch(`${url}src/SaveButton.tsx`)).text();
    const inline = /sourceMappingURL=data:application\/json;base64,(\S+)/.exec(served)![1]!;
    const map = JSON.parse(Buffer.from(inline, "base64").toString("utf8"));
    expect(map.sources).toEqual(["SaveButton.tsx"]);
  } finally {
    await vite.close();
  }
});

test("Shift+click picks several elements, and a drag picks a region", async ({}, info) => {
  const worker = await serviceWorker();
  const extension = `chrome-extension://${new URL(worker.url()).host}`;
  await pair(extension);
  const agent = await api("POST", "/agents/register", {
    client: "claude-code",
    session_key: "e2e-several",
    cwd: "/work/shop-web",
    project: "shop-web",
  });
  const url = `${shopUrl}/several`;
  const page = await context.newPage();
  await page.goto(url);
  const tabId = await tabOf(worker, url);

  const pickers = () => page.evaluate(() => document.querySelectorAll("tasket-picker").length);
  const startPicking = async () => {
    // The last picker's host stays for its toast, a few seconds.
    await expect.poll(pickers, { timeout: 10_000 }).toBe(0);
    const popup = await context.newPage();
    await popup.goto(`${extension}/popup.html?tab=${tabId}`);
    const mine = popup.locator("#target option", { hasText: agent.name });
    await popup.selectOption("#target", (await mine.getAttribute("value"))!);
    await popup.getByRole("button", { name: "Pick element" }).click();
    await popup.close();
    await page.bringToFront();
    await expect.poll(pickers).toBe(1);
  };
  const file = async (comment: string) => {
    await page.keyboard.type(comment);
    await page.keyboard.press("Control+Enter");
    const filed = async () =>
      (await api<{ id: number; title: string }[]>("GET", "/tasks")).find(
        (task) => task.title === comment,
      );
    await expect.poll(filed, { timeout: 15_000 }).toBeTruthy();
    const detail = await api("GET", `/tasks/${(await filed())!.id}`);
    expect(detail.attachments).toHaveLength(1);
    const png = Buffer.from(await api<ArrayBuffer>("GET", `/attachments/${detail.attachments[0].id}`));
    writeFileSync(info.outputPath(`${detail.task.id}.png`), png);
    return { context: detail.task.context, size: [png.readUInt32BE(16), png.readUInt32BE(20)] };
  };

  await startPicking();
  await page.getByRole("button", { name: "Cancel" }).click({ modifiers: ["Shift"] });
  await page.getByRole("button", { name: "Save..." }).click();
  const two = await file("Make both buttons the same width");
  expect(two.context.element).toMatchObject({ tag: "button", text: "Cancel" });
  expect(two.context.source).toEqual([{ file: "src/orders/OrderForm.tsx", line: 88, column: 7 }]);
  expect(two.context.more).toHaveLength(1);
  expect(two.context.more[0].element).toMatchObject({ tag: "button", text: "Save..." });
  expect(two.context.more[0].source).toEqual([
    { file: "src/orders/SaveButton.tsx", line: 12, column: 5 },
    { file: "src/orders/OrderForm.tsx", line: 88, column: 7 },
  ]);
  expect(two.context.region).toBeUndefined();
  // Both buttons and the 32 px margin around them.
  const [cancel, save] = [two.context.element.rect, two.context.more[0].element.rect];
  const spans = (from: number, to: number) => Math.round(to - from + 64);
  expect(two.size).toEqual([
    spans(cancel.x, save.x + save.width),
    spans(Math.min(cancel.y, save.y), Math.max(cancel.y + cancel.height, save.y + save.height)),
  ]);

  await page.evaluate(() => (document.body.style.height = "3000px"));
  await startPicking();
  // A drag taken back to where it started picks nothing, neither region nor element.
  await page.mouse.move(20, 60);
  await page.mouse.down();
  await page.mouse.move(80, 120, { steps: 3 });
  await page.mouse.move(21, 61, { steps: 3 });
  await page.mouse.up();
  await page.mouse.move(20, 60);
  await page.mouse.down();
  await page.mouse.move(320, 200, { steps: 5 });
  await page.mouse.up();
  // Scrolled away while writing, the region comes back into view for the shot, at the top.
  await page.mouse.wheel(0, 400);
  await expect.poll(() => page.evaluate(() => scrollY)).toBe(400);
  const region = await file("Tighten the spacing in this part");
  expect(region.context.region).toEqual({ x: 20, y: 0, width: 300, height: 140 });
  expect(region.context.element).toBeUndefined();
  expect(region.size).toEqual([300, 140]);
  // The page saw none of it: the form was not submitted, no text was selected.
  expect(await page.evaluate(() => (window as any).saved)).toBe(0);
  expect(await page.evaluate(() => getSelection()?.toString())).toBe("");
});
