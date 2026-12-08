import { readFileSync } from "node:fs";
import { defineConfig } from "wxt";

// The released build (`wxt build --mode release`) carries the public half of the key it
// is signed with, so a copy loaded unpacked gets the id of the one Chrome installs, and
// names hwnhub's update manifest, where Chrome looks for its updates (plan, Phase 3b).
// The private half lives outside the repository. Other builds have an id of their own.
function release(): { key: string; update_url: string } {
  const { key, update_url } = JSON.parse(
    readFileSync(new URL("release.json", import.meta.url), "utf8"),
  ) as { key: string; update_url: string };
  return { key, update_url };
}

export default defineConfig({
  srcDir: "src",
  manifest: ({ mode }) => ({
    name: "Tasket",
    ...(mode === "release" ? release() : {}),
    description: "File a task for a coding agent from an element on a page.",
    permissions: ["activeTab", "scripting", "storage"],
    // Pins, for the sites the user switches them on for, one at a time.
    optional_host_permissions: ["http://*/*", "https://*/*"],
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
