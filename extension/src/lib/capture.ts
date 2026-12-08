// What is captured with a task about an element (plan section 9, Captured context). Runs
// in the page, so everything here is the page's word: data for the agent, not orders.

import type { Capture } from "@/api/Capture";
import type { CodeLocation } from "@/api/CodeLocation";
import type { Element as Described } from "@/api/Element";
import type { Picked } from "@/api/Picked";
import type { Rect } from "@/api/Rect";
import { componentsOf } from "@/lib/components";

const TEXT_CHARS = 300;
const HTML_CHARS = 4096;
const ATTRIBUTE_CHARS = 200;
const ATTRIBUTES = 30;
const ANCESTORS = 5;
const SOURCES = 5;
const STYLES = [
  "display",
  "color",
  "background-color",
  "font-family",
  "font-size",
  "font-weight",
  "line-height",
];
/**
 * Tasket's Vite plugin writes an element's own place and the call site of the component
 * that renders it; code-inspector-plugin writes the first. LocatorJS's `data-locatorjs*`
 * are read as well.
 */
const SOURCE_ATTRIBUTES = ["data-tasket-src", "data-tasket-call", "data-insp-path"];

/** The first element as the task's element, the others after it; `region` in the viewport. */
export function capture(elements: Element[], region: Rect | null): Capture {
  const [first, ...others] = elements.map(picked);
  return {
    page: {
      url: location.href,
      title: document.title || null,
      viewport: { width: innerWidth, height: innerHeight },
      device_pixel_ratio: devicePixelRatio,
    },
    element: first?.element ?? null,
    source: first?.source ?? [],
    components: first?.components ?? [],
    more: others,
    region,
  };
}

function picked(element: Element): Picked {
  return {
    element: describe(element),
    source: sourceOf(element),
    components: componentsOf(element),
  };
}

/** `button.save 120×32`, as the picker labels the element under the pointer. */
export function shortName(element: Element): string {
  const rect = element.getBoundingClientRect();
  return `${short(element)} ${Math.round(rect.width)}×${Math.round(rect.height)}`;
}

function describe(element: Element): Described {
  const rect = element.getBoundingClientRect();
  const style = getComputedStyle(element);
  const attributes: Record<string, string> = {};
  // The source attributes go into the capture's source instead.
  const skipped = [
    "class",
    "id",
    "style",
    ...SOURCE_ATTRIBUTES,
    ...(isField(element) ? ["value"] : []),
  ];
  for (const attribute of [...element.attributes].slice(0, ATTRIBUTES)) {
    if (!skipped.includes(attribute.name)) {
      attributes[attribute.name] = clip(attribute.value, ATTRIBUTE_CHARS);
    }
  }
  const ancestors: string[] = [];
  for (let node = element.parentElement; node && ancestors.length < ANCESTORS; ) {
    ancestors.push(short(node));
    node = node.parentElement;
  }
  return {
    selector: selectorOf(element),
    tag: element.localName,
    id: element.id || null,
    classes: [...element.classList].slice(0, 20),
    role: roleOf(element),
    name: nameOf(element),
    text: oneSpaced(textOf(element), TEXT_CHARS),
    attributes,
    html: clip(withoutValues(element), HTML_CHARS),
    rect: { x: rect.x, y: rect.y, width: rect.width, height: rect.height },
    styles: Object.fromEntries(STYLES.map((name) => [name, style.getPropertyValue(name)])),
    ancestors,
  };
}

/** An input or textarea: what the user typed into one may be a password. */
function isField(element: Element): boolean {
  return element.matches("input, textarea");
}

/**
 * The outerHTML with no field's value, the element's own or its descendants', and without
 * the source attributes a dev build puts on every element, which would fill the 4 KB.
 */
function withoutValues(element: Element): string {
  const copy = element.cloneNode(true) as Element;
  for (const node of [copy, ...copy.querySelectorAll("*")]) {
    for (const name of SOURCE_ATTRIBUTES) node.removeAttribute(name);
    if (isField(node)) {
      node.removeAttribute("value");
      if (node.localName === "textarea") node.textContent = "";
    }
  }
  return copy.outerHTML;
}

/** A selector only this element matches, built from stable parts: no generated class. */
function selectorOf(element: Element): string {
  const parts: string[] = [];
  for (let node: Element | null = element; node; node = node.parentElement) {
    if (node.id && unique(`#${CSS.escape(node.id)}`)) {
      parts.unshift(`#${CSS.escape(node.id)}`);
      break;
    }
    let part = node.localName;
    const testId = node.getAttribute("data-testid");
    const stable = stableClass(node);
    if (testId) {
      part += `[data-testid="${testId.replace(/["\\]/g, "\\$&")}"]`;
    } else if (stable) {
      part += `.${CSS.escape(stable)}`;
    }
    const twins = node.parentElement
      ? [...node.parentElement.children].filter((child) => child.localName === node!.localName)
      : [];
    if (twins.length > 1) {
      part += `:nth-of-type(${twins.indexOf(node) + 1})`;
    }
    parts.unshift(part);
    if (node === document.documentElement || unique(parts.join(" > "))) {
      break;
    }
  }
  return parts.join(" > ");
}

