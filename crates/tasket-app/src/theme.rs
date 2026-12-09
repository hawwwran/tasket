//! The design (documents/design): its tokens, its fonts and the widget styles drawn from
//! them. Two layouts share the tokens' names and differ in their values: Lanes is quiet,
//! with indigo for what is selected or worked on; Roll call sets actions in ink and gives
//! every agent a colour of its own. Views take the tokens as `t` and never name a colour.

use std::borrow::Cow;
use std::sync::LazyLock;

use iced::overlay::menu;
use iced::widget::{button, container, pick_list, rule, text_editor, text_input};
use iced::{Background, Border, Color, Font, Pixels, Settings, Shadow, Theme, Vector, color, font};
use tasket_types::AgentId;

/// How the app arranges its views. The user switches between the two.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Layout {
    /// A rail of agents, the queue beside it, the task beside the queue.
    #[default]
    Lanes,
    /// A sentence per agent, its question answered where it stands.
    RollCall,
}

impl Layout {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Lanes => "Lanes",
            Self::RollCall => "Roll call",
        }
    }

    pub(crate) fn other(self) -> Self {
        match self {
            Self::Lanes => Self::RollCall,
            Self::RollCall => Self::Lanes,
        }
    }

    pub(crate) fn tokens(self, dark: bool) -> T {
        match (self, dark) {
            (Self::Lanes, false) => &LANES,
            (Self::Lanes, true) => &LANES_DARK,
            (Self::RollCall, false) => &ROLL,
            (Self::RollCall, true) => &ROLL_DARK,
        }
    }
}

/// Whose word decides between the light and the dark colours: the desktop's, or the
/// user's whatever the desktop says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub(crate) const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    /// Whether the app draws dark, on a desktop that is `system_dark`.
    pub(crate) fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

pub(crate) type T = &'static Tokens;

#[derive(Debug)]
pub(crate) struct Tokens {
    pub(crate) layout: Layout,
    dark: bool,
    /// The window.
    pub(crate) paper: Color,
    /// The rail, panels and tracks: one step off the paper.
    pub(crate) soft: Color,
    pub(crate) ink: Color,
    pub(crate) muted: Color,
    pub(crate) line: Color,
    /// Fills what is selected and the main action.
    pub(crate) accent: Color,
    pub(crate) on_accent: Color,
    /// Accent as text, on the paper or on its tint.
    pub(crate) accent_ink: Color,
    pub(crate) accent_tint: Color,
    pub(crate) accent_line: Color,
    /// What waits for the user, and nothing else.
    pub(crate) ask: Color,
    pub(crate) ask_tint: Color,
    pub(crate) ask_line: Color,
    pub(crate) done: Color,
    pub(crate) done_tint: Color,
    pub(crate) danger: Color,
    /// Lamps of agents that do nothing.
    pub(crate) idle: Color,
    /// Corners of buttons and fields; Roll call's are pills.
    pub(crate) radius: f32,
    /// Corners of panels and bubbles.
    pub(crate) panel_radius: f32,
    /// Names and titles.
    pub(crate) display: Font,
    pub(crate) size: Sizes,
}

#[derive(Debug)]
pub(crate) struct Sizes {
    pub(crate) small: f32,
    pub(crate) body: f32,
    /// What people wrote: a task's text, a question.
    pub(crate) lead: f32,
    pub(crate) heading: f32,
    pub(crate) title: f32,
}

const LANES: Tokens = Tokens {
    layout: Layout::Lanes,
    dark: false,
    paper: color!(0xffffff),
    soft: color!(0xf1f2f6),
    ink: color!(0x1b1e2b),
    muted: color!(0x687086),
    line: color!(0xe1e4ec),
    accent: color!(0x4750d4),
    on_accent: color!(0xffffff),
    accent_ink: color!(0x4750d4),
    accent_tint: color!(0xecedfc),
    accent_line: color!(0xc9ccf5),
    ask: color!(0xb4530a),
    ask_tint: color!(0xfff3dc),
    ask_line: color!(0xe9c58f),
    done: color!(0x1e7f4f),
    done_tint: color!(0xe4f4ea),
    danger: color!(0xc4314b),
    idle: color!(0x9aa1b4),
    radius: 7.0,
    panel_radius: 8.0,
    display: BOLD,
    size: Sizes {
        small: 12.0,
        body: 13.0,
        lead: 14.0,
        heading: 16.0,
        title: 17.0,
    },
};

