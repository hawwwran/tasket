import type { Plugin } from "vite";

/**
 * Writes each JSX element's source location onto it, in the dev server only. `exclude`
 * leaves files alone, by their path from the repository: those that render with another
 * renderer than the DOM's, such as react-three-fiber or react-pdf.
 */
export default function tasket(options?: { exclude?: RegExp | RegExp[] }): Plugin;

/**
 * The code with every JSX element tagged and its source map, or null when there is no
 * element to tag or `parse` throws. `parse` gives an ESTree AST with UTF-16 offsets, as
 * Vite's `this.parse` does.
 */
export function tag(
  code: string,
  file: string,
  parse: (code: string, lang: "jsx" | "tsx") => unknown,
): { code: string; map: object } | null;
