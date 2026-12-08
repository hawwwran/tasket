// The service worker: the one part of the extension that holds the token and calls the
// Tasket server. The popup, the options page and the picker ask it by message.

import { browser, defineBackground, type Browser } from "#imports";
import type { AgentView } from "@/api/AgentView";
import type { Attachment } from "@/api/Attachment";
import type { NewProject } from "@/api/NewProject";
import type { NewTask } from "@/api/NewTask";
import type { Project } from "@/api/Project";
import type { ProjectPatch } from "@/api/ProjectPatch";
import type { Task } from "@/api/Task";
import { installComponentReader, READER_ARGS } from "@/lib/components";
import { errorText, type Filed, type Replies, type Request, type Site } from "@/lib/messages";
import {
  grantedNow,
  pinsOf,
  sitePattern,
  switchedOff,
  switchedOn,
  withoutRevoked,
  type Pin,
} from "@/lib/pins";
import { crop } from "@/lib/screenshot";
import { call, pair, type Connection } from "@/lib/server";
import {
  connection,
  lastTarget,
  pinSites,
  setConnection,
  setLastTarget,
  setPinSites,
} from "@/lib/settings";
import { addressing, choices, preferred } from "@/lib/targets";

/** All a page's picker and pins may ask: the rest is for the extension's own pages. */
const FROM_PAGES: Request["type"][] = ["site", "file", "pins"];
/** The id the pins script is registered under. */
const PINS = "tasket-pins";
let pinning = Promise.resolve();

/**
 * One change to the pins' sites at a time, in the order asked: the panel's "off" after a
 * refusal comes after its "on".
 */
function serially(change: () => Promise<void>): Promise<void> {
  pinning = pinning.catch(() => undefined).then(change);
  return pinning;
}

export default defineBackground(() => {
  // Chrome installs the released extension at a start without asking, so the options
  // page shows itself, to pair with the code the app or `tasket pair` shows.
  browser.runtime.onInstalled.addListener(async ({ reason }) => {
    if (reason === "install" && !(await connection())) {
      await browser.runtime.openOptionsPage();
    }
    // An update takes the pins out of the open tabs, and maybe the registration with them.
    await registerPins().catch(() => undefined);
    await showPins((await pinSites()).on);
  });
  // A cheap re-sync at each start, of the registration with the sites still granted.
  browser.runtime.onStartup.addListener(() => void registerPins().catch(() => undefined));
  // The user grants a site from the panel's switch, or takes it back in Chrome's settings.
  // A grant may be broader than a site, `<all_urls>` from Chrome's site access menu.
  browser.permissions.onAdded.addListener(async ({ origins = [] }) => {
    await serially(async () => {
      const sites = await pinSites();
      const granted = await grantedOf(Object.keys(sites.pending));
      const isGranted = (site: string) => granted.has(site);
      await setPinSites(grantedNow(sites, isGranted, (site) => origins.includes(site), Date.now()));
    });
    await registerPins().catch(() => undefined);
    await showPins((await pinSites()).on);
  });
  browser.permissions.onRemoved.addListener(async () => {
    await serially(async () => {
      const sites = await pinSites();
      const granted = await grantedOf([...sites.on, ...sites.ours]);
      await setPinSites(withoutRevoked(sites, (site) => granted.has(site)));
    });
    await registerPins().catch(() => undefined);
  });
  browser.runtime.onMessage.addListener((request: Request, sender, sendResponse) => {
    answer(request, sender).then(
      (value) => sendResponse({ ok: true, value }),
      (error: unknown) => sendResponse({ ok: false, error: errorText(error) }),
    );
    return true;
  });
});

