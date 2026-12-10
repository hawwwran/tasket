# Tasket browser extension

Files a task for a coding agent from an element on a page, and brings the agents'
questions back to the browser (plan section 9 and Phases 7 to 7c). Chrome first, then
Firefox, built with WXT.

- **Toolbar panel** (Alt+Shift+T): who the next task is for, *Pick element*, the questions
  that wait for the user, the tasks of the page in view, and two switches. The icon counts
  the questions and the tasks with comments not read yet.
- **On the page**, for a site the first switch is on for: a badge by each element with an
  open task, and an agent's question about an element as a note beside it. They let clicks
  through; with Alt held, a click opens the task. The second switch, or Alt+Shift+H, hides
  them on every site.
- **Picking**: *Pick element* outlines what the pointer is on; a click opens a box beside
  the element, and Ctrl+Enter files the task with a screenshot.
- **Side panel**: a task with its state, what was picked and the discussion as a chat,
  each message with its id (`c31`), and a box to answer or reply in. Under an agent's
  question that lists points stands a form: an option or more per point, a note to each,
  and *Take the recommended*.
- **Attachments**: the picker's box and the side panel's take files and pictures by
  Ctrl+V, by a drop and through the paperclip, up to 10 MiB each and 50 MiB for a task
  with its comments. They wait under the box and are uploaded when it is sent. In the chat a picture opens in a new tab and any
  other file downloads.

## Build and load

    pnpm install --frozen-lockfile
    pnpm build

In `chrome://extensions`, turn on Developer mode, click *Load unpacked* and pick
`.output/chrome-mv3`. Then run `tasket pair`, or click Pair under Browser extension in the
app's Integrations, and type the port and code it shows into the extension's options
page. The toolbar icon or Alt+Shift+T opens the panel.

## Firefox

    pnpm build:firefox

builds `.output/firefox-mv3`, for Firefox 140 or later. In `about:debugging`, under This
Firefox, *Load Temporary Add-on* takes its `manifest.json`; Firefox drops it again at the
next start. A release Firefox installs for good only an extension Mozilla signed:
`pnpm zip:firefox` packs one to upload to addons.mozilla.org, unlisted, under the id
`tasket@hawwwran.com`. Pairing should be the same, as the server takes a
`moz-extension://` origin as it takes Chrome's, but that needs Firefox to send the
background's `Origin` and is not tried yet. The end-to-end test runs in Chromium only:
Playwright's Firefox does not load extensions.

## Released build

`pnpm exec wxt build --mode release` builds what Chrome installs from hwnhub
(`.output/chrome-mv3-release`): its manifest carries the public half of the signing key
and the update URL, both from `release.json`, so it has the id `tasket extension install`
tells Chrome to install. The release packs it with hwnhub's `lib/crx.py` and the private
key, which lives outside the repository. A development build has no key, so it gets an id
of its own and can sit beside the released one; each is paired on its own.

Brave is covered the same way: not being a Google build, it reads Chromium's folder,
`/usr/share/chromium/extensions`, and where Brave is installed `tasket extension install`
writes the file there too, which Chromium reads as well. The file reaches every profile
of the browser, and each profile pairs on its own, with a code of its own.

## Develop

- `pnpm check` type-checks.
- `pnpm e2e` builds the e2e variant and runs the Playwright test against a throwaway
  Tasket server. It needs `cargo build` first, and once
  `pnpm exec playwright install --no-shell chromium`. The e2e build adds `<all_urls>`:
  the test cannot click the toolbar icon, which is what grants `activeTab`.
- `TASKET_SHOTS=<dir> pnpm e2e e2e/shots.spec.ts` writes pictures of every surface, light
  and dark, into the directory.
- `python3 scripts/fonts.py` rebuilds `public/fonts` from the app's Roboto files (Apache
  2.0); it needs fontTools with Brotli.
- `src/api` is generated from tasket-types:
  `TASKET_WRITE_TS=1 cargo test -p tasket-types typescript`.
- New dependencies: `pnpm-workspace.yaml` holds the 14-day `minimumReleaseAge`. Resolve with
  `pnpm install --lockfile-only --ignore-scripts`, check the lock's publish dates, and only
  then install.
