// The pins: the open tasks filed from this page, as badges by the elements they are about
// (plan section 9). The background registers this script for the sites the user switched
// pins on for and puts it into their open tabs. While the page is in view it asks the
// background for the page's pins every few seconds, so a badge follows its task from
// queued to in progress and is gone when the task is done. The badges sit in a closed
// shadow root, so the page's CSS does not reach them.

import { browser, defineUnlistedScript } from "#imports";
import { ask } from "@/lib/messages";
import { onScreenshotting, type Pin } from "@/lib/pins";
import { STATUS } from "@/lib/status";

/** The pins running in this page, so that the registered script and an injected one do not both. */
const RUNNING = Symbol.for("tasket.pins");
const EVERY = 3000;
/** How far a row of badges reaches past its element's right edge, and above its top. */
const PAST_RIGHT = 12;
const ABOVE = 9;

interface Running {
  /** Whether the extension that started it is still there. */
  alive: () => boolean;
  stop: () => void;
}

export default defineUnlistedScript(() => {
  const page = window as unknown as Record<symbol, Running | undefined>;
  // An update or a reload of the extension leaves its last script in the page, maybe in
  // this same world; this one takes over from it.
  const running = page[RUNNING];
  if (running?.alive()) return;
  running?.stop();
  const pins: Pins = new Pins(() => {
    if (page[RUNNING] === mine) delete page[RUNNING];
  });
  const mine: Running = { alive: () => !!browser.runtime?.id, stop: () => pins.stop() };
  page[RUNNING] = mine;
  pins.start();
});

// Badges take no pointer events: the page's clicks, and the picker's, reach the element
// under them.
const STYLE = `
:host { all: initial; }
.row { position: fixed; z-index: 2147483645; display: flex; gap: 3px; pointer-events: none; }
.row[hidden] { display: none; }
.pin { box-sizing: border-box; min-width: 24px; height: 18px; padding: 0 5px;
  border-radius: 9px; color: #fff; text-align: center; white-space: nowrap;
  font: 600 11px/18px system-ui, sans-serif; box-shadow: 0 1px 3px rgba(0, 0, 0, 0.35); }
.queued { background: #6c6c75; }
.in_progress { background: #d97706; }
.blocked { background: #e5484d; }
`;

class Pins {
  private readonly host = document.createElement("tasket-pins");
  private readonly root = this.host.attachShadow({ mode: "closed" });
  /** A row of badges for each element with open tasks. */
  private rows = new Map<Element, HTMLElement>();
  /** What the rows show, to leave them be while nothing changes. */
  private shown = "";
  /** Content that loads or folds moves elements without a scroll. */
  private readonly observer = new ResizeObserver(() => this.place());
  private timer: ReturnType<typeof setTimeout> | undefined;
  private asking = false;
  /** A refresh asked for while one was under way, which may have missed a new task. */
  private again = false;
  private stopped = false;
  private stopListening = (): void => {};

  constructor(private readonly finished: () => void) {}

  start(): void {
    const style = document.createElement("style");
    style.textContent = STYLE;
    this.root.append(style);
    document.documentElement.append(this.host);
    addEventListener("scroll", this.place, true);
    addEventListener("resize", this.place, true);
    document.addEventListener("visibilitychange", this.refresh);
    browser.runtime.onMessage.addListener(this.onMessage);
    this.stopListening = onScreenshotting((taking) => {
      this.host.style.display = taking ? "none" : "";
      // The task just filed has a pin now.
      if (!taking) void this.refresh();
    });
    void this.refresh();
  }

  stop(): void {
    if (this.stopped) return;
    this.stopped = true;
    clearTimeout(this.timer);
    this.observer.disconnect();
    removeEventListener("scroll", this.place, true);
    removeEventListener("resize", this.place, true);
    document.removeEventListener("visibilitychange", this.refresh);
    this.stopListening();
    try {
      browser.runtime.onMessage.removeListener(this.onMessage);
    } catch {
      // The extension that put this script here is gone, and its listener with it.
    }
    this.host.remove();
    this.finished();
  }

  /** The background switches the pins off for the site. */
  private readonly onMessage = (message: unknown): undefined => {
    if ((message as { type?: unknown } | null)?.type === "pins-off") this.stop();
    return undefined;
  };

  /** Asks for the page's pins, then again in a few seconds while the page is in view. */
  private readonly refresh = async (): Promise<void> => {
    clearTimeout(this.timer);
    if (this.asking) {
      this.again = true;
      return;
    }
    if (this.stopped || document.visibilityState !== "visible") return;
    this.asking = true;
    this.again = false;
    let pins: Pin[] | null = [];
    try {
      pins = await ask({ type: "pins" });
    } catch {
      // An update or removal of the extension leaves this script without it.
      if (!browser.runtime?.id) {
        this.stop();
        return;
      }
      // Otherwise no server or no pairing: no pins until there is.
    } finally {
      this.asking = false;
    }
    // Switched off while it asked, or since: in the panel, or in Chrome's settings.
    if (this.stopped) return;
    if (!pins) {
      this.stop();
      return;
    }
    this.show(pins);
    this.timer = setTimeout(() => void this.refresh(), this.again ? 0 : EVERY);
  };

  private show(pins: Pin[]): void {
    const found = pins.map((pin) => pin.selectors.map(find));
    const shown = JSON.stringify(pins);
    const same = [...this.rows.keys()];
    if (shown === this.shown && found.flat().every((element) => !element || same.includes(element))) {
      this.place();
      return;
    }
    this.shown = shown;
    const rows = new Map<Element, HTMLElement>();
    for (const [index, pin] of pins.entries()) {
      for (const element of found[index] ?? []) {
        if (!element) continue;
        let row = rows.get(element);
        if (!row) {
          row = document.createElement("div");
          row.className = "row";
          rows.set(element, row);
        }
        // Two of a task's selectors may name one element.
        if (row.querySelector(`[data-task="${pin.id}"]`)) continue;
        const badge = document.createElement("div");
        badge.className = `pin ${pin.status}`;
        badge.dataset.task = String(pin.id);
        badge.textContent = `#${pin.id}`;
        badge.role = "img";
        const who = pin.who ? ` for ${pin.who}` : "";
        badge.ariaLabel = `Task #${pin.id}, ${STATUS[pin.status]}${who}: ${pin.title}`;
        row.append(badge);
      }
    }
    for (const row of this.rows.values()) row.remove();
    this.root.append(...rows.values());
    this.rows = rows;
    this.observer.disconnect();
    this.observer.observe(document.documentElement);
    for (const element of rows.keys()) this.observer.observe(element);
    this.place();
  }

  /** Over the element's top right corner, kept in the viewport while the element is in it. */
  private readonly place = (): void => {
    for (const [element, row] of this.rows) {
      const rect = element.getBoundingClientRect();
      row.hidden =
        (rect.width === 0 && rect.height === 0) ||
        !element.checkVisibility({ visibilityProperty: true });
      const width = row.offsetWidth;
      const left = rect.right + PAST_RIGHT - width;
      const top = rect.top - ABOVE;
      const across = rect.right > 0 && rect.left < innerWidth;
      row.style.left = `${across ? Math.max(0, Math.min(left, innerWidth - width)) : left}px`;
      row.style.top = `${rect.bottom > 0 ? Math.max(0, top) : top}px`;
    }
  };
}

/** The element a selector names, if the page has it now. The selector came from the page. */
function find(selector: string): Element | null {
  try {
    return document.querySelector(selector);
  } catch {
    return null;
  }
}
