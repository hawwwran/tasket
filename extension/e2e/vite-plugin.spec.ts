// Tasket's Vite plugin (integrations/vite-plugin) on its own, with the parser Vite's dev server
// gives a plugin.

import { expect, test } from "@playwright/test";
import { parseAst, type ConfigEnv } from "vite";
import tasket, { tag } from "../../integrations/vite-plugin/index.js";

const parse = (code: string, lang: "jsx" | "tsx") => parseAst(code, { lang });

const BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/** Each generated line's segments, `[column, source line, source column]`, absolute. */
function decode(mappings: string): number[][][] {
  let [line, column] = [0, 0];
  return mappings.split(";").map((text) => {
    let generated = 0;
    return (text ? text.split(",") : []).map((segment) => {
      const fields: number[] = [];
      let [value, bits] = [0, 0];
      for (const char of segment) {
        const digit = BASE64.indexOf(char);
        value += (digit & 31) << bits;
        bits += 5;
        if (!(digit & 32)) {
          fields.push(value & 1 ? -(value >> 1) : value >> 1);
          [value, bits] = [0, 0];
        }
      }
      generated += fields[0]!;
      line += fields[2]!;
      column += fields[3]!;
      return [generated, line, column];
    });
  });
}

/** Where a generated position comes from: the last segment at or before it, plus the rest. */
function origin(segments: number[][][], line: number, column: number): [number, number] {
  const [from, sourceLine, sourceColumn] = segments[line]!.filter(([at]) => at! <= column).at(-1)!;
  return [sourceLine!, sourceColumn! + column - from!];
}

test("host elements get their place, components their call site, fragments nothing", () => {
  const code = [
    "// ěščř 😀",
    "const A = (p: { rows: string[] }) => (",
    "  <><List<string> rows={p.rows} {...p}>",
    '    <svg:rect /><b data-tasket-src="kept">ž</b><React.Fragment /><ui.Card />',
    "  </List></>",
    ");",
  ].join("\n");
  const tagged = tag(code, "src/A.tsx", parse)!;
  expect(tagged.code.split("\n")).toEqual([
    "// ěščř 😀",
    "const A = (p: { rows: string[] }) => (",
    '  <><List<string> data-tasket-call={"src/A.tsx:3:5"} rows={p.rows} {...p}>',
    '    <svg:rect data-tasket-src={"src/A.tsx:4:5"} /><b data-tasket-src="kept">ž</b>' +
      '<React.Fragment /><ui.Card data-tasket-call={"src/A.tsx:4:66"} />',
    "  </List></>",
    ");",
  ]);
  expect(tagged.map).toMatchObject({ sources: ["src/A.tsx"] });

  // Every character of the source maps back to where it was.
  const segments = decode((tagged.map as { mappings: string }).mappings);
  const source = code.split("\n");
  tagged.code.split("\n").forEach((line, at) => {
    let column = 0;
    for (let generated = 0; generated < line.length; ) {
      const added = /^ data-tasket-(?:src|call)=\{"[^"]*"\}/.exec(line.slice(generated));
      if (added && line.slice(generated).length > source[at]!.slice(column).length) {
        generated += added[0].length;
        continue;
      }
      expect(origin(segments, at, generated), `line ${at + 1}, column ${generated}`).toEqual([
        at,
        column,
      ]);
      generated += 1;
      column += 1;
    }
  });
});

test("code the parser cannot read is left as it was", () => {
  expect(tag("// @flow\nconst a = (b: ?number) => <i>{b}</i>;", "src/a.jsx", parse)).toBeNull();
});

test("it runs in the dev server, not in builds or Vitest", () => {
  const apply = tasket().apply as (config: object, env: ConfigEnv) => boolean;
  const env = (command: "serve" | "build", mode: string) => ({ command, mode });
  expect(apply({}, env("serve", "development"))).toBe(true);
  expect(apply({}, env("build", "production"))).toBe(false);
  expect(apply({}, env("serve", "test"))).toBe(false);
});

test("a Fragment imported under another name gets nothing either", () => {
  const code = 'import { Fragment as F } from "react";\nexport const a = <F key="k"><i /></F>;';
  expect(tag(code, "src/a.jsx", parse)!.code).toBe(
    'import { Fragment as F } from "react";\n' +
      'export const a = <F key="k"><i data-tasket-src={"src/a.jsx:2:29"} /></F>;',
  );
});

test("a Fragment of the app's own is a component like any other", () => {
  const code = 'import { Fragment } from "./ui";\nexport const a = <Fragment />;';
  expect(tag(code, "src/a.jsx", parse)!.code).toContain(
    '<Fragment data-tasket-call={"src/a.jsx:2:18"} />',
  );
});

test("code without JSX is left as it is", () => {
  expect(tag("export const a = 1 < 2;", "src/a.jsx", parse)).toBeNull();
});
