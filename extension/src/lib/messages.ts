// What the popup, the options page, the picker and the pins ask the service worker, which
// alone holds the token and talks to the Tasket server.

import { browser } from "#imports";
import type { AgentView } from "@/api/AgentView";
import type { Capture } from "@/api/Capture";
import type { Project } from "@/api/Project";
import type { Task } from "@/api/Task";
import type { Pin } from "./pins";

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

export interface Filed {
  task: Task;
  /** Why the task went without a screenshot. */
  noScreenshot: string | null;
}

export type Request =
  | { type: "status" }
  | { type: "pair"; port: number; code: string }
  | { type: "forget" }
  | { type: "site"; url: string }
  | { type: "tasks"; url: string }
  /** Adds the page's origin to the project's URL prefixes; a new name makes a project. */
  | { type: "map"; url: string; project: string }
  | { type: "choose"; url: string; target: Target }
  | { type: "pick"; tabId: number }
  | { type: "file"; comment: string; target: Target; capture: Capture }
  /** The pins of the page that asks; it names no page, so it learns only of its own. */
  | { type: "pins" }
  /** Pins on or off for the page's site; on once the user grants the extension the site. */
  | { type: "pin-site"; url: string; on: boolean };

export interface Replies {
  status: Status;
  pair: Status;
  forget: Status;
  site: Site;
  tasks: Task[];
  map: Project;
  choose: null;
  pick: null;
  file: Filed;
  /** None when pins are off for the page's site. */
  pins: Pin[] | null;
  "pin-site": null;
}

export type Reply<T> = { ok: true; value: T } | { ok: false; error: string };

export async function ask<R extends Request>(request: R): Promise<Replies[R["type"]]> {
  const reply = (await browser.runtime.sendMessage(request)) as
    | Reply<Replies[R["type"]]>
    | undefined;
  if (!reply) {
    throw new Error("Tasket's service worker did not answer.");
  }
  if (!reply.ok) {
    throw new Error(reply.error);
  }
  return reply.value;
}

export function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
