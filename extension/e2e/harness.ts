// What the end-to-end tests share: a throwaway Tasket server, the page of a small shop,
// and a Chromium with the extension's e2e build (`pnpm e2e`). The tasket binary comes from
// `cargo build`, or TASKET_BIN.

import { chromium, expect, type BrowserContext, type Page, type Worker } from "@playwright/test";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const HERE = import.meta.dirname;
const TASKET = process.env.TASKET_BIN ?? resolve(HERE, "../../target/debug/tasket");
const EXTENSION = resolve(HERE, "../.output/chrome-mv3-e2e");

export interface Harness {
  /** The server's data dir, gone when the tests are. */
  dataDir: string;
  port: number;
  shopUrl: string;
  context: BrowserContext;
  /** A call to the server with its own token, as the app makes it. */
  api<T = any>(method: string, path: string, body?: unknown): Promise<T>;
  serviceWorker(): Promise<Worker>;
  /** `chrome-extension://<id>`, with the extension paired as the user pairs it. */
  paired(): Promise<string>;
  /** The open tab at this address, as the panel is opened for it. */
  tabOf(url: string): Promise<number>;
  stop(): Promise<void>;
}

export async function start(): Promise<Harness> {
  const dataDir = mkdtempSync(join(tmpdir(), "tasket-e2e-"));
  const tasket = spawn(TASKET, ["serve", "--port", "0", "--no-notifications"], {
    env: { ...process.env, TASKET_DATA_DIR: dataDir },
    stdio: "ignore",
  });
  const info = join(dataDir, "server.json");
  for (let tries = 0; !existsSync(info); tries++) {
    if (tries > 100) throw new Error(`${TASKET} did not start`);
    await new Promise((done) => setTimeout(done, 100));
  }
  const port: number = JSON.parse(readFileSync(info, "utf8")).port;
  const token = readFileSync(join(dataDir, "token"), "utf8").trim();

  const page = readFileSync(join(HERE, "shop.html"));
  const shop = createServer((_, response) => {
    response.writeHead(200, { "Content-Type": "text/html" }).end(page);
  });
  await new Promise<void>((done) => shop.listen(0, "127.0.0.1", done));
  const shopUrl = `http://localhost:${(shop.address() as AddressInfo).port}`;

  const context = await chromium.launchPersistentContext("", {
    channel: "chromium",
    headless: true,
    args: [`--disable-extensions-except=${EXTENSION}`, `--load-extension=${EXTENSION}`],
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

  const serviceWorker = async () =>
    context.serviceWorkers()[0] ?? context.waitForEvent("serviceworker");

  // The extension shows its options page at install, in a blank tab when one is in front.
  // Waited for here, so that it never lands in a page a test has just opened.
  await expect
    .poll(() => context.pages().some((open) => open.url().endsWith("/options.html")))
    .toBe(true);

  let extension: string | undefined;
  /** Pairing, as the user does it: `tasket pair` shows a code, the options page takes it. */
  async function paired(): Promise<string> {
    if (extension) return extension;
    const origin = `chrome-extension://${new URL((await serviceWorker()).url()).host}`;
    const { code } = await api("POST", "/pair/codes");
    const options = await context.newPage();
    await options.goto(`${origin}/options.html`);
    await options.fill("#port", String(port));
    await options.fill("#code", code);
    await options.click("button[type=submit]");
    await expect(options.locator("#paired")).toHaveText(`Paired with Tasket on port ${port}.`);
    await options.close();
    extension = origin;
    return origin;
  }

  async function tabOf(url: string): Promise<number> {
    return (await serviceWorker()).evaluate(async (url) => {
      const tabs: { id: number; url?: string }[] = await (globalThis as any).chrome.tabs.query({});
      return tabs.find((tab) => tab.url?.startsWith(url))!.id;
    }, url);
  }

  async function stop(): Promise<void> {
    await context.close();
    shop.close();
    tasket.kill();
    rmSync(dataDir, { recursive: true, force: true });
  }

  return { dataDir, port, shopUrl, context, api, serviceWorker, paired, tabOf, stop };
}

/** A badge or a note of the pins, as it is drawn. */
export interface Part {
  /** Its classes: `pin queued`, `note`. */
  classes: string[];
  text: string;
  x: number;
  y: number;
  width: number;
}

/** The pins' badges and notes, read through their closed shadow root as DevTools reads it. */
export async function overlayParts(context: BrowserContext, page: Page): Promise<Part[]> {
  type Node = {
    nodeId: number;
    localName?: string;
    nodeValue?: string;
    attributes?: string[];
    children?: Node[];
    shadowRoots?: Node[];
  };
  const text = (node: Node): string =>
    (node.nodeValue ?? "") + (node.children ?? []).map(text).join(" ");
  const cdp = await context.newCDPSession(page);
  try {
    const { root } = (await cdp.send("DOM.getDocument", { depth: -1, pierce: true })) as {
      root: Node;
    };
    const found: Part[] = [];
    const walk = async (node: Node, inPins: boolean): Promise<void> => {
      const attributes = new Map<string, string>();
      for (let i = 0; i + 1 < (node.attributes ?? []).length; i += 2) {
        attributes.set(node.attributes![i]!, node.attributes![i + 1]!);
      }
      const classes = (attributes.get("class") ?? "").split(" ");
      if (inPins && (classes[0] === "pin" || classes[0] === "note")) {
        // A part that is not drawn has no box.
        const box = (await cdp
          .send("DOM.getBoxModel", { nodeId: node.nodeId })
          .catch(() => null)) as { model: { border: number[] } } | null;
        if (!box) return;
        const [left, top, right] = box.model.border as [number, number, number];
        found.push({ classes, text: text(node).trim(), x: left, y: top, width: right - left });
        return;
      }
      const inside = inPins || node.localName === "tasket-pins";
      for (const child of [...(node.shadowRoots ?? []), ...(node.children ?? [])]) {
        await walk(child, inside);
      }
    };
    await walk(root, false);
    return found;
  } finally {
    await cdp.detach();
  }
}

/** A file to hand a box, with its bytes as base64. */
export interface Handed {
  name: string;
  type: string;
  base64: string;
}

/** A PNG of one pixel. */
export const ONE_PIXEL =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

/**
 * Pastes files into what `selector` finds in the page, or drops them on it: the event a
 * paste or a drop from the file manager sends, built in the page. `text` is what the
 * clipboard holds as text beside them. Answers whether something took the event.
 */
export function hand(
  page: Page,
  selector: string,
  how: "paste" | "drop",
  files: Handed[],
  text = "",
): Promise<boolean> {
  return page.evaluate(
    ({ selector, how, files, text }) => {
      const carried = new DataTransfer();
      for (const file of files) {
        const bytes = Uint8Array.from(atob(file.base64), (char) => char.charCodeAt(0));
        carried.items.add(new File([bytes], file.name, { type: file.type }));
      }
      if (text) carried.setData("text/plain", text);
      const common = { bubbles: true, cancelable: true, composed: true };
      const event =
        how === "paste"
          ? new ClipboardEvent("paste", { ...common, clipboardData: carried })
          : new DragEvent("drop", { ...common, dataTransfer: carried });
      return !document.querySelector(selector)!.dispatchEvent(event);
    },
    { selector, how, files, text },
  );
}
