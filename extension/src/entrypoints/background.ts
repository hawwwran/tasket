// The service worker: the one part of the extension that holds the token and calls the
// Tasket server. The popup, the options page and the picker ask it by message.

import { browser, defineBackground, type Browser } from "#imports";
import type { AgentView } from "@/api/AgentView";
import type { Attachment } from "@/api/Attachment";
import type { Capture } from "@/api/Capture";
import type { Inbox } from "@/api/Inbox";
import type { NewComment } from "@/api/NewComment";
import type { NewProject } from "@/api/NewProject";
import type { NewTask } from "@/api/NewTask";
import type { Project } from "@/api/Project";
import type { ProjectPatch } from "@/api/ProjectPatch";
import type { Task } from "@/api/Task";
import type { TaskDetail } from "@/api/TaskDetail";
import { installComponentReader, READER_ARGS } from "@/lib/components";
import {
  errorText,
  type AllTasks,
  type MarkerRequest,
  type Replies,
  type Request,
  type Shot,
  type Site,
} from "@/lib/messages";
import {
  grantedNow,
  notesOf,
  pinsOf,
  sitePattern,
  switchedOff,
  switchedOn,
  withoutRevoked,
  type Overlays,
} from "@/lib/pins";
import { openPanel } from "@/lib/panel";
import { crop } from "@/lib/screenshot";
import { call, image, inbox, isMissing, pair, type Connection } from "@/lib/server";
import {
  connection,
  hidden,
  lastTarget,
  pinSites,
  setConnection,
  setHidden,
  setLastTarget,
  setPinSites,
  setShownTask,
} from "@/lib/settings";
import { addressing, choices, preferred } from "@/lib/targets";

/** All a page's picker and pins may ask: the rest is for the extension's own pages. */
const FROM_PAGES: Request["type"][] = [
  "site",
  "shoot",
  "file",
  "upload",
  "overlays",
  "show-task",
];
/** The alarm that refreshes the toolbar count. */
const COUNT = "tasket-count";
/** Half a minute, Chrome's shortest. */
const COUNT_EVERY_MINUTES = 0.5;
/** The command that hides the pins and notes on every site, and shows them again. */
const TOGGLE_OVERLAYS = "toggle-overlays";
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
  // Alarms outlive the worker but not always an update: asked for at every start of it.
  void browser.alarms.create(COUNT, { periodInMinutes: COUNT_EVERY_MINUTES });
  browser.alarms.onAlarm.addListener((alarm) => {
    if (alarm.name === COUNT) void count();
  });
  void count();
  browser.commands.onCommand.addListener((command) => {
    if (command === TOGGLE_OVERLAYS) void hidden().then((on) => hide(!on));
  });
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
    // Before anything is awaited: Chrome opens the side panel only while it still counts
    // the click the message came from.
    if (request.type === "show-task" && sender.tab?.windowId !== undefined) {
      openPanel(sender.tab.windowId);
    }
    answer(request, sender).then(
      (value) => sendResponse({ ok: true, value }),
      (error: unknown) =>
        sendResponse({ ok: false, error: errorText(error), missing: isMissing(error) }),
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
      void count();
      return status();
    case "forget":
      await setConnection(null);
      void count();
      return status();
    case "site":
      return site(await paired(), request.url);
    case "tasks":
      return pageTasks(await paired(), request.url);
    case "all-tasks":
      return allTasks(await paired(), request.closed);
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
      await inject(request.tabId, "/picker.js");
      return null;
    case "shoot": {
      if (!sender.tab?.id || sender.tab.windowId === undefined) {
        throw new Error("only the picker in a tab takes screenshots");
      }
      return shoot(await paired(), sender.tab, request.capture);
    }
    case "file":
      return file(await paired(), request);
    case "upload":
      return upload(await paired(), request);
    case "overlays":
      if (!sender.url) {
        throw new Error("only a page has pins");
      }
      return overlays(sender.url);
    case "pin-site":
      await serially(() => pinSite(request.url, request.on));
      return null;
    case "hide":
      await hide(request.on);
      return null;
    case "inbox": {
      const waiting = await inbox(await paired());
      await showCount(waiting);
      return waiting;
    }
    case "task":
      return call<TaskDetail>(await paired(), "GET", `/tasks/${request.id}`);
    case "comment": {
      const comment: NewComment = {
        body: request.body,
        question: false,
        answer: false,
        ...(request.replyTo === null ? {} : { reply_to: request.replyTo }),
        attachments: request.attachments,
        picks: request.picks,
        ...(request.picksOn === null ? {} : { picks_on: request.picksOn }),
      };
      const path = `/tasks/${request.task}/comments`;
      const detail = await call<TaskDetail>(await paired(), "POST", path, comment);
      void count();
      return detail;
    }
    case "seen":
      await call<Task>(await paired(), "POST", `/tasks/${request.task}/seen`);
      void count();
      return null;
    case "image":
      return image(await paired(), request.id);
    case "show-task":
      await setShownTask(request.task);
      return null;
    case "show-element": {
      await inject(request.tabId, "/marker.js");
      const shown: MarkerRequest = {
        type: "show-element",
        element: request.element,
        scroll: request.scroll,
      };
      return (await browser.tabs.sendMessage(request.tabId, shown)) === true;
    }
    case "hide-element": {
      const hidden: MarkerRequest = { type: "hide-element" };
      // A tab without the marker has nothing to hide.
      await browser.tabs.sendMessage(request.tabId, hidden).catch(() => undefined);
      return null;
    }
  }
}

/**
 * Puts a script into the tab. The toolbar panel may, as its click grants the tab; the side
 * panel only where that grant still holds or the site's pins are on.
 */
