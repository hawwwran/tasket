// The element picker, injected into the page when the user clicks "Pick element". A click
// picks the element under the pointer, Shift+click picks several, and a drag picks a
// region of the page for the screenshot. Its UI sits in a closed shadow root, so the
// page's CSS does not reach it.

import { defineUnlistedScript } from "#imports";
import type { Rect } from "@/api/Rect";
import tokens from "@/assets/tokens.css?raw";
import { Tray } from "@/lib/attach";
import { capture, shortName } from "@/lib/capture";
import { ask, errorText, type Site, type Target } from "@/lib/messages";
import { screenshotting } from "@/lib/pins";
import { choices, sameTarget } from "@/lib/targets";

/** Set while a picker runs in this page, so a second click does not start another. */
const RUNNING = Symbol.for("tasket.picker");
/** The first and tasket-types' MORE_SHOWN, as many as the brief and the app show. */
const PICKED = 10;
/** CSS pixels a press moves, across and down both, before it is a drag. */
const DRAG = 5;

export default defineUnlistedScript(() => {
  const page = window as unknown as Record<symbol, boolean>;
  if (!page[RUNNING]) {
    page[RUNNING] = true;
    new Picker(() => delete page[RUNNING]).start();
  }
});

const STYLE = `
${tokens}
:host { all: initial; }
* { box-sizing: border-box; font: 400 13px/1.4 var(--sans); }
[hidden] { display: none !important; }
.box { position: fixed; pointer-events: none; z-index: 2147483646;
  border: 2px solid #4750d4; background: rgba(71, 80, 212, 0.12); border-radius: 3px; }
.area { border-style: dashed; }
.number { position: absolute; top: -9px; left: -9px; min-width: 18px; height: 18px;
  padding: 0 4px; border-radius: 9px; background: #4750d4; color: #fff; font-size: 11px;
  font-weight: 500; line-height: 18px; text-align: center; }
.label { position: fixed; pointer-events: none; z-index: 2147483647; padding: 2px 7px;
  background: #4750d4; color: #fff; border-radius: 4px; font: 400 11px/1.5 var(--mono);
  white-space: nowrap; }
.hint, .toast { position: fixed; z-index: 2147483647; display: flex; gap: 14px;
  padding: 7px 12px; background: #1b1e2b; color: #e6e8f0; border-radius: 8px;
  pointer-events: none; box-shadow: var(--shadow); white-space: nowrap; }
.hint { top: 10px; left: 50%; transform: translateX(-50%); }
.hint b { font-weight: 500; color: #fff; }
.toast { bottom: 16px; right: 16px; }
form { position: fixed; z-index: 2147483647; width: 360px; padding: 12px; display: grid;
  gap: 8px; background: var(--paper); color: var(--ink); border: 1px solid var(--line);
  border-radius: 10px; box-shadow: var(--shadow); }
select, textarea { width: 100%; border: 1px solid var(--line); border-radius: var(--radius);
  padding: 6px 9px; background: var(--paper); color: var(--ink); }
select:focus, textarea:focus { border-color: var(--accent); outline: 0; }
textarea { min-height: 72px; resize: vertical; font-size: 14px; }
.row { display: flex; gap: 8px; align-items: center; justify-content: space-between; }
.keys { flex: 1; color: var(--muted); font-size: 12px; }
button { padding: 6px 14px; border: 0; border-radius: var(--radius); background: var(--accent);
  color: var(--on-accent); font-weight: 500; cursor: pointer; }
button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
button:disabled { opacity: 0.55; cursor: default; }
button.ghost { padding: 4px 6px; background: none; color: var(--muted); }
button.ghost:hover { background: var(--soft); color: var(--ink); }
button svg { display: block; }
.tray { display: grid; gap: 4px; }
.item { display: flex; align-items: center; gap: 8px; min-width: 0; }
.thumb { flex: none; width: 36px; height: 36px; object-fit: cover;
  border: 1px solid var(--line); border-radius: 4px; }
.name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  color: var(--muted); font-size: 12px; }
.error { color: var(--danger); }
`;

