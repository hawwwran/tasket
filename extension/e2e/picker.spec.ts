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

test("a picked element becomes a task with its context and a screenshot", async ({}, info) => {
  const worker = await serviceWorker();
  const extension = `chrome-extension://${new URL(worker.url()).host}`;

  // Pairing, as the user does it: `tasket pair` shows a code, the options page takes it.
  const { code } = await api("POST", "/pair/codes");
  const options = await context.newPage();
  await options.goto(`${extension}/options.html`);
  await options.fill("#port", String(port));
  await options.fill("#code", code);
  await options.click("button[type=submit]");
  await expect(options.locator("#paired")).toHaveText(`Paired with Tasket on port ${port}.`);

  const agent = await api("POST", "/agents/register", {
    client: "claude-code",
    session_key: "e2e",
    cwd: "/work/shop-web",
    project: "shop-web",
  });
  await api("PATCH", `/agents/${agent.id}`, { note: "fixing the order form" });

  const page = await context.newPage();
  await page.goto(`${shopUrl}/orders?id=1042`);
  const tabId = await worker.evaluate(async (url) => {
    const tabs: { id: number; url?: string }[] = await (globalThis as any).chrome.tabs.query({});
    return tabs.find((tab) => tab.url?.startsWith(url))?.id;
  }, shopUrl);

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
