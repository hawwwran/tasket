// What the extension keeps: the connection to the server, per site the target the user
// last filed for, and the sites the user switched pins on for.

import { browser } from "#imports";
import type { Target } from "./messages";
import { NO_PIN_SITES, type PinSites } from "./pins";
import type { Connection } from "./server";

export async function connection(): Promise<Connection | null> {
  const stored = await browser.storage.local.get("connection");
  return (stored.connection as Connection | undefined) ?? null;
}

export async function setConnection(value: Connection | null): Promise<void> {
  if (value) {
    await browser.storage.local.set({ connection: value });
  } else {
    await browser.storage.local.remove("connection");
  }
}

export async function lastTarget(url: string): Promise<Target | null> {
  const key = siteKey(url);
  const stored = await browser.storage.local.get(key);
  return (stored[key] as Target | undefined) ?? null;
}

export async function setLastTarget(url: string, target: Target): Promise<void> {
  await browser.storage.local.set({ [siteKey(url)]: target });
}

export async function pinSites(): Promise<PinSites> {
  const stored = await browser.storage.local.get("pinSites");
  return (stored.pinSites as PinSites | undefined) ?? NO_PIN_SITES;
}

export async function setPinSites(sites: PinSites): Promise<void> {
  await browser.storage.local.set({ pinSites: sites });
}

/** Whether the user hid the pins and notes on every site. */
export async function hidden(): Promise<boolean> {
  return (await browser.storage.local.get("hidden")).hidden === true;
}

export async function setHidden(on: boolean): Promise<void> {
  await browser.storage.local.set({ hidden: on });
}

/** The task the side panel shows; none for its list. Kept for the browser's session. */
const SHOWN = "shownTask";

export async function shownTask(): Promise<number | null> {
  const stored = await browser.storage.session.get(SHOWN);
  return (stored[SHOWN] as number | undefined) ?? null;
}

export async function setShownTask(task: number | null): Promise<void> {
  await browser.storage.session.set({ [SHOWN]: task });
}

/** Calls `listener` when another part of the extension changes the task shown. */
export function onShownTask(listener: (task: number | null) => void): void {
  browser.storage.session.onChanged.addListener((changes) => {
    if (SHOWN in changes) listener((changes[SHOWN]!.newValue as number | null) ?? null);
  });
}

function siteKey(url: string): string {
  return `target:${new URL(url).origin}`;
}