/**
 * Events the page must not see while the user points at its elements; selecting text and
 * native drags would start from a press too.
 */
const POINTER_EVENTS = [
  "pointerdown",
  "pointerup",
  "pointercancel",
  "selectstart",
  "dragstart",
  "mousedown",
  "mouseup",
  "click",
  "dblclick",
  "auxclick",
  "contextmenu",
];

/** What brings files to the comment box. */
const FILE_EVENTS = ["paste", "dragover", "drop"];

class Picker {
  private readonly host = document.createElement("tasket-picker");
  private readonly root = this.host.attachShadow({ mode: "closed" });
  private readonly box = this.part("div", "box");
  private readonly label = this.part("div", "label");
  private readonly hint = this.part("div", "hint");
  private readonly area = this.part("div", "box area");
  private state: "picking" | "composing" | "filing" | "done" = "picking";
  /** The element under the pointer. */
  private current: Element | null = null;
  /** The elements picked for the task, the first first, each with its mark. */
  private picked: Element[] = [];
  private marks: HTMLElement[] = [];
  /**
   * Where the pointer went down, in the document, where it is now, in the viewport, and
   * whether it has moved to a drag.
   */
  private press: { x: number; y: number; at: Point; dragging: boolean } | null = null;
  /** The click that ends a drag taken back to its start, which picks nothing. */
  private dropClick = false;
  /** The element clicked to open the comment box, which the box sits by. */
  private clicked: Element | null = null;
  /**
   * The dragged region, in the document, so that it stays on its part of the page when the
   * window scrolls. A container that scrolls inside the page moves its content under it.
   */
  private region: Rect | null = null;
  private site: Site | null = null;
  private form: HTMLFormElement | null = null;
  /** The button that files the task, and what the comment box holds beside its words. */
  private submit: HTMLButtonElement | null = null;
  private tray: Tray | null = null;

  constructor(private readonly finished: () => void) {}

  start(): void {
    const style = document.createElement("style");
    style.textContent = STYLE;
    this.root.prepend(style);
    this.showHint();
    this.area.hidden = true;
    document.documentElement.append(this.host);
    addEventListener("mousemove", this.onMove, true);
    addEventListener("pointermove", this.onDrag, true);
    addEventListener("keydown", this.onKey, true);
    addEventListener("scroll", this.redraw, true);
    addEventListener("resize", this.redraw, true);
    for (const type of POINTER_EVENTS) {
      addEventListener(type, this.onPointer, true);
    }
    for (const type of FILE_EVENTS) {
      addEventListener(type, this.onFiles, true);
    }
    // Agents and the project load while the user points.
    void ask({ type: "site", url: location.href }).then(
      (site) => {
        this.site = site;
        const select = this.form?.querySelector("select");
        if (select) this.fillTargets(select);
      },
      (error: unknown) => this.stop(errorText(error)),
    );
  }

  private stop(message?: string): void {
    // Also reached from a late answer to the site request; only the first stop counts.
    if (this.state === "done") return;
    this.state = "done";
    removeEventListener("mousemove", this.onMove, true);
    removeEventListener("pointermove", this.onDrag, true);
    removeEventListener("keydown", this.onKey, true);
    removeEventListener("scroll", this.redraw, true);
    removeEventListener("resize", this.redraw, true);
    for (const type of POINTER_EVENTS) {
      removeEventListener(type, this.onPointer, true);
    }
    for (const type of FILE_EVENTS) {
      removeEventListener(type, this.onFiles, true);
    }
    this.tray?.clear();
    if (message) {
      for (const part of [...this.root.children]) {
        if (part.localName !== "style") part.remove();
      }
      this.toast(message);
      setTimeout(() => this.host.remove(), 4000);
    } else {
      this.host.remove();
    }
    this.finished();
  }