async function answer(
  request: Request,
  sender: Browser.runtime.MessageSender,
): Promise<Replies[Request["type"]]> {
  const ownPage = sender.url?.startsWith(browser.runtime.getURL("/")) ?? false;
  if (!ownPage && !FROM_PAGES.includes(request.type)) {
    throw new Error(`a page may not ask for ${request.type}`);
  }
  switch (request.type) {
    case "status":
      return status();
    case "pair":
      await setConnection(await pair(request.port, request.code));
      return status();
    case "forget":
      await setConnection(null);
      return status();
    case "site":
      return site(await paired(), request.url);
    case "tasks":
      return pageTasks(await paired(), request.url);
    case "map":
      return map(await paired(), request.url, request.project);
    case "choose":
      await setLastTarget(request.url, request.target);
      return null;
    case "pick":
      // The picker reads React's components through it; a page it cannot reach still
      // gets the picker.
      await browser.scripting
        .executeScript({
          target: { tabId: request.tabId },
          world: "MAIN",
          func: installComponentReader,
          args: [...READER_ARGS, browser.runtime.getManifest().version],
        })
        .catch(() => undefined);
      await browser.scripting.executeScript({
        target: { tabId: request.tabId },
        files: ["/picker.js"],
      });
      return null;
    case "file": {
      if (!sender.tab?.id || sender.tab.windowId === undefined) {
        throw new Error("only the picker in a tab files tasks");
      }
      return file(await paired(), sender.tab, request);
    }
    case "pins":
      if (!sender.url) {
        throw new Error("only a page has pins");
      }
      return pins(sender.url);
    case "pin-site":
      await serially(() => pinSite(request.url, request.on));
      return null;
  }
}

async function status(): Promise<Replies["status"]> {
  const known = await connection();
  return { paired: known !== null, port: known?.port ?? null };
}

async function paired(): Promise<Connection> {
  const known = await connection();
  if (!known) {
    throw new Error("Tasket is not paired yet: open the extension's options.");
  }
  return known;
}

async function site(server: Connection, url: string): Promise<Site> {
  const [found, projects, agents] = await Promise.all([
    call<Project[]>(server, "GET", `/projects?url=${encodeURIComponent(url)}`),
    call<Project[]>(server, "GET", "/projects"),
    call<AgentView[]>(server, "GET", "/agents"),
  ]);
  const project = found[0] ?? null;
  const target = preferred(choices(agents, project), await lastTarget(url));
  const pins = (await grantedSites()).includes(sitePattern(url));
  return { project, projects, agents, target, pins };
}

/** The tasks filed from this page, newest first. */
async function pageTasks(server: Connection, url: string): Promise<Task[]> {
  const tasks = await call<Task[]>(server, "GET", `/tasks?page=${encodeURIComponent(url)}`);
  return tasks.sort((a, b) => b.created_at - a.created_at).slice(0, 5);
}

/** None, which stops the page's pins, when the site is off or nothing is paired. */
async function pins(url: string): Promise<Pin[] | null> {
  const server = await connection();
  if (!server || !(await grantedSites()).includes(sitePattern(url))) {
    return null;
  }
  const query = `page=${encodeURIComponent(url)}&open=true`;
  return pinsOf(await call<Task[]>(server, "GET", `/tasks?${query}`));
}

/**
 * Pins for the page's site, on or off. On takes effect once the user grants the site,
 * which the panel asks for: the panel says "on" again then, or `permissions.onAdded`
 * finds the grant if the panel closed while Chrome asked.
 */
async function pinSite(url: string, on: boolean): Promise<void> {
  if (!/^https?:/.test(url)) {
    throw new Error("pins are for web pages");
  }
  const pattern = sitePattern(url);
  const sites = await pinSites();
  if (on) {
    const granted = await browser.permissions.contains({ origins: [pattern] });
    await setPinSites(switchedOn(sites, pattern, granted, Date.now()));
    await registerPins();
    await showPins([pattern]);
    return;
  }
  await setPinSites(switchedOff(sites, pattern, Date.now()));
  for (const tab of await browser.tabs.query({ url: pattern })) {
    if (tab.id !== undefined) {
      await browser.tabs.sendMessage(tab.id, { type: "pins-off" }).catch(() => undefined);
    }
  }
  await registerPins();
  // A grant the user gave otherwise, in Chrome's site access menu, stays.
  if (sites.ours.includes(pattern)) {
    await browser.permissions.remove({ origins: [pattern] }).catch(() => undefined);
  }
}

