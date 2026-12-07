// The element picker, injected into the page when the user clicks "Pick element". Its UI
// sits in a closed shadow root, so the page's CSS does not reach it.

import { defineUnlistedScript } from "#imports";
import { capture, shortName } from "@/lib/capture";
import { ask, errorText, type Site, type Target } from "@/lib/messages";
import { choices, sameTarget } from "@/lib/targets";

/** Set while a picker runs in this page, so a second click does not start another. */
const RUNNING = Symbol.for("tasket.picker");

export default defineUnlistedScript(() => {
  const page = window as unknown as Record<symbol, boolean>;
  if (!page[RUNNING]) {
    page[RUNNING] = true;
    new Picker(() => delete page[RUNNING]).start();
  }
});

const STYLE = `
:host { all: initial; }
* { box-sizing: border-box; font: 13px/1.4 system-ui, sans-serif; }
.box { position: fixed; pointer-events: none; z-index: 2147483646;
  border: 2px solid #e5484d; background: rgba(229, 72, 77, 0.12); border-radius: 2px; }
.label { position: fixed; pointer-events: none; z-index: 2147483647; padding: 2px 6px;
  background: #e5484d; color: #fff; border-radius: 3px; font-size: 12px; white-space: nowrap; }
.hint { position: fixed; top: 8px; left: 50%; transform: translateX(-50%); z-index: 2147483647;
  padding: 6px 12px; background: #1c1c1f; color: #f0f0f3; border-radius: 6px;
  pointer-events: none; box-shadow: 0 2px 8px rgba(0, 0, 0, 0.3); }
form { position: fixed; z-index: 2147483647; width: 360px; padding: 10px; display: grid;
  gap: 8px; background: #fff; color: #1c1c1f; border: 1px solid #d0d0d6; border-radius: 8px;
  box-shadow: 0 6px 24px rgba(0, 0, 0, 0.25); }
select, textarea, button { width: 100%; border: 1px solid #c4c4cc; border-radius: 5px;
  padding: 5px 7px; background: #fff; color: #1c1c1f; }
textarea { min-height: 72px; resize: vertical; }
.row { display: flex; gap: 8px; align-items: center; justify-content: space-between; }
.keys { color: #6c6c75; font-size: 12px; }
button { width: auto; background: #1c1c1f; color: #fff; border-color: #1c1c1f; cursor: pointer; }
button:disabled { opacity: 0.6; cursor: default; }
.error { color: #c4262e; }
.toast { position: fixed; bottom: 16px; right: 16px; z-index: 2147483647; padding: 8px 14px;
  background: #1c1c1f; color: #f0f0f3; border-radius: 6px; pointer-events: none;
  box-shadow: 0 2px 8px rgba(0, 0, 0, 0.3); }
`;

/** Events the page must not see while the user points at its elements. */
const POINTER_EVENTS = [
  "pointerdown",
  "pointerup",
  "mousedown",
  "mouseup",
  "click",
  "dblclick",
  "auxclick",
  "contextmenu",
];

class Picker {
  private readonly host = document.createElement("tasket-picker");
  private readonly root = this.host.attachShadow({ mode: "closed" });
  private readonly box = this.part("div", "box");
  private readonly label = this.part("div", "label");
  private readonly hint = this.part("div", "hint");
  private state: "picking" | "composing" | "filing" | "done" = "picking";
  private current: Element | null = null;
  private site: Site | null = null;
  private form: HTMLFormElement | null = null;

  constructor(private readonly finished: () => void) {}

