# vite-plugin-tasket

In the Vite dev server, every JSX element carries where it is written, so an element
picked with Tasket's browser extension tells the agent its file and line:

- host elements, `<button>`: `data-tasket-src="src/orders/SaveButton.tsx:12:5"`;
- components, `<SaveButton>`: `data-tasket-call="src/orders/OrderForm.tsx:88:7"`. A
  component that passes its props on to an element hands the call site down to the DOM,
  as Emotion's `styled.button` does.

The picked button then names both the file that renders it and the one that uses it.
It runs in the dev server only. It needs Vite 8 and nothing else.

```ts
// vite.config.ts
import tasket from "vite-plugin-tasket";

export default defineConfig({
  plugins: [tasket(), react()],
});
```

Paths are relative to the repository: the nearest directory above Vite's root that holds
`.git`. Put the plugin first among the plugins, so the lines and columns are those of the
file as written.

Files that render with another renderer than the DOM's, such as react-three-fiber or
react-pdf, would get the attributes as props there. Leave them out by their path from the
repository: `tasket({ exclude: /src\/scene\// })`. Builds and Vitest runs are left alone.

It is not on npm yet: install it from a checkout of Tasket with
`pnpm add -D file:<tasket>/integrations/vite-plugin`.
