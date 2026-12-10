// What the popup, the options page, the picker and the pins ask the service worker, which
// alone holds the token and talks to the Tasket server.

import { browser } from "#imports";
import type { AgentView } from "@/api/AgentView";
import type { Capture } from "@/api/Capture";
import type { Inbox } from "@/api/Inbox";
import type { Pick } from "@/api/Pick";
import type { Project } from "@/api/Project";
import type { Task } from "@/api/Task";
import type { TaskDetail } from "@/api/TaskDetail";
import type { Overlays } from "./pins";

/** Who a task is for. */
export type Target =
  | { kind: "agent"; name: string }
  /** Any agent of the page's project. */
  | { kind: "pool" }
  /** Nobody yet. */
  | { kind: "backlog" };

export interface Status {
  paired: boolean;
  port: number | null;
  /** The user hid the pins and notes on every site. */
  hidden: boolean;
}

/** What the popup and the picker show for a page. */
export interface Site {
  /** The project the page belongs to, by its URL prefixes. */
  project: Project | null;
  projects: Project[];
  /** Agents with a live session. */
  agents: AgentView[];
  /** The one last used for this site, else the first that fits. */
  target: Target;
  /** Whether the site shows pins: switched on, and granted. */
  pins: boolean;
}

export interface AllTasks {
  /** Newest first. */
  open: Task[];
  /** The latest closed, last closed first; null unless asked for. */
  closed: Task[] | null;
}

/** The screenshot of what was picked, as an upload for the task to take. */
export interface Shot {
  id: number | null;
  /** Why there is none. */
  problem: string | null;
}

export type Request =
  | { type: "status" }
  | { type: "pair"; port: number; code: string }
  | { type: "forget" }
  | { type: "site"; url: string }
  /** The page's open tasks, newest first. */
  | { type: "tasks"; url: string }
  /** Every open task, and the latest closed ones when asked for. */
  | { type: "all-tasks"; closed: boolean }
  /** Adds the page's origin to the project's URL prefixes; a new name makes a project. */
  | { type: "map"; url: string; project: string }
  | { type: "choose"; url: string; target: Target }
  | { type: "pick"; tabId: number }
  /**
   * Takes the screenshot of what the picker captured, before the files in its box are
   * uploaded: a task's images are kept, and handed to its agent, in the order they came.
   */
  | { type: "shoot"; capture: Capture }
  /** `attachments` are the uploads the task takes, the screenshot among them. */
  | { type: "file"; comment: string; target: Target; capture: Capture; attachments: number[] }
  /**
   * A file for a task or a comment to take, its bytes as base64. Answers the upload's id.
   */
  | { type: "upload"; name: string; mime: string; data: string }
  /**
   * The pins and notes of the page that asks; it names no page, so it learns only of its
   * own.
   */
  | { type: "overlays" }
  /** Pins on or off for the page's site; on once the user grants the extension the site. */
  | { type: "pin-site"; url: string; on: boolean }
  /** Pins and notes hidden on every site, or shown again. */
  | { type: "hide"; on: boolean }
  /** The questions for the user and the tasks with comments not seen yet. */
  | { type: "inbox" }
  | { type: "task"; id: number }
  /**
   * With `attachments`, uploads the comment takes, or `picks` on the points of the
   * question it answers, the body may be empty.
   */
  | {
      type: "comment";
      task: number;
      body: string;
      replyTo: number | null;
      attachments: number[];
      picks: Pick[];
      /** The comment that asks the question the picks are on; none for one of its own. */
      picksOn: number | null;
    }
  /** The user has the task's discussion in view. */
  | { type: "seen"; task: number }
  /** An attachment's bytes as a data URL: an image to show, or any file to hand over. */
  | { type: "image"; id: number }
  /**
   * Opens the task in the side panel, or its list with none, from a click: the background
   * opens the panel before anything else, while Chrome still counts the click.
   */
  | { type: "show-task"; task: number | null }
  /**
   * Outlines the element on the tab's page, from the side panel: `scroll` brings it into
   * view and keeps the outline a moment. Answers whether the page has it.
   */
  | { type: "show-element"; tabId: number; element: string; scroll: boolean }
  | { type: "hide-element"; tabId: number };

/** What the background tells the marker it puts into a tab (entrypoints/marker.ts). */
export type MarkerRequest =
  | { type: "show-element"; element: string; scroll: boolean }
  | { type: "hide-element" };

export interface Replies {
  status: Status;
  pair: Status;
  forget: Status;
  site: Site;
  tasks: Task[];
  "all-tasks": AllTasks;
  map: Project;
  choose: null;
  pick: null;
  shoot: Shot;
  file: Task;
  upload: number;
  /** None when pins are off for the page's site. */
  overlays: Overlays | null;
  "pin-site": null;
  hide: null;
  inbox: Inbox;
  task: TaskDetail;
  comment: TaskDetail;
  seen: null;
  image: string;
  "show-task": null;
  "show-element": boolean;
  "hide-element": null;
}

export type Reply<T> =
  | { ok: true; value: T }
  | { ok: false; error: string; /** The server has no such thing. */ missing: boolean };

/** What was asked for is not on the server: a task that was deleted, for one. */
export class Missing extends Error {}

export async function ask<R extends Request>(request: R): Promise<Replies[R["type"]]> {
  const reply = (await browser.runtime.sendMessage(request)) as
    | Reply<Replies[R["type"]]>
    | undefined;
  if (!reply) {
    throw new Error("Tasket's service worker did not answer.");
  }
  if (!reply.ok) {
    throw reply.missing ? new Missing(reply.error) : new Error(reply.error);
  }
  return reply.value;
}

export function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
