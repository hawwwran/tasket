// The pins and notes: the open tasks filed from this page, as badges by the elements they
// are about, and the agents' questions about its elements, as cards beside them (plan
// section 9). The background registers this script for the sites the user switched them on
// for and puts it into their open tabs. While the page is in view it asks the background
// for them every few seconds, so a badge follows its task from queued to in progress and
// is gone when the task is done. They sit in a closed shadow root, so the page's CSS does
// not reach them, and their text is set as text, never as HTML.

import { browser, defineUnlistedScript } from "#imports";
import tokens from "@/assets/tokens.css?raw";
import { ask } from "@/lib/messages";
import { findAnchor, onScreenshotting, type Note, type Overlays, type Pin } from "@/lib/pins";
import { STATUS } from "@/lib/status";

/** The pins running in this page, so that the registered script and an injected one do not both. */
const RUNNING = Symbol.for("tasket.pins");
const EVERY = 3000;
/** How far a row of badges reaches past its element's right edge, and above its top. */
const PAST_RIGHT = 12;
const ABOVE = 9;
/** A note's width, and its distance from its element and from the viewport's edge. */
const NOTE_WIDTH = 240;
const NOTE_GAP = 8;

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

// Badges and notes take no pointer events: the page's clicks, and the picker's, reach the
// element under them. While the user holds Alt they take the pointer, and a click opens
// their task in the side panel.
const STYLE = `
${tokens}
:host { all: initial; }
.all[hidden], .row[hidden], .note[hidden] { display: none; }
.row { position: fixed; z-index: 2147483645; display: flex; gap: 3px; pointer-events: none; }
.pin { position: relative; box-sizing: border-box; min-width: 24px; height: 18px;
  padding: 0 6px; border-radius: 9px; text-align: center; white-space: nowrap;
  font: 500 11px/18px var(--sans); box-shadow: 0 1px 3px rgba(27, 30, 43, 0.35); }
.queued { background: var(--paper); color: var(--ink);
  box-shadow: 0 0 0 1px var(--line), 0 1px 3px rgba(27, 30, 43, 0.35); }
.in_progress { background: var(--accent); color: var(--on-accent); }
.blocked { background: #b4530a; color: #fff; }
.fresh::after { content: ""; position: absolute; top: -3px; right: -3px; width: 8px;
  height: 8px; border-radius: 50%; background: var(--danger);
  box-shadow: 0 0 0 1.5px var(--paper); }
.note { position: fixed; z-index: 2147483645; box-sizing: border-box; width: ${NOTE_WIDTH}px;
  padding: 8px 10px; border: 1px solid var(--ask-line); border-radius: 8px;
  background: var(--ask-tint); color: var(--ink); box-shadow: var(--shadow);
  font: 400 12px/1.4 var(--sans); pointer-events: none; }
.who { font-weight: 700; color: var(--ask); }
.text { display: -webkit-box; -webkit-line-clamp: 4; -webkit-box-orient: vertical;
  overflow: hidden; overflow-wrap: anywhere; }
.how { margin-top: 3px; color: var(--muted); font-size: 11px; }
.live .pin, .live .note { pointer-events: auto; cursor: pointer;
  outline: 2px solid var(--accent); outline-offset: 1px; }
`;

/** Where a note sits: beside the element it is about, with its card. */
interface Placed {
  element: Element;
  card: HTMLElement;
}

class Pins {
  private readonly host = document.createElement("tasket-pins");
  private readonly root = this.host.attachShadow({ mode: "closed" });
  /** Holds every badge and note: hidden as one, and live as one. */
  private readonly all = document.createElement("div");
  /** A row of badges for each element with open tasks. */
  private rows = new Map<Element, HTMLElement>();
  private notes: Placed[] = [];
  /** What the rows and notes show, to leave them be while nothing changes. */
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
    this.all.className = "all";
    this.root.append(style, this.all);
    document.documentElement.append(this.host);
    addEventListener("scroll", this.place, true);
    addEventListener("resize", this.place, true);
    for (const type of ["keydown", "keyup", "mousemove"]) {
      addEventListener(type, this.onModifier, true);
    }
    addEventListener("blur", this.onBlur);
    for (const type of ["click", "mousedown", "mouseup", "pointerdown", "pointerup"]) {
      this.all.addEventListener(type, this.onPointer);
    }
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
    for (const type of ["keydown", "keyup", "mousemove"]) {
      removeEventListener(type, this.onModifier, true);
    }
    removeEventListener("blur", this.onBlur);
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

  /** The background switches the pins off for the site, or hides them on every site. */
  private readonly onMessage = (message: unknown): undefined => {
    const told = message as { type?: unknown; hidden?: unknown } | null;
    if (told?.type === "pins-off") this.stop();
    if (told?.type === "overlays-hidden") {
      this.all.hidden = told.hidden === true;
      // Hidden, nothing had a size to be placed by.
      this.place();
    }
    return undefined;
  };

  /** Alt held: the badges and notes take the pointer. A key event may be missed, a move not. */
  private readonly onModifier = (event: Event): void => {
    this.all.classList.toggle("live", (event as KeyboardEvent | MouseEvent).altKey);
  };

  private readonly onBlur = (): void => {
    this.all.classList.remove("live");
  };

  /** A click on a badge or note, which only comes while Alt is held: the page gets none. */
  private readonly onPointer = (event: Event): void => {
    event.preventDefault();
    event.stopPropagation();
    const task = (event.target as Element).closest<HTMLElement>("[data-task]")?.dataset.task;
    if (event.type === "click" && task) {
      // The background opens the side panel on this message, while the click still counts.
      void ask({ type: "show-task", task: Number(task) }).catch(() => undefined);
    }
  };

