# tasket-probe

Picks a widget in a Rust desktop app for a [Tasket](https://github.com/hawwwran/tasket)
task, as Tasket's browser extension picks an element on a web page. Start *Pick element*
from Tasket or press Ctrl+Shift+C in your app, click a widget in your app's window, and
Tasket files a task with the widget's text, its place in the window and a screenshot.

It is for Iced 0.14 and egui 0.33, on Rust 1.91 or newer, and goes into dev builds only.
It is licensed MIT OR Apache-2.0, apart from the rest of Tasket, so any app can take it.
`examples/pick.rs` is a small Iced app with it built in; from a checkout of Tasket:

```sh
cargo run -p tasket-probe --features iced --example pick
```

While you pick, the widget under the pointer is outlined, Alt+Up and Alt+Down move to its
parent and back, a click picks it and Esc stops. With several Tasket servers running, the
key first lists them over the window by their data dirs, and a number or a click chooses.

## Taking the crate

Its releases are published to a Cargo registry on hwnhub, not to crates.io. Name the
registry once, in your app's `.cargo/config.toml`, with an alias for the dev build:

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

Its version follows the toolkits it supports: 0.1 is for Iced 0.14 and egui 0.33.
`cargo update` brings its new releases.

## In an Iced app

Five additions, each under the feature:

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

An app with no subscription of its own gives the probe's to the application instead:

```rust
let application = iced::application(boot, App::update, App::view);
#[cfg(feature = "tasket")]
let application = application.subscription(|app: &App| app.probe.subscription().map(Message::Probe));
application.run()
```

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

## In an egui app

An egui app on eframe takes three additions: the probe sees the input before egui does, to
keep your app's clicks and keys from it while you pick, and reads your widgets after your
UI:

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

## Running it

- `cargo dev` runs the app with the picker. Every running Tasket server of a release that
  supports it lists the app, and any of them can start a pick.
- `TASKET_DATA_DIR=<data dir> cargo dev` talks to that one server only, such as a dev
  server on a port of its own.
- With no Tasket server running, a pick is written to files in
  `$XDG_RUNTIME_DIR/tasket-probe/`.
- `cargo build --release` does not compile the crate, so the release binary holds nothing
  of it. Switching the feature on in a build without debug assertions fails to compile, so
  the picker cannot ship by mistake.
- Cargo still puts the crate in `Cargo.lock`, so hwnhub has to be reachable when the lock
  is made or the dependencies are vendored, for the standard build too.

## A dev release

A dev release is a second, optimized build of your app with the picker in it, published
apart from the standard release, so that you can pick in the app as people install it.
The crate's feature `dev-release` lets a build without debug assertions hold the picker;
give your app a feature that turns it on with your own:

```toml
[features]
dev-release = ["tasket", "tasket-probe/dev-release"]
```

and build that release with `--features dev-release`. Show "dev" after the version
somewhere in the app, such as an About window or the foot of a settings page, so that the
two installs are told apart:

```rust
const VERSION: &str = if cfg!(feature = "tasket") {
    concat!(env!("CARGO_PKG_VERSION"), " dev")
} else {
    env!("CARGO_PKG_VERSION")
};
```

## In a Flatpak

The picker finds Tasket's servers in `$XDG_RUNTIME_DIR/tasket/`, where each lists itself,
reads the token of a server from the server's data dir, and talks to it on 127.0.0.1. A
Flatpak of the dev release needs those three, in its finish-args:

```
--filesystem=xdg-run/tasket:ro
--filesystem=~/.local/share/tasket/token:ro
--share=network
```

`~/.local/share/tasket` is the data dir of an installed Tasket, the Flatpak from hwnhub
included. A Tasket on a data dir of its own needs that dir's `token` instead. An app that
reads the home folder already needs no token line, and one with the network already no
network line.

A Flatpak builds offline from vendored crates, and `cargo vendor` takes this crate from
hwnhub's registry beside the ones from crates.io. The build's Cargo config then replaces
both sources:

```toml
[source.crates-io]
replace-with = "vendored"

[source."sparse+https://hawwwran.github.io/hwnhub/cargo/index/"]
registry = "sparse+https://hawwwran.github.io/hwnhub/cargo/index/"
replace-with = "vendored"

[source.vendored]
directory = "vendor"
```

The standard build needs the replacement as well, as Cargo resolves the crate there too.
