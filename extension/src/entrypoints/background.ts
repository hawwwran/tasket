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
import { crop } from "@/lib/screenshot";
import { call, pair, type Connection } from "@/lib/server";
import { connection, lastTarget, setConnection, setLastTarget } from "@/lib/settings";
import { addressing, choices, preferred } from "@/lib/targets";

/** All a page's picker may ask: the rest is for the extension's own pages. */
const FROM_PAGES: Request["type"][] = ["site", "file"];

export default defineBackground(() => {
  // Chrome installs the released extension at a start without asking, so the options
  // page shows itself, to pair with the code the app or `tasket pair` shows.
  browser.runtime.onInstalled.addListener(async ({ reason }) => {
    if (reason === "install" && !(await connection())) {
      await browser.runtime.openOptionsPage();
    }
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
  return { project, projects, agents, target };
}

/** The tasks filed from this page, newest first. */
async function pageTasks(server: Connection, url: string): Promise<Task[]> {
  const tasks = await call<Task[]>(server, "GET", `/tasks?page=${encodeURIComponent(url)}`);
  return tasks.sort((a, b) => b.created_at - a.created_at).slice(0, 5);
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
    const element = capture.element;
    if (!element?.rect || !capture.page.viewport) {
      throw new Error("the element has no position");
    }
    // The capture is of whichever tab is active in the window.
    if (!(await browser.tabs.get(tab.id!)).active) {
      throw new Error("the tab was no longer in front");
    }
    const shot = await browser.tabs.captureVisibleTab(tab.windowId!, { format: "png" });
    const image = await crop(shot, element.rect, capture.page.viewport);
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
