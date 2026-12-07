import { defineConfig } from "wxt";

export default defineConfig({
  srcDir: "src",
  manifest: ({ mode }) => ({
    name: "Tasket",
    description: "File a task for a coding agent from an element on a page.",
    permissions: ["activeTab", "scripting", "storage"],
    host_permissions: [
      // The Tasket server; Chrome's match patterns cover every port.
      "http://127.0.0.1/*",
      // The end-to-end test cannot click the toolbar icon, which is what grants activeTab.
      ...(mode === "e2e" ? ["<all_urls>"] : []),
    ],
    commands: {
      _execute_action: {
        suggested_key: { default: "Alt+Shift+T" },
        description: "Open Tasket",
      },
    },
  }),
});