const LANES_DARK: Tokens = Tokens {
    dark: true,
    paper: color!(0x171a23),
    soft: color!(0x1f2330),
    ink: color!(0xe6e8f0),
    muted: color!(0x969db3),
    line: color!(0x2e3345),
    accent: color!(0x5560e0),
    on_accent: color!(0xffffff),
    accent_ink: color!(0xaab0ff),
    accent_tint: color!(0x262a4d),
    accent_line: color!(0x3d4380),
    ask: color!(0xf0b44c),
    ask_tint: color!(0x3a2c12),
    ask_line: color!(0x6b4f1e),
    done: color!(0x5cc88f),
    done_tint: color!(0x16301f),
    danger: color!(0xf0718a),
    idle: color!(0x5d6480),
    ..LANES
};

const ROLL: Tokens = Tokens {
    layout: Layout::RollCall,
    dark: false,
    paper: color!(0xffffff),
    soft: color!(0xf3f4f6),
    ink: color!(0x15171c),
    muted: color!(0x676d7a),
    line: color!(0xe4e6ea),
    accent: color!(0x15171c),
    on_accent: color!(0xffffff),
    accent_ink: color!(0x15171c),
    accent_tint: color!(0xe9ebef),
    accent_line: color!(0x15171c),
    ask: color!(0xb4530a),
    ask_tint: color!(0xfff3dc),
    ask_line: color!(0xe9c58f),
    done: color!(0x2b7a4b),
    done_tint: color!(0xe4f4ea),
    danger: color!(0xc4314b),
    idle: color!(0x868e96),
    radius: 100.0,
    panel_radius: 14.0,
    display: CONDENSED,
    size: Sizes {
        small: 13.0,
        body: 14.0,
        lead: 16.0,
        heading: 15.0,
        title: 26.0,
    },
};

const ROLL_DARK: Tokens = Tokens {
    dark: true,
    paper: color!(0x15171c),
    soft: color!(0x1f2229),
    ink: color!(0xf1f2f4),
    muted: color!(0x9aa0ad),
    line: color!(0x2c3038),
    accent: color!(0xf1f2f4),
    on_accent: color!(0x15171c),
    accent_ink: color!(0xf1f2f4),
    accent_tint: color!(0x2c3038),
    accent_line: color!(0xf1f2f4),
    ask: color!(0xf0b44c),
    ask_tint: color!(0x3a2c12),
    ask_line: color!(0x6b4f1e),
    done: color!(0x5cc88f),
    done_tint: color!(0x16301f),
    danger: color!(0xf0718a),
    idle: color!(0x6c727d),
    ..ROLL
};

/// An agent's colour in Roll call: its tile, its speech and its name where it speaks.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Hue {
    /// The tile, under a white letter.
    pub(crate) solid: Color,
    /// The name, on the tint.
    pub(crate) ink: Color,
    /// The speech bubble.
    pub(crate) tint: Color,
}

/// Solid, tint on light, tint on dark, ink on dark.
const HUES: [(Color, Color, Color, Color); 8] = [
    (
        color!(0xd9480f),
        color!(0xfff1e8),
        color!(0x3a2015),
        color!(0xff9d6c),
    ),
    (
        color!(0x0b7285),
        color!(0xe3f4f7),
        color!(0x12303a),
        color!(0x66c7d9),
    ),
    (
        color!(0x6741d9),
        color!(0xefeafc),
        color!(0x2a2150),
        color!(0xb39dfa),
    ),
    (
        color!(0xc2255c),
        color!(0xfde8ef),
        color!(0x3d1626),
        color!(0xf58bb0),
    ),
    (
        color!(0x2b8a3e),
        color!(0xe6f6ea),
        color!(0x15301c),
        color!(0x7fd491),
    ),
    (
        color!(0x1864ab),
        color!(0xe5f1fb),
        color!(0x14293f),
        color!(0x7fbcf5),
    ),
    (
        color!(0x9c36b5),
        color!(0xf6e8fa),
        color!(0x33183c),
        color!(0xdc94ee),
    ),
    (
        color!(0x7a6200),
        color!(0xfbf3d0),
        color!(0x332b08),
        color!(0xe0c45a),
    ),
];

