// Starts Chrome on the dev profile with the dev build of the extension, for scripts/dev.
//
//   node scripts/dev-chrome.mjs --chrome BIN --profile DIR --extension DIR --data DIR
//                               --port N [-- CHROME_ARGS...]
//
// Branded Chrome ignores --load-extension since version 137. An extension loaded through
// the debugging pipe instead is gone at the next start, but its storage, which holds the
// pairing, stays in the profile. So this loads the build at every start, which also makes
// a restart pick up a new build, and holds the pipe while Chrome runs. When the dev server
// at --data and --port does not hold the extension as paired, it is paired through its
// options page, as a user would pair it. SIGTERM closes Chrome as closing its windows
// would, so the profile and the open tabs are saved.

import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { parseArgs } from "node:util";

const { values: options, positionals: chromeArgs } = parseArgs({
  options: {
    chrome: { type: "string" },
    profile: { type: "string" },
    extension: { type: "string" },
    data: { type: "string" },
    port: { type: "string" },
  },
  allowPositionals: true,
});
for (const name of ["chrome", "profile", "extension", "data", "port"]) {
  if (!options[name]) {
    console.error(`dev-chrome: --${name} is missing`);
    process.exit(2);
  }
}

/** The Chrome DevTools protocol over the pipe: messages end with a NUL byte. */
class Pipe {
  constructor(child) {
    this.out = child.stdio[3];
    this.next = 1;
    this.waiting = new Map();
    let buffer = "";
    // Decoded as a stream, so that a character split between two chunks stays whole.
    child.stdio[4].setEncoding("utf8");
    child.stdio[4].on("data", (chunk) => {
      buffer += chunk;
      for (let end; (end = buffer.indexOf("\0")) >= 0; ) {
        const message = JSON.parse(buffer.slice(0, end));
        buffer = buffer.slice(end + 1);
        const waiter = this.waiting.get(message.id);
        if (waiter) {
          this.waiting.delete(message.id);
          waiter(message);
        }
      }
    });
  }

  send(method, params = {}, sessionId = undefined) {
    return new Promise((resolve, reject) => {
      const id = this.next++;
      this.waiting.set(id, (message) =>
        message.error ? reject(new Error(`${method}: ${message.error.message}`)) : resolve(message.result),
      );
      this.out.write(JSON.stringify({ id, method, params, sessionId }) + "\0");
    });
  }
}

/** The dev server's API, with the dev data dir's token. */
async function server(method, path) {
  const token = readFileSync(`${options.data}/token`, "utf8").trim();
  const reply = await fetch(`http://127.0.0.1:${options.port}${path}`, {
    method,
    headers: { Authorization: `Bearer ${token}` },
    signal: AbortSignal.timeout(3000),
  });
  if (!reply.ok) {
    throw new Error(`${method} ${path}: ${reply.status}`);
  }
  return reply.json();
}

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/**
 * Pairs the extension through its options page: only the extension's own pages may ask
 * its service worker to pair (the `pair` request of extension/src/lib/messages.ts). The
 * page opens in a background tab and closes again.
 */
async function pair(pipe, id) {
  const code = await server("POST", "/pair/codes");
  const { targetId } = await pipe.send("Target.createTarget", {
    url: `chrome-extension://${id}/options.html`,
    background: true,
  });
  try {
    const { sessionId } = await pipe.send("Target.attachToTarget", { targetId, flatten: true });
    const evaluate = async (expression) => {
      const { result, exceptionDetails } = await pipe.send(
        "Runtime.evaluate",
        { expression, awaitPromise: true, returnByValue: true },
        sessionId,
      );
      if (exceptionDetails) {
        throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
      }
      return result.value;
    };
    // Attached right away, the tab may not show the page yet.
    for (let tries = 0; (await evaluate("location.protocol").catch(() => "")) !== "chrome-extension:"; tries++) {
      if (tries === 30) {
        throw new Error("the options page did not open");
      }
      await pause(200);
    }
    const request = JSON.stringify({ type: "pair", port: code.port, code: code.code });
    const reply = await evaluate(`chrome.runtime.sendMessage(${request})`);
    if (!reply?.ok) {
      throw new Error(reply?.error ?? "the service worker did not answer");
    }
    return reply.value;
  } finally {
    await pipe.send("Target.closeTarget", { targetId }).catch(() => undefined);
  }
}

const chrome = spawn(
  options.chrome,
  [
    `--user-data-dir=${options.profile}`,
    "--no-first-run",
    "--restore-last-session",
    "--remote-debugging-pipe",
    "--enable-unsafe-extension-debugging",
    ...chromeArgs,
  ],
  { stdio: ["ignore", "inherit", "inherit", "pipe", "pipe"] },
);
const pipe = new Pipe(chrome);
chrome.on("exit", (code, signal) => {
  console.log(`dev-chrome: Chrome ended (${signal ?? code})`);
  process.exit(0);
});
process.on("SIGTERM", () => {
  pipe.send("Browser.close").catch(() => chrome.kill("SIGTERM"));
  // A Chrome that hangs never answers Browser.close.
  setTimeout(() => chrome.kill("SIGKILL"), 8000).unref();
});

try {
  const { id } = await pipe.send("Extensions.loadUnpacked", { path: options.extension });
  console.log(`dev-chrome: loaded ${options.extension} as ${id}`);
  const pairings = await server("GET", "/pairings").catch((err) => {
    console.log(`dev-chrome: not paired, as the dev server cannot be asked: ${err.message}`);
    return null;
  });
  if (pairings?.some((pairing) => pairing.origin === `chrome-extension://${id}`)) {
    console.log(`dev-chrome: paired with the dev server on port ${options.port}`);
  } else if (pairings) {
    const status = await pair(pipe, id);
    console.log(`dev-chrome: paired with the dev server on port ${status.port}`);
  }
} catch (err) {
  console.log(`dev-chrome: failed: ${err.message}`);
}
