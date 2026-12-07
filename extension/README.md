# Tasket browser extension

Files a task for a coding agent from an element on a page (plan section 9). Chrome first,
built with WXT.

## Build and load

    pnpm install --frozen-lockfile
    pnpm build

In `chrome://extensions`, turn on Developer mode, click *Load unpacked* and pick
`.output/chrome-mv3`. Then run `tasket pair` and type the port and code it shows into the
extension's options page. The toolbar icon or Alt+Shift+T opens the panel.

## Develop

- `pnpm check` type-checks.
- `pnpm e2e` builds the e2e variant and runs the Playwright test against a throwaway
  Tasket server. It needs `cargo build` first, and once
  `pnpm exec playwright install --no-shell chromium`. The e2e build adds `<all_urls>`:
  the test cannot click the toolbar icon, which is what grants `activeTab`.
- `src/api` is generated from tasket-types:
  `TASKET_WRITE_TS=1 cargo test -p tasket-types typescript`.
- New dependencies: `pnpm-workspace.yaml` holds the 14-day `minimumReleaseAge`. Resolve with
  `pnpm install --lockfile-only --ignore-scripts`, check the lock's publish dates, and only
  then install.
