// Pins (plan section 9, Phase 5): the open tasks filed from a page, shown on it as badges
// by the elements they are about while the page is open. The user switches them on per
// site, which grants the extension that site.

import type { Task } from "@/api/Task";
import type { TaskStatus } from "@/api/TaskStatus";

/** What a badge shows of an open task, and no more: it goes into the page. */
export interface Pin {
  id: number;
  title: string;
  status: TaskStatus;
  /** The agent it is for. */
  who: string | null;
  /** The elements it is about, the first first. */
  selectors: string[];
}

/** The tasks about elements, as pins; one about a region alone has nowhere to sit. */
export function pinsOf(tasks: Task[]): Pin[] {
  return tasks.flatMap((task) => {
    const context = task.context;
    const selectors = [context?.element, ...(context?.more ?? []).map((more) => more.element)]
      .filter((element) => !!element)
      .map((element) => element.selector);
    if (selectors.length === 0) return [];
    const who = task.assignee_name ?? null;
    return [{ id: task.id, title: task.title, status: task.status, who, selectors }];
  });
}

/** The match pattern pins are switched on for: the page's host, on every port. */
export function sitePattern(url: string): string {
  const { protocol, hostname } = new URL(url);
  return `${protocol}//${hostname}/*`;
}

const SCREENSHOT = "tasket:screenshot";

/** The picker's screenshot is of the page alone: the pins step aside while it is taken. */
export function screenshotting(taking: boolean): void {
  document.dispatchEvent(new CustomEvent(SCREENSHOT, { detail: taking }));
}

/** Calls `listener` around each screenshot; the returned function stops that. */
export function onScreenshotting(listener: (taking: boolean) => void): () => void {
  const handle = (event: Event) => listener((event as CustomEvent<unknown>).detail === true);
  document.addEventListener(SCREENSHOT, handle);
  return () => document.removeEventListener(SCREENSHOT, handle);
}
