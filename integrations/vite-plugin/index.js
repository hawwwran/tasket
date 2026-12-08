// Tasket's Vite plugin (plan section 9, Source location with React 19). In the dev server
// it writes onto each JSX element where it is in the source, so an element picked with
// Tasket's browser extension carries its file and line:
//
// - `<button>` and other host elements get `data-tasket-src="src/SaveButton.tsx:12:5"`.
// - `<SaveButton>` and other components get `data-tasket-call="src/OrderForm.tsx:88:7"`,
//   which a component that passes its props on to an element hands down to the DOM. Emotion's
//   `styled.button` does, with no JSX of the app's own around its element.
//
// Each is written as the first attribute, so a spread after it wins: a call site passed in
// from further out replaces the one of a component in between, and the DOM element keeps
// the outermost call site, where the page is put together. Builds and Vitest runs, whose
// snapshots would carry the attributes, are left alone.
//
// Paths are relative to the repository, the nearest directory above Vite's root that holds
// `.git`, where agents work; without one, to the root. It needs nothing but Vite 8, whose
// plugin context parses TypeScript and JSX.

import { existsSync } from "node:fs";
import { dirname, join } from "node:path";

const ATTRIBUTE = { host: "data-tasket-src", component: "data-tasket-call" };
const SCRIPT = /\.[jt]sx$/;

/**
 * @param {{ exclude?: RegExp | RegExp[] }} [options] `exclude`: files to leave alone, by
 *   their path from the repository. Those that render with another renderer than the DOM's,
 *   such as react-three-fiber or react-pdf, would get the attributes as props.
 * @returns {import("vite").Plugin}
 */
export default function tasket(options = {}) {
  const excluded = [options.exclude ?? []].flat();
  let base = process.cwd();
  return {
    name: "tasket-source",
    apply: (_, env) => env.command === "serve" && env.mode !== "test" && !process.env.VITEST,
    enforce: "pre",
    configResolved(config) {
      base = repository(config.root) ?? config.root;
    },
    transform: {
      filter: { id: { include: /\.[jt]sx(?:\?|$)/, exclude: /[\\/]node_modules[\\/]/ } },
      handler(code, id) {
        const path = id.split("?")[0];
        const file = relative(base, path);
        if (!SCRIPT.test(path) || path.startsWith("\0")) return null;
        // `search`, as `test` with a `g` flag would go on from where the last file matched.
        if (excluded.some((pattern) => file.search(pattern) !== -1)) return null;
        const tagged = tag(code, file, (text, lang) => this.parse(text, { lang }));
        // Vite reads a map's sources from the module's own directory.
        if (tagged) tagged.map.sources = [path];
        return tagged;
      },
    },
  };
}

/** The nearest directory from `root` up that holds `.git`. */
function repository(root) {
  for (let dir = root; ; dir = dirname(dir)) {
    if (existsSync(join(dir, ".git"))) return dir;
    if (dirname(dir) === dir) return null;
  }
}

/**
 * The code with every JSX element tagged and its source map, or null when there is no
 * element to tag, or the parser cannot read the code: syntax a later plugin handles, such
 * as Flow's, is left as it was.
 *
 * @param {string} code
 * @param {string} file the path written into the attributes
 * @param {(code: string, lang: "jsx" | "tsx") => unknown} parse to an ESTree AST with
 *   UTF-16 offsets, as Vite's `this.parse` gives it
 */