  /** Asks for the page's pins and notes, then again in a few seconds while the page is in view. */
  private readonly refresh = async (): Promise<void> => {
    clearTimeout(this.timer);
    if (this.asking) {
      this.again = true;
      return;
    }
    if (this.stopped || document.visibilityState !== "visible") return;
    this.asking = true;
    this.again = false;
    let overlays: Overlays | null = { pins: [], notes: [], hidden: false };
    try {
      overlays = await ask({ type: "overlays" });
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
    if (!overlays) {
      this.stop();
      return;
    }
    this.all.hidden = overlays.hidden;
    this.show(overlays.pins, overlays.notes);
    this.timer = setTimeout(() => void this.refresh(), this.again ? 0 : EVERY);
  };

  private show(pins: Pin[], notes: Note[]): void {
    const found = pins.map((pin) => pin.selectors.map(find));
    const about = notes.map((note) => findAnchor(note.element));
    // A task whose note the page shows has no badge: the note stands for it. A note whose
    // element the page lacks leaves the task its badge.
    const noted = new Set(notes.filter((_, index) => about[index]).map((note) => note.task));
    const shown = JSON.stringify([pins, notes, [...noted]]);
    const same = new Set([...this.rows.keys(), ...this.notes.map((note) => note.element)]);
    const badged = found.filter((_, index) => !noted.has(pins[index]!.id));
    const elements = [...badged.flat(), ...about];
    if (shown === this.shown && elements.every((element) => !element || same.has(element))) {
      this.place();
      return;
    }
    this.shown = shown;
    const rows = new Map<Element, HTMLElement>();
    for (const [index, pin] of pins.entries()) {
      if (noted.has(pin.id)) continue;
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
        row.append(badge(pin));
      }
    }
    // A question about an element the page does not have is the panel's to list.
    const placed = notes.flatMap((note, index) => {
      const element = about[index];
      return element ? [{ element, card: card(note) }] : [];
    });
    this.all.replaceChildren(...rows.values(), ...placed.map((note) => note.card));
    this.rows = rows;
    this.notes = placed;
    this.observer.disconnect();
    this.observer.observe(document.documentElement);
    for (const element of rows.keys()) this.observer.observe(element);
    for (const note of placed) this.observer.observe(note.element);
    this.place();
  }

  private readonly place = (): void => {
    // Over the element's top right corner, kept in the viewport while the element is in it.
    for (const [element, row] of this.rows) {
      const rect = element.getBoundingClientRect();
      row.hidden = !drawn(element, rect);
      const width = row.offsetWidth;
      const left = rect.right + PAST_RIGHT - width;
      const top = rect.top - ABOVE;
      const across = rect.right > 0 && rect.left < innerWidth;
      row.style.left = `${across ? Math.max(0, Math.min(left, innerWidth - width)) : left}px`;
      row.style.top = `${rect.bottom > 0 ? Math.max(0, top) : top}px`;
    }
    // Beside the element where the viewport has room, else under it; a second note on
    // one element goes under the first.
    const under = new Map<Element, number>();
    for (const { element, card } of this.notes) {
      const rect = element.getBoundingClientRect();
      card.hidden = !drawn(element, rect);
      const beside = rect.right + NOTE_GAP + NOTE_WIDTH <= innerWidth;
      const stacked = under.get(element) ?? 0;
      under.set(element, stacked + card.offsetHeight + NOTE_GAP);
      const left = beside ? rect.right + NOTE_GAP : rect.left;
      const top = (beside ? rect.top : rect.bottom + NOTE_GAP) + stacked;
      const most = innerWidth - NOTE_WIDTH - NOTE_GAP;
      card.style.left = `${Math.max(NOTE_GAP, Math.min(left, most))}px`;
      card.style.top = `${top}px`;
    }
  };
}

function badge(pin: Pin): HTMLElement {
  const badge = document.createElement("div");
  badge.className = `pin ${pin.status}${pin.fresh ? " fresh" : ""}`;
  badge.dataset.task = String(pin.id);
  badge.textContent = `#${pin.id}`;
  badge.role = "img";
  const who = pin.who ? ` for ${pin.who}` : "";
  const news = pin.fresh ? ", new comments" : "";
  badge.ariaLabel = `Task #${pin.id}, ${STATUS[pin.status]}${who}${news}: ${pin.title}`;
  return badge;
}

function card(note: Note): HTMLElement {
  const card = document.createElement("div");
  card.className = "note";
  card.dataset.task = String(note.task);
  card.role = "note";
  const who = document.createElement("div");
  who.className = "who";
  who.textContent = `${note.who ?? "An agent"} asks`;
  const text = document.createElement("div");
  text.className = "text";
  text.textContent = note.text;
  const how = document.createElement("div");
  how.className = "how";
  how.textContent = "Alt+click to answer";
  card.append(who, text, how);
  return card;
}

/** Whether the element shows: one the page hides takes its badges and notes with it. */
function drawn(element: Element, rect: DOMRect): boolean {
  return (
    (rect.width !== 0 || rect.height !== 0) &&
    element.checkVisibility({ visibilityProperty: true })
  );
}

/** The element a selector names, if the page has it now. The selector came from the page. */
function find(selector: string): Element | null {
  try {
    return document.querySelector(selector);
  } catch {
    return null;
  }
}