  private readonly onMove = (event: MouseEvent): void => {
    if (this.state !== "picking") return;
    const target = document.elementFromPoint(event.clientX, event.clientY);
    // Not this picker, nor the toast an earlier one leaves for a few seconds, nor the pins.
    const ours = ["tasket-picker", "tasket-pins"];
    if (target && !ours.includes(target.localName) && target !== this.current) {
      this.current = target;
      this.redraw();
    }
  };

  private readonly onPointer = (event: Event): void => {
    // The comment box is ours: its clicks go through. The page sees none until the picker
    // is done, so a stray click cannot submit its form or leave with the comment unsent.
    // Chrome sends no mousedown or mouseup for a pointerdown kept from the page, so the
    // drag goes by pointer events.
    if (event.composedPath().includes(this.host)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    if (this.state !== "picking") return;
    const pointer = event as MouseEvent;
    if (event.type === "pointerdown" && pointer.button === 0) {
      const at = { clientX: pointer.clientX, clientY: pointer.clientY };
      this.press = { x: at.clientX + scrollX, y: at.clientY + scrollY, at, dragging: false };
      this.dropClick = false;
    } else if (event.type === "pointercancel") {
      this.endDrag();
    } else if (event.type === "pointerup") {
      const press = this.press;
      this.press = null;
      if (press?.dragging) {
        const dragged = spanned(press, pointer);
        if (isDrag(dragged)) {
          // The click that follows finds the picker composing and is dropped.
          this.region = dragged;
          this.compose();
        } else {
          this.endDrag();
          this.dropClick = true;
        }
      }
    } else if (event.type === "click" && this.dropClick) {
      this.dropClick = false;
    } else if (event.type === "click" && this.current) {
      if (pointer.shiftKey) {
        this.toggle(this.current);
      } else {
        // With the most picked already, the click only opens the comment box.
        if (!this.picked.includes(this.current) && this.picked.length < PICKED) {
          this.picked.push(this.current);
        }
        if (this.picked.includes(this.current)) this.clicked = this.current;
        this.mark();
        this.compose();
      }
    }
  };

  /**
   * Files pasted into the comment box or dropped on it. Taken here, at the window, and kept
   * from the page: a page with a drop zone of its own would take a dropped file for itself.
   * What the page listens with at the window, in the capture phase, was there first and
   * still sees the event.
   */
  private readonly onFiles = (event: Event): void => {
    // While the task is filed the box is held, and takes the event to add nothing.
    const open = this.state === "composing" || this.state === "filing";
    if (!open || !this.tray || !event.composedPath().includes(this.host)) return;
    const took =
      event.type === "paste"
        ? this.tray.paste(event as ClipboardEvent)
        : event.type === "drop"
          ? this.tray.drop(event as DragEvent)
          : this.tray.over(event as DragEvent);
    if (took) event.stopImmediatePropagation();
  };

  private readonly onDrag = (event: PointerEvent): void => {
    const press = this.press;
    if (this.state !== "picking" || !press) return;
    // The button came up where the picker did not see it, outside the window.
    if (!(event.buttons & 1)) {
      this.endDrag();
      return;
    }
    press.at = { clientX: event.clientX, clientY: event.clientY };
    press.dragging ||= isDrag(spanned(press, press.at));
    if (press.dragging) {
      this.box.hidden = this.label.hidden = true;
      this.area.hidden = false;
      this.redraw();
    }
  };

  /** A press that picks nothing after all. */
  private endDrag(): void {
    this.press = null;
    this.area.hidden = true;
    this.box.hidden = this.label.hidden = false;
  }

  private readonly onKey = (event: KeyboardEvent): void => {
    if (event.key === "Escape" && this.state !== "filing") {
      event.preventDefault();
      event.stopImmediatePropagation();
      this.stop();
    } else if (
      this.state === "picking" &&
      event.key === "Enter" &&
      this.picked.length > 0 &&
      !this.press?.dragging
    ) {
      event.preventDefault();
      event.stopImmediatePropagation();
      this.compose();
    } else if (this.state === "picking" && event.altKey && event.key === "ArrowUp") {
      event.preventDefault();
      event.stopImmediatePropagation();
      const parent = this.current?.parentElement;
      if (parent && parent !== document.documentElement) {
        this.current = parent;
        this.redraw();
      }
    } else if (
      this.state === "composing" &&
      event.key === "Enter" &&
      (event.ctrlKey || event.metaKey)
    ) {
      event.preventDefault();
      event.stopImmediatePropagation();
      void this.file();
    } else if (this.state === "picking") {
      // Enter or Space would activate whatever the page has focused.
      event.preventDefault();
      event.stopImmediatePropagation();
    }
  };

  private readonly redraw = (): void => {
    if (this.current) {
      const rect = this.current.getBoundingClientRect();
      cover(this.box, rect);
      this.label.textContent = shortName(this.current);
      const above = rect.top > 24;
      Object.assign(this.label.style, {
        left: `${Math.max(0, rect.left)}px`,
        top: above ? `${rect.top - 22}px` : `${rect.bottom + 4}px`,
      });
    }
    this.picked.forEach((element, index) => {
      const mark = this.marks[index];
      if (!mark) return;
      // The page took it away; filing leaves it out.
      mark.hidden = !element.isConnected;
      cover(mark, element.getBoundingClientRect());
    });
    if (this.region) {
      cover(this.area, inView(this.region));
    } else if (this.press?.dragging) {
      cover(this.area, inView(spanned(this.press, this.press.at)));
    }
    if (this.form) {
      this.place(this.form, this.anchor());
    }
  };

  /** Shift+click: the element joins the picked, or leaves them. */
  private toggle(element: Element): void {
    const index = this.picked.indexOf(element);
    if (index !== -1) {
      this.picked.splice(index, 1);
    } else if (this.picked.length < PICKED) {
      this.picked.push(element);
    }
    this.mark();
    this.showHint();
  }

  /** What the pointer and the keys do now, each as a key and what it does. */
  private showHint(): void {
    const count = this.picked.length;
    const steps: [string, string][] =
      count === 0
        ? [
            ["Click", "an element"],
            ["Shift+click", "several"],
            ["Drag", "a region"],
            ["Alt+Up", "its parent"],
          ]
        : count < PICKED
          ? [
              [`${count} picked`, ""],
              ["Shift+click", "more"],
              ["Enter", "to write"],
            ]
          : [
              [`${count} picked`, "the most"],
              ["Enter", "to write"],
            ];
    steps.push(["Esc", "cancels"]);
    this.hint.replaceChildren(
      ...steps.map(([key, does]) => {
        const step = document.createElement("span");
        const name = document.createElement("b");
        name.textContent = key;
        step.append(name, does ? ` ${does}` : "");
        return step;
      }),
    );
  }

  /** A box on each element picked, numbered once there are several. */
  private mark(): void {
    for (const mark of this.marks) mark.remove();
    this.marks = this.picked.map((_, index) => {
      const mark = this.part("div", "box");
      if (this.picked.length > 1) {
        const number = document.createElement("span");
        number.className = "number";
        number.textContent = String(index + 1);
        mark.append(number);
      }
      return mark;
    });
    this.redraw();
  }

  /** What the comment box sits by: the region, else the element clicked or picked last. */
  private anchor(): Rect {
    if (this.region) return inView(this.region);
    return (this.clicked ?? this.picked.at(-1)!).getBoundingClientRect();
  }

  private compose(): void {
    this.state = "composing";
    this.hint.remove();
    // The marks and the region show what was picked.
    this.box.hidden = this.label.hidden = true;
    const form = this.part("form", "");
    const select = document.createElement("select");
    this.fillTargets(select);
    const comment = document.createElement("textarea");
    comment.placeholder = "What should change?";
    const keys = document.createElement("span");
    keys.className = "keys";
    keys.textContent = "Ctrl+Enter files it, Esc cancels";
    const button = document.createElement("button");
    button.textContent = "File task";
    const tray = new Tray((why) => this.problem(why ?? ""));
    const row = document.createElement("div");
    row.className = "row";
    row.append(tray.clip, keys, button);
    form.append(select, comment, tray.list, row);
    this.submit = button;
    this.tray = tray;
    form.addEventListener("submit", (event) => {
      event.preventDefault();
      void this.file();
    });
    // Keys typed here are the user's, not the page's shortcuts.
    for (const type of ["keydown", "keyup", "keypress"]) {
      form.addEventListener(type, (event) => event.stopPropagation());
    }
    this.form = form;
    this.redraw();
    comment.focus();
  }

  private async file(): Promise<void> {
    const { form, submit, tray } = this;
    // The page may have taken one away since it was picked.
    const elements = this.picked.filter((element) => element.isConnected);
    if (!form || !submit || !tray) return;
    if (elements.length === 0 && !this.region) {
      this.problem("What was picked is no longer on the page.");
      return;
    }
    if (!this.site) {
      this.problem("The agents are still loading.");
      return;
    }
    const comment = form.querySelector("textarea")!.value.trim();
    const chosen = form.querySelector("select")!.value;
    const list = choices(this.site.agents, this.site.project);
    const target: Target | undefined = chosen === "" ? undefined : list[Number(chosen)]?.target;
    if (!comment || !target) {
      this.problem(comment ? "Pick who the task is for." : "Write what should change.");
      return;
    }
    this.state = "filing";
    submit.disabled = true;
    tray.busy = true;
    // The page may have scrolled since the user dragged the region out.
    if (this.region) {
      reveal([inView(this.region)]);
    } else {
      bringIntoView(elements);
    }
    await frames(2);
    const captured = capture(elements, this.region && inViewport(inView(this.region)));
    // The screenshot is of the page alone.
    this.host.style.display = "none";
    screenshotting(true);
    await frames(2);
    // Before the box's files: the task's images keep the order they were uploaded in.
    const shot = await ask({ type: "shoot", capture: captured }).catch((error: unknown) => ({
      id: null,
      problem: errorText(error),
    }));
    this.host.style.display = "";
    screenshotting(false);
    try {
      const attachments = [...(shot.id === null ? [] : [shot.id]), ...(await tray.upload())];
      const filed = await ask({ type: "file", comment, target, capture: captured, attachments });
      const whom = target.kind === "agent" ? ` for ${target.name}` : "";
      const gone = this.picked.length - elements.length;
      const notes = [
        gone > 0 ? `without ${gone} element${gone > 1 ? "s" : ""} the page removed` : "",
        shot.problem ? `no screenshot: ${shot.problem}` : "",
      ].filter((note) => note);
      const note = notes.length > 0 ? ` (${notes.join("; ")})` : "";
      this.stop(`Filed #${filed.id}${whom}${note}`);
    } catch (error) {
      this.state = "composing";
      submit.disabled = false;
      tray.busy = false;
      this.problem(errorText(error));
    }
  }

  /** The agents, pool and backlog; a placeholder until the site has loaded. */
  private fillTargets(select: HTMLSelectElement): void {
    if (!this.site) {
      select.replaceChildren(new Option("Loading agents...", ""));
      return;
    }
    const site = this.site;
    select.replaceChildren(
      ...choices(site.agents, site.project).map((choice, index) => {
        const option = new Option(choice.label, String(index));
        option.selected = sameTarget(choice.target, site.target);
        return option;
      }),
    );
  }

  /** Says it under the comment box, and takes that down again when given nothing. */
  private problem(message: string): void {
    let line = this.form?.querySelector<HTMLElement>(".error");
    if (!message) {
      line?.remove();
      return;
    }
    if (!line) {
      line = document.createElement("div");
      line.className = "error";
      this.form?.append(line);
    }
    line.textContent = message;
  }

  private toast(message: string): void {
    this.part("div", "toast").textContent = message;
  }

  /** Below what was picked when it fits, else above, always inside the viewport. */
  private place(form: HTMLElement, rect: Rect): void {
    const height = form.offsetHeight || 170;
    const width = form.offsetWidth || 360;
    let top = rect.y + rect.height + 8;
    if (top + height > innerHeight - 8) {
      top = rect.y - height - 8 >= 8 ? rect.y - height - 8 : innerHeight - height - 8;
    }
    const left = Math.min(Math.max(8, rect.x), innerWidth - width - 8);
    Object.assign(form.style, { top: `${Math.max(8, top)}px`, left: `${Math.max(8, left)}px` });
  }

  private part<K extends keyof HTMLElementTagNameMap>(
    tag: K,
    className: string,
  ): HTMLElementTagNameMap[K] {
    const element = document.createElement(tag);
    if (className) {
      element.className = className;
    }
    this.root.append(element);
    return element;
  }
}

type Point = Pick<MouseEvent, "clientX" | "clientY">;

/** The rectangle between where a press started and where the pointer is, in the document. */
function spanned(press: { x: number; y: number }, pointer: Point): Rect {
  const x = pointer.clientX + scrollX;
  const y = pointer.clientY + scrollY;
  return {
    x: Math.min(press.x, x),
    y: Math.min(press.y, y),
    width: Math.abs(x - press.x),
    height: Math.abs(y - press.y),
  };
}

function isDrag(dragged: Rect): boolean {
  return dragged.width > DRAG && dragged.height > DRAG;
}

/**
 * The first element in view, then all of them where they fit together. Instant even where
 * the page scrolls smoothly: the rects are read right after.
 */
function bringIntoView(elements: Element[]): void {
  elements[0]?.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "instant" });
  reveal(elements.map((element) => element.getBoundingClientRect()));
}