async function inject(tabId: number, file: "/picker.js" | "/marker.js"): Promise<void> {
  try {
    await browser.scripting.executeScript({ target: { tabId }, files: [file] });
  } catch (error) {
    throw new Error(
      `Tasket cannot reach this tab. On a web page, a click on Tasket's toolbar button ` +
        `or its pins switched on there lets it (${errorText(error)}).`,
    );
  }
}

async function status(): Promise<Replies["status"]> {
  const known = await connection();
  return { paired: known !== null, port: known?.port ?? null, hidden: await hidden() };
}

/** The toolbar count: the questions for the user and the tasks with comments not seen. */
async function showCount(inbox: Inbox | null): Promise<void> {
  const waiting = inbox ? inbox.questions.length + inbox.unseen.length : 0;
  await browser.action.setBadgeText({ text: waiting > 0 ? String(waiting) : "" });
  // The app's colour for what waits for the user.
  await browser.action.setBadgeBackgroundColor({ color: "#b4530a" });
  await browser.action.setBadgeTextColor?.({ color: "#ffffff" });
}

/** A page that sees news asks for a count; a few seconds apart is often enough. */
const COUNT_GAP = 5000;
let counted = 0;

async function count(): Promise<void> {
  counted = Date.now();
  const server = await connection();
  const waiting = server ? await inbox(server).catch(() => null) : null;
  // Unpaired while it asked: nothing to count.
  await showCount((await connection()) ? waiting : null).catch(() => undefined);
}

function countSoon(): void {
  if (Date.now() - counted > COUNT_GAP) void count();
}

/** Hides the pins and notes on every site, or shows them again; the count stays. */
async function hide(on: boolean): Promise<void> {
  await setHidden(on);
  for (const site of await grantedSites()) {
    for (const tab of await browser.tabs.query({ url: site })) {
      if (tab.id === undefined) continue;
      const message = { type: "overlays-hidden", hidden: on };
      await browser.tabs.sendMessage(tab.id, message).catch(() => undefined);
    }
  }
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

/** The page's tasks the toolbar panel lists: the open ones only, newest first. */
const PAGE_TASKS = 8;
/** The closed tasks the side panel lists, when asked for. */
const CLOSED_TASKS = 20;

async function pageTasks(server: Connection, url: string): Promise<Task[]> {
  const page = encodeURIComponent(url);
  const tasks = await call<Task[]>(server, "GET", `/tasks?page=${page}&open=true`);
  return tasks.sort((a, b) => b.created_at - a.created_at).slice(0, PAGE_TASKS);
}

/** The closed ones only on request: they pile up, and the side panel asks every 2 s. */
async function allTasks(server: Connection, closed: boolean): Promise<AllTasks> {
  const [open, done] = await Promise.all([
    call<Task[]>(server, "GET", "/tasks?open=true"),
    closed
      ? call<Task[]>(server, "GET", `/tasks?status=done,cancelled&latest=${CLOSED_TASKS}`)
      : null,
  ]);
  return { open: open.sort((a, b) => b.created_at - a.created_at), closed: done };
}

/** None, which stops the page's pins, when the site is off or nothing is paired. */
async function overlays(url: string): Promise<Overlays | null> {
  const server = await connection();
  if (!server || !(await grantedSites()).includes(sitePattern(url))) {
    return null;
  }
  const [tasks, waiting] = await Promise.all([
    call<Task[]>(server, "GET", `/tasks?page=${encodeURIComponent(url)}&open=true`),
    inbox(server, url),
  ]);
  const notes = notesOf(waiting.questions);
  const shown = { pins: pinsOf(tasks), notes, hidden: await hidden() };
  if (notes.length > 0 || shown.pins.some((pin) => pin.fresh)) countSoon();
  return shown;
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
  const projects = await call<Project[]>(server, "GET", "/projects");
  if (!projects.some((project) => project.name === name)) {
    const body: NewProject = { name };
    await call<Project>(server, "POST", "/projects", body);
  }
  // The server moves the prefix that gives the page its project, or maps its origin.
  const patch: ProjectPatch = { page: url };
  return call<Project>(server, "PATCH", `/projects/${encodeURIComponent(name)}`, patch);
}

/** Puts a file on the server, for the task or the comment that is sent next to take. */
async function upload(
  server: Connection,
  request: Extract<Request, { type: "upload" }>,
): Promise<number> {
  const decoded = await fetch(`data:application/octet-stream;base64,${request.data}`);
  // The type is only shown. A header takes no line break, which a file's type could hold.
  const type = /^[\w.+-]+\/[\w.+-]+$/.test(request.mime) ? request.mime : "application/octet-stream";
  const bytes = new Blob([await decoded.arrayBuffer()], { type });
  const query = request.name ? `?name=${encodeURIComponent(request.name)}` : "";
  return (await call<Attachment>(server, "POST", `/attachments${query}`, bytes)).id;
}

/** A task is filed without its screenshot rather than not at all. */
async function shoot(server: Connection, tab: Browser.tabs.Tab, capture: Capture): Promise<Shot> {
  try {
    const image = await crop(await captureTab(tab), capture);
    return { id: (await call<Attachment>(server, "POST", "/attachments", image)).id, problem: null };
  } catch (error) {
    return { id: null, problem: errorText(error) };
  }
}

async function file(
  server: Connection,
  request: Extract<Request, { type: "file" }>,
): Promise<Task> {
  const { capture, comment, target, attachments } = request;
  const { project, agents } = await site(server, capture.page.url);
  const task: NewTask = {
    body: comment,
    source: "browser",
    context: capture,
    attachments,
    question: false,
    ...addressing(target, agents, project),
  };
  const filed = await call<Task>(server, "POST", "/tasks", task);
  await setLastTarget(capture.page.url, target);
  return filed;
}