impl Tokens {
    /// The colour of agent `id`, the same wherever it shows. Agents the server has
    /// forgotten have none.
    pub(crate) fn hue(&self, id: Option<AgentId>) -> Hue {
        let Some(id) = id else {
            return Hue {
                solid: self.idle,
                ink: self.muted,
                tint: self.soft,
            };
        };
        // Ids start at one: the first agent gets the first colour.
        let (solid, tint, dark_tint, dark_ink) =
            HUES[(id - 1).rem_euclid(HUES.len() as i64) as usize];
        if self.dark {
            Hue {
                solid,
                ink: dark_ink,
                tint: dark_tint,
            }
        } else {
            Hue {
                solid,
                ink: solid,
                tint,
            }
        }
    }

    /// The six colours Iced's own widgets draw with, for those the views do not style:
    /// scroll bars, check boxes, the markdown of a task.
    pub(crate) fn theme(&'static self) -> Theme {
        static THEMES: LazyLock<[Theme; 4]> = LazyLock::new(|| {
            [&LANES, &LANES_DARK, &ROLL, &ROLL_DARK].map(|t: T| {
                Theme::custom(
                    "Tasket",
                    iced::theme::Palette {
                        background: t.paper,
                        text: t.ink,
                        primary: t.accent,
                        success: t.done,
                        warning: t.ask,
                        danger: t.danger,
                    },
                )
            })
        });
        let at = match (self.layout, self.dark) {
            (Layout::Lanes, false) => 0,
            (Layout::Lanes, true) => 1,
            (Layout::RollCall, false) => 2,
            (Layout::RollCall, true) => 3,
        };
        THEMES[at].clone()
    }

    fn corner(&self, small: bool) -> f32 {
        // A pill stays a pill; a rounded corner tightens on a small control.
        if small && self.radius < 50.0 {
            self.radius - 1.0
        } else {
            self.radius
        }
    }