export function tag(code, file, parse) {
  let ast;
  try {
    ast = parse(code, file.endsWith(".tsx") ? "tsx" : "jsx");
  } catch {
    return null;
  }
  const lines = lineStarts(code);
  // React's Fragment by whatever name it is imported, `import { Fragment as F }` too.
  const fragments = new Set();
  walk(ast, (node) => {
    if (node.type !== "ImportDeclaration" || node.source.value !== "react") return;
    for (const specifier of node.specifiers) {
      if (specifier.imported?.name === "Fragment") fragments.add(specifier.local.name);
    }
  });
  /** @type {{ at: number, text: string }[]} */
  const inserts = [];
  walk(ast, (node) => {
    if (node.type !== "JSXOpeningElement" || isFragment(node.name, fragments)) return;
    const name = isHost(node.name) ? ATTRIBUTE.host : ATTRIBUTE.component;
    if (node.attributes.some((attribute) => attribute.name?.name === name)) return;
    const { line, column } = position(lines, node.start);
    const value = JSON.stringify(`${file}:${line}:${column}`);
    // After the name and any type arguments, `<List<Row>`: first among the attributes.
    const at = node.typeArguments?.end ?? node.name.end;
    inserts.push({ at, text: ` ${name}={${value}}` });
  });
  if (inserts.length === 0) return null;
  inserts.sort((a, b) => a.at - b.at);
  let tagged = "";
  let from = 0;
  for (const { at, text } of inserts) {
    tagged += code.slice(from, at) + text;
    from = at;
  }
  tagged += code.slice(from);
  return { code: tagged, map: sourceMap(file, code, lines, inserts) };
}

/** Depth first over every node of the AST. */
function walk(node, visit) {
  if (Array.isArray(node)) {
    for (const child of node) walk(child, visit);
    return;
  }
  if (!node || typeof node !== "object") return;
  if (typeof node.type === "string") visit(node);
  for (const key in node) {
    if (key !== "parent") walk(node[key], visit);
  }
}

/** `div`, `svg:rect`: lowercase and not a member, as JSX tells host elements apart. */
function isHost(name) {
  return (
    name.type === "JSXNamespacedName" ||
    (name.type === "JSXIdentifier" && /^[a-z]/.test(name.name))
  );
}

/** React warns about any prop on a `<Fragment>`, `<React.Fragment>` included. */
function isFragment(name, fragments) {
  if (name.type === "JSXMemberExpression") {
    return name.property.name === "Fragment";
  }
  return name.type === "JSXIdentifier" && fragments.has(name.name);
}

function lineStarts(code) {
  const starts = [0];
  for (let at = code.indexOf("\n"); at !== -1; at = code.indexOf("\n", at + 1)) {
    starts.push(at + 1);
  }
  return starts;
}

/** 1-based line and column, as editors and agents count them. */
function position(starts, offset) {
  let low = 0;
  let high = starts.length - 1;
  while (low < high) {
    const middle = (low + high + 1) >> 1;
    if (starts[middle] <= offset) low = middle;
    else high = middle - 1;
  }
  return { line: low + 1, column: offset - starts[low] + 1 };
}

/**
 * The attributes add no line. Each line of the output maps to its line of the source from
 * its start, and again after each attribute, so every character of the source keeps its
 * position. The plugin names the source by its full path, as Vite reads it.
 */
function sourceMap(file, code, starts, inserts) {
  const segments = starts.map((start, line) => [[0, line, 0]]);
  const shift = new Map();
  for (const { at, text } of inserts) {
    const { line, column } = position(starts, at);
    const moved = (shift.get(line) ?? 0) + text.length;
    shift.set(line, moved);
    segments[line - 1].push([column - 1 + moved, line - 1, column - 1]);
  }
  // Each field is relative to the one before: columns within a line, the rest throughout.
  let [lastLine, lastColumn] = [0, 0];
  const mappings = segments.map((line) => {
    let lastGenerated = 0;
    return line
      .map(([generated, source, column]) => {
        const fields = [generated - lastGenerated, 0, source - lastLine, column - lastColumn];
        [lastGenerated, lastLine, lastColumn] = [generated, source, column];
        return fields.map(vlq).join("");
      })
      .join(",");
  });
  return {
    version: 3,
    sources: [file],
    sourcesContent: [code],
    names: [],
    mappings: mappings.join(";"),
  };
}

const BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/** A source map number: the sign in the lowest bit, then five bits a digit. */
function vlq(number) {
  let rest = number < 0 ? (-number << 1) | 1 : number << 1;
  let digits = "";
  do {
    const digit = rest & 31;
    rest >>>= 5;
    digits += BASE64[rest > 0 ? digit | 32 : digit];
  } while (rest > 0);
  return digits;
}

function relative(root, file) {
  const base = root.replace(/\\/g, "/").replace(/\/?$/, "/");
  const path = file.replace(/\\/g, "/");
  return path.startsWith(base) ? path.slice(base.length) : path;
}
