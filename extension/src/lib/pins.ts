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

/** The sites pins are switched on for, as `sitePattern` makes them. */
export interface PinSites {
  /** Switched on, with Chrome's grant. */
  on: string[];
  /** Switched on, waiting for Chrome's grant until the time given. */
  pending: Record<string, number>;
  /** Granted through the switch: switching off takes back these grants and no others. */
  ours: string[];
}

export const NO_PIN_SITES: PinSites = { on: [], pending: {}, ours: [] };

/**
 * How long a site switched on waits for Chrome's grant. The panel takes a refusal back
 * itself, unless it closed while Chrome asked; then the wait runs out, so that a grant
 * much later, for something else, does not turn pins on.
 */
const PENDING_FOR = 5 * 60_000;

/** The switch turned on: on now if Chrome has granted the site, else waiting for that. */
export function switchedOn(sites: PinSites, site: string, granted: boolean, now: number): PinSites {
  const pending = waiting(sites, now);
  if (!granted) {
    return { ...sites, pending: { ...pending, [site]: now + PENDING_FOR } };
  }
  const asked = site in pending;
  delete pending[site];
  return {
    on: added(sites.on, site),
    pending,
    ours: asked ? added(sites.ours, site) : sites.ours,
  };
}

export function switchedOff(sites: PinSites, site: string, now: number): PinSites {
  const pending = waiting(sites, now);
  delete pending[site];
  return {
    on: sites.on.filter((on) => on !== site),
    pending,
    ours: sites.ours.filter((ours) => ours !== site),
  };
}

/**
 * Chrome granted something: the sites waiting for it that it covers are on. The grant is
 * the switch's only where it names the site itself; one for every site came from Chrome's
 * menu.
 */
export function grantedNow(
  sites: PinSites,
  isGranted: (site: string) => boolean,
  isNamed: (site: string) => boolean,
  now: number,
): PinSites {
  const pending = waiting(sites, now);
  const granted = Object.keys(pending).filter(isGranted);
  for (const site of granted) delete pending[site];
  return {
    on: granted.reduce(added, sites.on),
    pending,
    ours: granted.filter(isNamed).reduce(added, sites.ours),
  };
}

/** Chrome took grants back, in its settings: those sites are off, until switched on again. */
export function withoutRevoked(sites: PinSites, isGranted: (site: string) => boolean): PinSites {
  return { ...sites, on: sites.on.filter(isGranted), ours: sites.ours.filter(isGranted) };
}

function waiting(sites: PinSites, now: number): Record<string, number> {
  return Object.fromEntries(Object.entries(sites.pending).filter(([, until]) => until > now));
}

function added(list: string[], site: string): string[] {
  return list.includes(site) ? list : [...list, site];
}