    /// The main action of a view.
    pub(crate) fn primary(&'static self) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, status| {
            let fill = match status {
                button::Status::Hovered => mix(self.accent, self.paper, 0.12),
                button::Status::Pressed => mix(self.accent, self.ink, 0.15),
                button::Status::Active => self.accent,
                button::Status::Disabled => mix(self.accent, self.paper, 0.55),
            };
            button::Style {
                background: Some(fill.into()),
                text_color: self.on_accent,
                border: Border::default().rounded(self.radius),
                ..button::Style::default()
            }
        }
    }

    /// Any other action: outlined.
    pub(crate) fn quiet(&'static self) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, status| button::Style {
            background: Some(
                match status {
                    button::Status::Hovered | button::Status::Pressed => self.soft,
                    button::Status::Active | button::Status::Disabled => self.paper,
                }
                .into(),
            ),
            text_color: match status {
                button::Status::Disabled => self.muted,
                _ => self.ink,
            },
            border: Border {
                color: self.line,
                width: 1.0,
                radius: self.radius.into(),
            },
            ..button::Style::default()
        }
    }

    /// An action that cannot be undone.
    pub(crate) fn dangerous(&'static self) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, status| button::Style {
            background: Some(
                match status {
                    button::Status::Hovered | button::Status::Pressed => {
                        mix(self.danger, self.ink, 0.12)
                    }
                    button::Status::Active => self.danger,
                    button::Status::Disabled => mix(self.danger, self.paper, 0.55),
                }
                .into(),
            ),
            text_color: color!(0xffffff),
            border: Border::default().rounded(self.radius),
            ..button::Style::default()
        }
    }

    /// A name that opens what it names, in the ink of the links in a task's words.
    pub(crate) fn link(&'static self) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then(|| self.soft.into()),
                text_color: self.accent_ink,
                border: Border::default().rounded(self.corner(true)),
                ..button::Style::default()
            }
        }
    }

    /// An action in a line of text: no outline until the pointer is on it.
    pub(crate) fn ghost(&'static self) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then(|| self.soft.into()),
                text_color: if hovered { self.ink } else { self.muted },
                border: Border::default().rounded(self.corner(true)),
                ..button::Style::default()
            }
        }
    }

    /// An entry of the rail, on the soft ground: the selected one lifts onto paper.
    pub(crate) fn nav(
        &'static self,
        selected: bool,
    ) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: if selected {
                    Some(self.paper.into())
                } else if hovered {
                    Some(mix(self.soft, self.ink, 0.05).into())
                } else {
                    None
                },
                text_color: self.ink,
                border: Border {
                    color: if selected {
                        self.line
                    } else {
                        Color::TRANSPARENT
                    },
                    width: 1.0,
                    radius: self.corner(false).min(8.0).into(),
                },
                ..button::Style::default()
            }
        }
    }

    /// A task in a list: a card of its own also while the pointer is elsewhere, so that
    /// the list reads as one. No shadow: tiny-skia redraws a changed quad and 1 px around
    /// it, so a shadow past that is left behind as lines when the pointer moves over.
    pub(crate) fn task_row(
        &'static self,
        selected: bool,
        asks: bool,
    ) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let (fill, edge) = match (selected, asks) {
                (true, _) => (self.accent_tint, self.accent_line),
                (false, true) => (self.ask_tint, self.ask_line),
                (false, false) if hovered => (self.soft, self.line),
                (false, false) => (self.paper, self.line),
            };
            button::Style {
                background: Some(fill.into()),
                text_color: self.ink,
                border: Border {
                    color: if hovered && !selected {
                        mix(edge, self.ink, 0.15)
                    } else {
                        edge
                    },
                    width: 1.0,
                    radius: self.corner(false).min(8.0).into(),
                },
                ..button::Style::default()
            }
        }
    }

    /// An entry of a menu: filled while it is the one the keys are on, or under the
    /// pointer.
    pub(crate) fn choice(
        &'static self,
        highlighted: bool,
    ) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let (fill, edge) = match (highlighted, hovered) {
                (true, _) => (Some(self.accent_tint), self.accent_line),
                (false, true) => (Some(self.soft), Color::TRANSPARENT),
                (false, false) => (None, Color::TRANSPARENT),
            };
            button::Style {
                background: fill.map(Background::from),
                text_color: self.ink,
                border: Border {
                    color: edge,
                    width: 1.0,
                    radius: self.corner(false).min(8.0).into(),
                },
                ..button::Style::default()
            }
        }
    }

    /// One choice of a segmented control, on its soft track.
    pub(crate) fn segment(
        &'static self,
        on: bool,
    ) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: on.then(|| self.paper.into()),
                text_color: if on || hovered { self.ink } else { self.muted },
                border: Border {
                    color: if on { self.line } else { Color::TRANSPARENT },
                    width: 1.0,
                    radius: (self.radius - 2.0).into(),
                },
                ..button::Style::default()
            }
        }
    }

    pub(crate) fn field(&'static self) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
        move |_, status| text_input::Style {
            background: self.paper.into(),
            border: Border {
                color: match status {
                    text_input::Status::Focused { .. } => self.accent,
                    _ => self.line,
                },
                width: 1.0,
                radius: self.radius.min(8.0).into(),
            },
            icon: self.muted,
            placeholder: self.muted,
            value: self.ink,
            selection: self.selection(),
        }
    }

    /// A field inside a bar that draws the outline itself.
    pub(crate) fn bare_field(
        &'static self,
    ) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
        move |_, _| text_input::Style {
            background: Color::TRANSPARENT.into(),
            border: Border::default(),
            icon: self.muted,
            placeholder: self.muted,
            value: self.ink,
            selection: self.selection(),
        }
    }

    /// A reply box inside a panel that draws the outline itself.
    pub(crate) fn bare_editor(
        &'static self,
    ) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
        move |_, _| text_editor::Style {
            background: Color::TRANSPARENT.into(),
            border: Border::default(),
            placeholder: self.muted,
            value: self.ink,
            selection: self.selection(),
        }
    }

    fn selection(&self) -> Color {
        mix(self.accent_ink, self.paper, 0.7)
    }

    pub(crate) fn select(&'static self) -> impl Fn(&Theme, pick_list::Status) -> pick_list::Style {
        move |_, status| pick_list::Style {
            text_color: self.ink,
            placeholder_color: self.muted,
            handle_color: self.muted,
            background: match status {
                pick_list::Status::Hovered | pick_list::Status::Opened { .. } => self.soft,
                pick_list::Status::Active => self.paper,
            }
            .into(),
            border: Border {
                color: self.line,
                width: 1.0,
                radius: self.radius.into(),
            },
        }
    }

    /// A choice set in a sentence: a soft pill without an outline.
    pub(crate) fn inline_select(
        &'static self,
    ) -> impl Fn(&Theme, pick_list::Status) -> pick_list::Style {
        move |_, status| pick_list::Style {
            text_color: self.ink,
            placeholder_color: self.muted,
            handle_color: self.muted,
            background: match status {
                pick_list::Status::Hovered | pick_list::Status::Opened { .. } => {
                    mix(self.soft, self.ink, 0.06)
                }
                pick_list::Status::Active => self.soft,
            }
            .into(),
            border: Border::default().rounded(self.radius),
        }
    }

    pub(crate) fn menu(&'static self) -> impl Fn(&Theme) -> menu::Style {
        move |_| menu::Style {
            background: self.paper.into(),
            border: Border {
                color: self.line,
                width: 1.0,
                radius: 8.0.into(),
            },
            text_color: self.ink,
            selected_text_color: self.ink,
            selected_background: self.accent_tint.into(),
            shadow: self.shadow(),
        }
    }

    /// What floats over the window: a menu, a dialog.
    pub(crate) fn shadow(&self) -> Shadow {
        Shadow {
            color: Color {
                a: if self.dark { 0.5 } else { 0.18 },
                ..color!(0x141828)
            },
            offset: Vector::new(0.0, 8.0),
            blur_radius: 24.0,
        }
    }

    pub(crate) fn rule(&'static self) -> impl Fn(&Theme) -> rule::Style {
        move |_| rule::Style {
            color: self.line,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        }
    }
}

