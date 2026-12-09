import { browser } from "#imports";

/**
 * Opens the side panel of a window: Chrome's, or Firefox's sidebar with the same page.
 * Both open only in the user's own click, so call it before anything is awaited.
 */
export function openPanel(windowId: number): void {
  const firefox = (browser as unknown as { sidebarAction?: { open(): Promise<void> } })
    .sidebarAction;
  const opening = browser.sidePanel ? browser.sidePanel.open({ windowId }) : firefox?.open();
  void opening?.catch(() => undefined);
}
