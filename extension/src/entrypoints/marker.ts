// The side panel's marker: outlines the element a task is about on the page, as the picker
// outlines what it picks, while the user points at the task's selector in the side panel,
// and for a moment after a click on its eye, which also scrolls the element into view.
// The background puts this script into the tab, then tells it what to show; it answers
// whether the page has the element.

import { browser, defineUnlistedScript } from "#imports";
import type { MarkerRequest } from "@/lib/messages";
import { findAnchor } from "@/lib/pins";

/** The marker running in this page, so that a second injection does not add another. */
const RUNNING = Symbol.for("tasket.marker");
/** How long the eye's click keeps the outline after the pointer has left. */
const HELD_FOR = 2500;
/**
 * How long pointing keeps it unless the side panel says so again, which it does every
 * second while the pointer stays: a hide that never comes costs a moment of outline.
 */
const POINTED_FOR = 1500;

const STYLE = `
:host { all: initial; }
.box { position: fixed; z-index: 2147483647; box-sizing: border-box; pointer-events: none;
  border: 2px solid #4750d4; background: rgba(71, 80, 212, 0.12); border-radius: 3px; }
.box[hidden] { display: none; }
`;

interface Running {
  /** Whether the extension that started it is still there. */
  alive: () => boolean;
  stop: () => void;
}

export default defineUnlistedScript(() => {
  const page = window as unknown as Record<symbol, Running | undefined>;
  // An update or a reload of the extension leaves its last script in the page; this one
  // takes over from it.
  const running = page[RUNNING];
  if (running?.alive()) return;
  running?.stop();
  const marker = new Marker();
  page[RUNNING] = { alive: () => !!browser.runtime?.id, stop: () => marker.stop() };
});

class Marker {
  private readonly host = document.createElement("tasket-marker");
  private readonly box = document.createElement("div");
  private element: Element | null = null;
  private pointedUntil = 0;
  private heldUntil = 0;
  private frame = 0;

  constructor() {
    const root = this.host.attachShadow({ mode: "closed" });
    const style = document.createElement("style");
    style.textContent = STYLE;
    this.box.className = "box";
    this.box.hidden = true;
    root.append(style, this.box);
    document.documentElement.append(this.host);
    browser.runtime.onMessage.addListener(this.onMessage);
  }

  stop(): void {
    try {
      browser.runtime.onMessage.removeListener(this.onMessage);
    } catch {
      // The extension that added it is gone, and its listener with it.
    }
    cancelAnimationFrame(this.frame);
    this.host.remove();
  }

  private readonly onMessage = (
    message: unknown,
    _sender: unknown,
    respond: (found: boolean) => void,
  ): undefined => {
    const told = message as MarkerRequest | null;
    if (told?.type === "show-element") {
      respond(this.show(told.element, told.scroll));
    } else if (told?.type === "hide-element") {
      this.pointedUntil = 0;
      this.follow();
    }
    return undefined;
  };

  /** Pointed at, or clicked with `scroll`: then held for a moment, and brought into view. */
  private show(selector: string, scroll: boolean): boolean {
    // A page that rebuilds its document may have taken the outline's host away.
    if (!this.host.isConnected) document.documentElement.append(this.host);
    this.element = findAnchor(selector);
    if (!this.element) {
      this.box.hidden = true;
      return false;
    }
    this.pointedUntil = Date.now() + POINTED_FOR;
    if (scroll) {
      this.heldUntil = Date.now() + HELD_FOR;
      this.element.scrollIntoView({ block: "center", behavior: "smooth" });
    }
    this.follow();
    return true;
  }

  /** Keeps the outline on its element as the page scrolls and moves, while it is shown. */
  private readonly follow = (): void => {
    cancelAnimationFrame(this.frame);
    const shown = Date.now() < Math.max(this.pointedUntil, this.heldUntil);
    if (!shown || !this.element?.isConnected) {
      this.box.hidden = true;
      return;
    }
    const rect = this.element.getBoundingClientRect();
    Object.assign(this.box.style, {
      left: `${rect.left - 2}px`,
      top: `${rect.top - 2}px`,
      width: `${rect.width + 4}px`,
      height: `${rect.height + 4}px`,
    });
    this.box.hidden = false;
    this.frame = requestAnimationFrame(this.follow);
  };
}