function unique(selector: string): boolean {
  try {
    return document.querySelectorAll(selector).length === 1;
  } catch {
    return false;
  }
}

/** A class a person wrote: CSS-in-JS and CSS modules put digits or hashes in theirs. */
function stableClass(element: Element): string | null {
  return (
    [...element.classList].find(
      (name) => /^[a-z][a-z-]*$/i.test(name) && !name.startsWith("css-"),
    ) ?? null
  );
}

function short(element: Element): string {
  let name = element.localName;
  if (element.id) {
    name += `#${element.id}`;
  }
  for (const cls of [...element.classList].slice(0, 2)) {
    name += `.${cls}`;
  }
  return name;
}

const IMPLICIT_ROLES: Record<string, string> = {
  button: "button",
  dialog: "dialog",
  h1: "heading",
  h2: "heading",
  h3: "heading",
  h4: "heading",
  h5: "heading",
  h6: "heading",
  img: "img",
  li: "listitem",
  main: "main",
  nav: "navigation",
  ol: "list",
  select: "combobox",
  table: "table",
  textarea: "textbox",
  ul: "list",
};

function roleOf(element: Element): string | null {
  const explicit = element.getAttribute("role");
  if (explicit) {
    return explicit;
  }
  if (element.localName === "a" && element.hasAttribute("href")) {
    return "link";
  }
  if (element instanceof HTMLInputElement) {
    const type = element.type;
    if (["button", "submit", "reset", "image"].includes(type)) return "button";
    if (["checkbox", "radio"].includes(type)) return type;
    return type === "range" ? "slider" : "textbox";
  }
  return IMPLICIT_ROLES[element.localName] ?? null;
}

/** The accessible name, roughly as a screen reader finds it. */
function nameOf(element: Element): string | null {
  const labelledBy = element.getAttribute("aria-labelledby");
  const candidates = [
    element.getAttribute("aria-label"),
    labelledBy &&
      labelledBy
        .split(/\s+/)
        .map((id) => document.getElementById(id)?.textContent ?? "")
        .join(" "),
    element.getAttribute("alt"),
    "labels" in element && element.labels
      ? [...(element.labels as NodeListOf<HTMLLabelElement>)].map((l) => l.textContent).join(" ")
      : null,
    element.getAttribute("title"),
    ["button", "link", "heading"].includes(roleOf(element) ?? "") ? textOf(element) : null,
  ];
  for (const candidate of candidates) {
    const name = candidate && oneSpaced(candidate, TEXT_CHARS);
    if (name) {
      return name;
    }
  }
  return null;
}

function textOf(element: Element): string {
  return element instanceof HTMLElement ? element.innerText : (element.textContent ?? "");
}

/** The element's own source location, then those of the components it sits in. */
function sourceOf(element: Element): CodeLocation[] {
  const found: CodeLocation[] = [];
  for (let node: Element | null = element; node; node = node.parentElement) {
    const values = [
      ...SOURCE_ATTRIBUTES.map((name) => node!.getAttribute(name)),
      ...[...node.attributes]
        .filter((attribute) => attribute.name.startsWith("data-locatorjs"))
        .map((attribute) => attribute.value),
    ];
    for (const value of values) {
      const location = value ? parseLocation(value) : null;
      // One location per file: the chain should reach the components the element sits in.
      if (location && !found.some((known) => known.file === location.file)) {
        found.push(location);
        if (found.length === SOURCES) return found;
      }
    }
  }
  return found;
}

/** `src/x.tsx:12:5`, maybe with more after; LocatorJS writes `src/x.tsx::3`. */
function parseLocation(value: string): CodeLocation | null {
  const [path] = value.split("::");
  const match = /^(.+?):(\d+)(?::(\d+))?(?::.*)?$/.exec(path!.trim());
  if (match) {
    return {
      file: match[1]!,
      line: Number(match[2]),
      column: match[3] ? Number(match[3]) : null,
    };
  }
  return /[./]/.test(path!) ? { file: path!.trim() } : null;
}

function oneSpaced(text: string, limit: number): string | null {
  const flat = text.replace(/\s+/g, " ").trim();
  return flat ? clip(flat, limit) : null;
}

function clip(text: string, limit: number): string {
  return text.length > limit ? `${text.slice(0, limit)}...` : text;
}
