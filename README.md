# Tasket

A local task queue between you and coding agents: Claude Code, Codex, any MCP client. You
file tasks from the desktop app, the browser extension or the CLI. Agents register over
MCP, show their Tasket name by the prompt, and take tasks as they finish what they are
doing, so filing work never waits for an agent to be free.

The design and the roadmap are in
[documents/plans/01-architecture-and-roadmap.md](documents/plans/01-architecture-and-roadmap.md).

## Install

Tasket ships as a Flatpak on the hwnhub channel:

    flatpak remote-add --if-not-exists hwnhub https://hawwwran.github.io/hwnhub/hwnhub.flatpakrepo
    flatpak install hwnhub com.hawwwran.tasket

Start the app from the launcher. Its Integrations view sets up the rest: the server's
start at login, Claude Code, Codex, and the browser extension in Chrome.

## Picking widgets in your Rust app

What the browser extension does on a web page, `tasket-probe` does in a Rust desktop app
built with Iced 0.14 or egui 0.33: start *Pick element* from Tasket or press Ctrl+Shift+C in
your app, click a widget in your app's window, and file a task with the widget's text, its
place in the window and a screenshot. It goes into dev builds only, and is licensed MIT OR
Apache-2.0, apart from the rest of Tasket, so any app can take it.
[Its README](crates/tasket-probe/README.md) tells how an app takes it in: the registry on
hwnhub it is published to, the additions for each toolkit, a dev release that holds it, and
the permissions of a Flatpak.

## Developing Tasket

`scripts/dev` builds and runs a second Tasket beside the installed one, on its own data
dir, port, Claude Code config dir and Chrome profile; `scripts/dev check` tells whether it
is set up so that it cannot touch the installed one. `scripts/dev help` lists the rest.
The browser extension and the Vite plugin have their own READMEs:
[extension](extension/README.md), [integrations/vite-plugin](integrations/vite-plugin/README.md).

Rust code passes `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings`, and
clippy again with `--features tasket-app/tasket`, which builds `tasket-probe` with Iced as
an app does. The Claude Code plugin's hooks module, which draws the agent's line, has its tests:
`claude plugin test integrations/claude-code/plugins/tasket`, and
`claude plugin validate` takes the same folder.

## License

AGPL-3.0-only, apart from `tasket-probe`, which is MIT OR Apache-2.0, with its license
files in `crates/tasket-probe`.
