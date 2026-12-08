// What the extension keeps: the connection to the server, per site the target the user
// last filed for, and the sites the user switched pins on for.

import { browser } from "#imports";
import type { Target } from "./messages";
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

/** Match patterns, as `sitePattern` makes them. */
export async function pinnedSites(): Promise<string[]> {
  const stored = await browser.storage.local.get("pinnedSites");
  return (stored.pinnedSites as string[] | undefined) ?? [];
}

export async function setPinnedSites(sites: string[]): Promise<void> {
  await browser.storage.local.set({ pinnedSites: sites });
}

function siteKey(url: string): string {
  return `target:${new URL(url).origin}`;
}
