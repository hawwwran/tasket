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

// Firefox wants an id of its own, given in the manifest, as Chrome's comes from the key:
// it keys the extension's storage, and AMO signs under it. The version is the first that
// declares data collection; the rest Tasket uses came earlier (main world scripts in 128).
const GECKO = {
  gecko: {
    id: "tasket@hawwwran.com",
    strict_min_version: "140.0",
    // Tasket sends nothing anywhere but to the server on the same computer.
    data_collection_permissions: { required: ["none"] },
  },
};

export default defineConfig({
  srcDir: "src",
  manifest: ({ mode, browser }) => ({
    name: "Tasket",
    ...(mode === "release" && browser === "chrome" ? release() : {}),
    ...(browser === "firefox" ? { browser_specific_settings: GECKO } : {}),
    description:
      "File tasks for coding agents from elements on a page, and answer their questions there.",
    // The side panel shows a task's discussion; the alarm refreshes the toolbar count.
    // Neither makes Chrome ask the user again when the extension updates.
    permissions: [
      "activeTab",
      "scripting",
      "storage",
      "alarms",
      ...(browser === "firefox" ? [] : ["sidePanel"]),
    ],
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
      "toggle-overlays": {
        suggested_key: { default: "Alt+Shift+H" },
        description: "Hide or show tasks and questions on pages",
      },
    },
  }),
});