  start(): void {
    const style = document.createElement("style");
    style.textContent = STYLE;
    this.root.prepend(style);
    this.hint.textContent = "Click an element · Alt+↑ parent · Esc cancel";
    document.documentElement.append(this.host);
    addEventListener("mousemove", this.onMove, true);
    addEventListener("keydown", this.onKey, true);
    addEventListener("scroll", this.redraw, true);
    addEventListener("resize", this.redraw, true);
    for (const type of POINTER_EVENTS) {
      addEventListener(type, this.onPointer, true);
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
    removeEventListener("keydown", this.onKey, true);
    removeEventListener("scroll", this.redraw, true);
    removeEventListener("resize", this.redraw, true);
    for (const type of POINTER_EVENTS) {
      removeEventListener(type, this.onPointer, true);
    }
    if (message) {
      this.box.remove();
      this.label.remove();
      this.hint.remove();
      this.form?.remove();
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
    // Not this picker, nor the toast an earlier one leaves for a few seconds.
    if (target && target.localName !== "tasket-picker" && target !== this.current) {
      this.current = target;
      this.redraw();
    }
  };

  private readonly onPointer = (event: Event): void => {
    // The comment box is ours: its clicks go through. The page sees none until the picker
    // is done, so a stray click cannot submit its form or leave with the comment unsent.
    if (event.composedPath().includes(this.host)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    if (event.type === "click" && this.state === "picking" && this.current) {
      this.compose();
    }
  };

  private readonly onKey = (event: KeyboardEvent): void => {
    if (event.key === "Escape" && this.state !== "filing") {
      event.preventDefault();
      event.stopImmediatePropagation();
      this.stop();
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
    if (!this.current) return;
    const rect = this.current.getBoundingClientRect();
    Object.assign(this.box.style, {
      left: `${rect.left}px`,
      top: `${rect.top}px`,
      width: `${rect.width}px`,
      height: `${rect.height}px`,
    });
    this.label.textContent = shortName(this.current);
    const above = rect.top > 24;
    Object.assign(this.label.style, {
      left: `${Math.max(0, rect.left)}px`,
      top: above ? `${rect.top - 22}px` : `${rect.bottom + 4}px`,
    });
    if (this.form) {
      this.place(this.form, rect);
    }
  };

  private compose(): void {
    this.state = "composing";
    this.hint.remove();
    const form = this.part("form", "");
    const select = document.createElement("select");
    this.fillTargets(select);
    const comment = document.createElement("textarea");
    comment.placeholder = "What should change?";
    const keys = document.createElement("span");
    keys.className = "keys";
    keys.textContent = "Ctrl+Enter to file · Esc to cancel";
    const button = document.createElement("button");
    button.textContent = "File task";
    const row = document.createElement("div");
    row.className = "row";
    row.append(keys, button);
    form.append(select, comment, row);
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
    const form = this.form;
    const element = this.current;
    if (!form || !element) return;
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
    form.querySelector("button")!.disabled = true;
    // Instant even where the page scrolls smoothly: the rect is read right after.
    element.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "instant" });
    await frames(2);
    const captured = capture(element);
    // The screenshot is of the page alone.
    this.host.style.display = "none";
    await frames(2);
    try {
      const filed = await ask({ type: "file", comment, target, capture: captured });
      this.host.style.display = "";
      const whom = target.kind === "agent" ? ` for ${target.name}` : "";
      const note = filed.noScreenshot ? ` (no screenshot: ${filed.noScreenshot})` : "";
      this.stop(`Filed #${filed.task.id}${whom}${note}`);
    } catch (error) {
      this.host.style.display = "";
      this.state = "composing";
      form.querySelector("button")!.disabled = false;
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

  private problem(message: string): void {
    let line = this.form?.querySelector<HTMLElement>(".error");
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

  /** Below the element when it fits, else above, always inside the viewport. */
  private place(form: HTMLElement, rect: DOMRect): void {
    const height = form.offsetHeight || 170;
    const width = form.offsetWidth || 360;
    let top = rect.bottom + 8;
    if (top + height > innerHeight - 8) {
      top = rect.top - height - 8 >= 8 ? rect.top - height - 8 : innerHeight - height - 8;
    }
    const left = Math.min(Math.max(8, rect.left), innerWidth - width - 8);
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

function frames(count: number): Promise<void> {
  return new Promise((resolve) => {
    const step = (left: number) =>
      left === 0 ? resolve() : requestAnimationFrame(() => step(left - 1));
    step(count);
  });
}