/** The sites switched on that Chrome still grants. */
async function grantedSites(): Promise<string[]> {
  return [...(await grantedOf((await pinSites()).on))];
}

async function grantedOf(sites: string[]): Promise<Set<string>> {
  const granted = await Promise.all(
    sites.map((site) => browser.permissions.contains({ origins: [site] })),
  );
  return new Set(sites.filter((_, index) => granted[index]));
}

let registering = Promise.resolve();

/**
 * The pins script, for the pages of those sites that load from now on. One at a time: two
 * at once would both register the script's id, and the second fail.
 */
function registerPins(): Promise<void> {
  registering = registering.catch(() => undefined).then(register);
  return registering;
}

async function register(): Promise<void> {
  const sites = await grantedSites();
  await browser.scripting.unregisterContentScripts({ ids: [PINS] }).catch(() => undefined);
  if (sites.length > 0) {
    await browser.scripting.registerContentScripts([
      { id: PINS, matches: sites, js: ["/pins.js"], runAt: "document_idle" },
    ]);
  }
}

/** The pins script in the tabs open on these sites, which it is granted, now. */
async function showPins(sites: string[]): Promise<void> {
  const granted = new Set(await grantedSites());
  for (const site of sites.filter((site) => granted.has(site))) {
    for (const tab of await browser.tabs.query({ url: site })) {
      if (tab.id === undefined) continue;
      await browser.scripting
        .executeScript({ target: { tabId: tab.id }, files: ["/pins.js"] })
        .catch(() => undefined);
    }
  }
}

/** Chrome takes two screenshots a second at most. */
const CAPTURE_GAP = 550;
let capturing = Promise.resolve();
let lastCapture = 0;

/**
 * A screenshot of the tab. Captures go one at a time, far enough apart for Chrome, so one
 * filed right after another waits its turn.
 */
function captureTab(tab: Browser.tabs.Tab): Promise<string> {
  const shot = capturing.then(async () => {
    const wait = lastCapture + CAPTURE_GAP - Date.now();
    if (wait > 0) await new Promise((done) => setTimeout(done, wait));
    // The capture is of whichever tab is in front of the window, checked last thing.
    if (!(await browser.tabs.get(tab.id!)).active) {
      throw new Error("the tab was no longer in front");
    }
    lastCapture = Date.now();
    return browser.tabs.captureVisibleTab(tab.windowId!, { format: "png" });
  });
  // Not the screenshot itself, which would stay in memory until the next.
  capturing = shot.then(
    () => undefined,
    () => undefined,
  );
  return shot;
}

async function map(server: Connection, url: string, name: string): Promise<Project> {
  const origin = new URL(url).origin;
  const projects = await call<Project[]>(server, "GET", "/projects");
  const known = projects.find((project) => project.name === name);
  if (!known) {
    const body: NewProject = { name, urls: [origin] };
    return call<Project>(server, "POST", "/projects", body);
  }
  const patch: ProjectPatch = { urls: [...known.urls, origin] };
  return call<Project>(server, "PATCH", `/projects/${encodeURIComponent(name)}`, patch);
}

async function file(
  server: Connection,
  tab: Browser.tabs.Tab,
  request: Extract<Request, { type: "file" }>,
): Promise<Filed> {
  const { capture, comment, target } = request;
  const attachments: number[] = [];
  let noScreenshot: string | null = null;
  try {
    const shot = await captureTab(tab);
    const image = await crop(shot, capture);
    attachments.push((await call<Attachment>(server, "POST", "/attachments", image)).id);
  } catch (error) {
    noScreenshot = errorText(error);
  }
  const { project, agents } = await site(server, capture.page.url);
  const task: NewTask = {
    body: comment,
    source: "browser",
    context: capture,
    attachments,
    ...addressing(target, agents, project),
  };
  const filed = await call<Task>(server, "POST", "/tasks", task);
  await setLastTarget(capture.page.url, target);
  return { task: filed, noScreenshot };
}