/** Scrolls the window so that the rects, in the viewport, are in it, or their start. */
function reveal(rects: Rect[]): void {
  const shift = (start: number, end: number, size: number) =>
    start < 0 || end - start > size ? start : end > size ? end - size : 0;
  scrollBy({
    left: shift(
      Math.min(...rects.map((rect) => rect.x)),
      Math.max(...rects.map((rect) => rect.x + rect.width)),
      innerWidth,
    ),
    top: shift(
      Math.min(...rects.map((rect) => rect.y)),
      Math.max(...rects.map((rect) => rect.y + rect.height)),
      innerHeight,
    ),
    behavior: "instant",
  });
}

/** A region in the document, where it is in the viewport now. */
function inView(region: Rect): Rect {
  return { ...region, x: region.x - scrollX, y: region.y - scrollY };
}

/** The part of a rect in the viewport inside it, as much as the screenshot can show. */
function inViewport(rect: Rect): Rect {
  const x = Math.max(0, rect.x);
  const y = Math.max(0, rect.y);
  return {
    x,
    y,
    width: Math.max(0, Math.min(innerWidth, rect.x + rect.width) - x),
    height: Math.max(0, Math.min(innerHeight, rect.y + rect.height) - y),
  };
}

function cover(part: HTMLElement, rect: Rect): void {
  Object.assign(part.style, {
    left: `${rect.x}px`,
    top: `${rect.y}px`,
    width: `${rect.width}px`,
    height: `${rect.height}px`,
  });
}

function frames(count: number): Promise<void> {
  return new Promise((resolve) => {
    const step = (left: number) =>
      left === 0 ? resolve() : requestAnimationFrame(() => step(left - 1));
    step(count);
  });
}
