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

Phase 8 of the plan, not published yet: the next Tasket release publishes version 0.1.0.
`crates/tasket-probe/examples/pick.rs` is a small Iced app with it built in, to try it
from a checkout of this repository.

What the browser extension does on a web page, `tasket-probe` will do in a Rust desktop
app: start *Pick element* from Tasket or press Ctrl+Shift+C in your app, click a widget in
your app's window, and file a task with the widget's text, its place in the window and a
screenshot. It is for Iced 0.14 and egui 0.33. It is licensed MIT OR Apache-2.0, apart
from the rest of Tasket, so any app can take it.

It goes into dev builds only. Each Tasket release publishes it to a Cargo registry on
hwnhub; name the registry once, in your app's `.cargo/config.toml`, with an alias for the
dev build:

```toml
[registries.hwnhub]
index = "sparse+https://hawwwran.github.io/hwnhub/cargo/index/"

[alias]
dev = "run --features tasket"
```

Take the crate as an optional dependency behind a feature of your own, in `Cargo.toml`,
with the feature of your toolkit, `iced` or `egui`:

```toml
[dependencies]
tasket-probe = { version = "0.1", registry = "hwnhub", features = ["iced"], optional = true }

[features]
tasket = ["dep:tasket-probe"]
```

In an Iced app it takes five additions, each under the feature:

```rust
struct App {
    #[cfg(feature = "tasket")]
    probe: tasket_probe::Probe, // tasket_probe::Probe::new() where the state is made
    // ...
}

enum Message {
    #[cfg(feature = "tasket")]
    Probe(tasket_probe::Message),
    // ...
}

// in update
#[cfg(feature = "tasket")]
Message::Probe(message) => return self.probe.update(message).map(Message::Probe),

// in view, around the root element
#[cfg(feature = "tasket")]
let content = self.probe.wrap(content, Message::Probe);

// in subscription
#[cfg(feature = "tasket")]
subscriptions.push(self.probe.subscription().map(Message::Probe));
```

An egui app on eframe takes three: the probe sees the input before egui does, to keep
your app's clicks and keys from it while you pick, and reads your widgets after your UI:

```rust
struct App {
    #[cfg(feature = "tasket")]
    probe: tasket_probe::egui::Probe, // tasket_probe::egui::Probe::new() where the state is made
    // ...
}

impl eframe::App for App {
    #[cfg(feature = "tasket")]
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.probe.input(raw_input);
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // your UI, then
        #[cfg(feature = "tasket")]
        self.probe.show(ctx);
    }
}
```

egui keeps no names or types of its widgets, so a pick in an egui app tells a widget by
its words, what it reacts to (a click, a drag, the keyboard's focus), the widgets around it
with their first words, and the screenshot.

Iced keeps no source locations, so a pick tells a widget by its words and the names you
gave it, unless you mark it with where your code builds it. Keep a `here` of your own, which
is the crate's with the feature on and the widget as it is without:

```rust
#[cfg(feature = "tasket")]
pub use tasket_probe::here;

#[cfg(not(feature = "tasket"))]
pub fn here<'a, Message: 'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    content.into()
}
```

`here(button("Save").on_press(Message::Save))` then tells the file, line and column of that
call, for a pick of the button or of its words. A helper of yours that builds widgets and
calls `here` passes the place on to where the helper is called with
`#[cfg_attr(feature = "tasket", track_caller)]`. The mark draws nothing and takes no input,
but it turns the widget into an `Element`: call `here` after the widget's own methods.

To mark a whole view at once, take `tasket-probe-macros` as well, under the same feature:

```toml
[dependencies]
tasket-probe-macros = { version = "0.1", registry = "hwnhub", optional = true }

[features]
tasket = ["dep:tasket-probe", "dep:tasket-probe-macros"]
```

and put `#[cfg_attr(feature = "tasket", tasket_probe_macros::locate)]` on a view function, an
`impl` block or an inline module. It marks each item of `column!`, `row!`, `stack!` and
`grid!` with the item's own line and column, and leaves Iced's spaces and rules unmarked, so
that a click between two widgets still picks what holds them. Widgets added with `push` or
built outside those macros take `here` by hand. The marks call `::tasket_probe::here`: keep
the dependency named `tasket-probe`.

- `cargo dev` runs the app with the picker. Every running Tasket server of a release that
  supports it lists the app, and any of them can start a pick.
- `TASKET_DATA_DIR=<data dir> cargo dev` talks to that one server only, such as a dev
  server on a port of its own.
- `cargo build --release` does not compile the crate, so the release binary holds nothing
  of it. Switching the feature on in a release build fails, so the picker cannot ship.
  Cargo still puts the crate in `Cargo.lock`, so hwnhub has to be reachable when the lock
  is made or the dependencies are vendored.
- `cargo update` brings new releases of the crate. Its version follows the toolkits it
  supports: 0.1 is for Iced 0.14 and egui 0.33.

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