/// A filled, rounded box.
pub(crate) fn fill(color: Color, radius: impl Into<iced::border::Radius>) -> container::Style {
    container::Style {
        background: Some(color.into()),
        border: Border::default().rounded(radius),
        ..container::Style::default()
    }
}

/// An outlined, rounded box.
pub(crate) fn outline(
    ground: Color,
    line: Color,
    width: f32,
    radius: impl Into<iced::border::Radius>,
) -> container::Style {
    container::Style {
        background: Some(ground.into()),
        border: Border {
            color: line,
            width,
            radius: radius.into(),
        },
        ..container::Style::default()
    }
}

/// `amount` of `b` in `a`.
pub(crate) fn mix(a: Color, b: Color, amount: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * amount,
        g: a.g + (b.g - a.g) * amount,
        b: a.b + (b.b - a.b) * amount,
        a: a.a + (b.a - a.a) * amount,
    }
}

pub(crate) const REGULAR: Font = Font::with_name("Roboto");
pub(crate) const MEDIUM: Font = Font {
    weight: font::Weight::Medium,
    ..REGULAR
};
pub(crate) const BOLD: Font = Font {
    weight: font::Weight::Bold,
    ..REGULAR
};
pub(crate) const MONO: Font = Font::with_name("Roboto Mono");
/// The app's own icons, at the code points of [`crate::ui::Icon`].
pub(crate) const ICONS: Font = Font::with_name("Tasket Icons");
const CONDENSED: Font = Font {
    weight: font::Weight::Bold,
    ..Font::with_name("Roboto Condensed")
};

/// The fonts travel with the app: a Flatpak sees only some of the host's, and the design
/// is measured for these. Tasket is under the AGPL, so a font compiled into it has to be
/// under a licence the AGPL can take in: Roboto and Roboto Mono are under Apache 2.0,
/// and the icons are Tasket's own (`fonts/README.md`).
pub(crate) fn settings() -> Settings {
    Settings {
        fonts: vec![
            Cow::Borrowed(include_bytes!("../fonts/Roboto-Regular.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../fonts/Roboto-Italic.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../fonts/Roboto-Medium.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../fonts/Roboto-Bold.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../fonts/RobotoCondensed-Bold.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../fonts/RobotoMono-Regular.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../fonts/Tasket-Icons.ttf").as_slice()),
        ],
        default_font: REGULAR,
        default_text_size: Pixels(14.0),
        ..Settings::default()
    }
}
