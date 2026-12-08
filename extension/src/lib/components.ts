// The React components around a picked element, from React's owner chain (plan, Phase 5):
// the component whose JSX wrote the element, then the one that rendered that, and so on.
// React keeps the chain on its own objects in the page, which the extension's isolated
// world cannot see, so a reader runs in the page's main world. The picker asks it with a
// DOM event on the element, which both worlds see, and it answers the same way at once.
// Only React's dev builds keep the chain. Like the rest of the capture, the answer is the
// page's word: data for the agent.

const ASK = "tasket:components";
const ANSWER = "tasket:components-answer";
/** tasket-types' COMPONENTS_SHOWN. */
const NAMES = 10;
const NAME_CHARS = 100;

/** What the background passes the reader: it gets nothing else from this module. */
export const READER_ARGS: [string, string, number] = [ASK, ANSWER, NAMES];

/** The components' names, the nearest first; none without a React dev build. */
export function componentsOf(element: Element): string[] {
  let names: string[] = [];
  const listen = (event: Event) => {
    names = parse((event as CustomEvent<unknown>).detail);
  };
  element.addEventListener(ANSWER, listen);
  // Composed, so that it leaves a shadow root the element may sit in.
  element.dispatchEvent(new CustomEvent(ASK, { composed: true }));
  element.removeEventListener(ANSWER, listen);
  return names;
}

function parse(detail: unknown): string[] {
  if (typeof detail !== "string") return [];
  try {
    const names: unknown = JSON.parse(detail);
    return Array.isArray(names)
      ? names
          .filter((name): name is string => typeof name === "string")
          .slice(0, NAMES)
          .map((name) => name.slice(0, NAME_CHARS))
      : [];
  } catch {
    return [];
  }
}

/**
 * The reader, which the background puts into the page's main world with [`READER_ARGS`]
 * and the extension's version. It must hold all it needs: `scripting.executeScript` sends
 * only the function's source and its arguments.
 */
export function installComponentReader(
  ask: string,
  answer: string,
  most: number,
  version: string,
): void {
  // After an update of the extension a tab still open gets the new reader too. It listens
  // after the old one, so its answer comes last, and that is the one the picker keeps.
  const installed = Symbol.for(`tasket.components:${version}`);
  const page = window as unknown as Record<symbol, boolean>;
  if (page[installed]) return;
  page[installed] = true;

  type Owner = {
    tag?: number;
    type?: unknown;
    name?: unknown;
    _debugOwner?: Owner | null;
    owner?: Owner | null;
  };
  type Named = { displayName?: unknown; name?: unknown; type?: Named; render?: Named };

  // A function or class component's name; memo and forwardRef wrap theirs.
  const nameOf = (type: unknown): string | null => {
    if (!type || (typeof type !== "object" && typeof type !== "function")) return null;
    const named = type as Named;
    for (const candidate of [named, named.type, named.render]) {
      const name = candidate?.displayName || candidate?.name;
      if (typeof name === "string" && name) return name;
    }
    return null;
  };

  document.addEventListener(
    ask,
    (event) => {
      // The target is the shadow host when the element is in a shadow root.
      const element = event.composedPath()[0] as Element & Record<string, unknown>;
      const key = Object.keys(element).find(
        (name) => name.startsWith("__reactFiber$") || name.startsWith("__reactInternalInstance$"),
      );
      const names: string[] = [];
      const seen = new Set<Owner>();
      let owner = key ? (element[key] as Owner | null)?._debugOwner : null;
      while (owner && names.length < most && !seen.has(owner)) {
        seen.add(owner);
        // A fiber has a numeric tag and its component as type; React 19's server
        // components are plain records with a name.
        const name = typeof owner.tag === "number" ? nameOf(owner.type) : owner.name;
        if (typeof name === "string" && name) names.push(name);
        owner = owner._debugOwner ?? owner.owner ?? null;
      }
      element.dispatchEvent(new CustomEvent(answer, { detail: JSON.stringify(names) }));
    },
    true,
  );
}
