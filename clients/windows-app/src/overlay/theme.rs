//! Design tokens of the companion, ported from macOS
//! `app/Sources/HeffyClient/UI/Theme.swift`. Sizes are points (DIPs):
//! the renderer draws in DIPs at each monitor's own DPI.

use crate::contracts::BuddyState;

/// Straight (not premultiplied) sRGB colour, 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn hex(v: u32) -> Self {
        Self::hexa(v, 1.0)
    }
    pub const fn hexa(v: u32, a: f32) -> Self {
        Rgba {
            r: ((v >> 16) & 0xFF) as f32 / 255.0,
            g: ((v >> 8) & 0xFF) as f32 / 255.0,
            b: (v & 0xFF) as f32 / 255.0,
            a,
        }
    }
    pub const WHITE: Rgba = Rgba::hex(0xFFFFFF);
    pub const BLACK: Rgba = Rgba::hex(0x000000);
    pub fn alpha(self, a: f32) -> Self {
        Rgba { a: self.a * a, ..self }
    }
}

/// The palette for one appearance (Windows light or dark apps setting).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub canopy: Rgba,
    pub canopy_hi: Rgba,
    pub canopy_deep: Rgba,
    pub sky: Rgba,
    pub hold: Rgba,
    pub hold_deep: Rgba,
    pub cutaway: Rgba,
    pub landed: Rgba,
    pub ink: Rgba,
    pub ink2: Rgba,
    pub ink3: Rgba,
    pub hairline: Rgba,
    pub hairline_strong: Rgba,
    pub surface: Rgba,
    pub surface_sunken: Rgba,
    /// The pill and bubble fill. macOS lays a 0.72/0.78 tint over a blurred
    /// material; Windows has no backdrop blur for a layered overlay, so the
    /// tint is nearly opaque to keep text readable on any background.
    pub material: Rgba,
    /// Graphite chrome (round 3): the primary button is ink, not a colour.
    /// `canopy` stays the companion's cobalt (its drawings, its ripple).
    pub fill: Rgba,
    pub fill_hover: Rgba,
    pub on_fill: Rgba,
    /// A primary button that cannot be pressed yet (Yes before it settles).
    pub fill_off: Rgba,
    pub on_fill_off: Rgba,
    /// The secondary button (No): a light face, a hairline, a darker bottom edge.
    pub button: Rgba,
    pub button_hover: Rgba,
    pub button_edge: Rgba,
    pub button_edge_low: Rgba,
    /// The countdown ring's arc and its track.
    pub ring: Rgba,
    pub ring_track: Rgba,
    /// The thin line between the question and the buttons.
    pub divider: Rgba,
    /// The question pill's face (the prototype's 97 % light, 94 % dark flyout).
    pub pill: Rgba,
    /// The red of "listening" (the tray dot, the listening pill).
    pub rec: Rgba,
}

impl Palette {
    /// Heffy's palette, graphite (round 3): ink and neutral surfaces for the
    /// chrome (the question pill, its buttons and ring, the status pill, the
    /// bubbles), as the prototype's graphite variant and the Windows light or
    /// dark apps setting. The colours left are the companion's: cobalt
    /// (`canopy`) for its drawings and ripple, and the mood colours (pollen
    /// "waiting for you", berry errors, mint done) plus the red of listening.
    pub fn new(dark: bool) -> Self {
        if dark {
            Palette {
                dark,
                canopy: Rgba::hex(0x7B93FF),
                canopy_hi: Rgba::hex(0xA3B3FF),
                canopy_deep: Rgba::hex(0x5A74FF),
                sky: Rgba::hex(0x7EAFFF),
                hold: Rgba::hex(0xFFCE3A),
                hold_deep: Rgba::hex(0xE8B21F),
                cutaway: Rgba::hex(0xFF4A6B),
                landed: Rgba::hex(0x22C993),
                ink: Rgba::hex(0xFFFFFF),
                ink2: Rgba::hexa(0xFFFFFF, 0.72),
                ink3: Rgba::hexa(0xFFFFFF, 0.45),
                hairline: Rgba::hexa(0xFFFFFF, 0.08),
                hairline_strong: Rgba::hexa(0xFFFFFF, 0.14),
                surface: Rgba::hex(0x28282C),
                surface_sunken: Rgba::hex(0x202024),
                material: Rgba::hexa(0x28282C, 0.97),
                fill: Rgba::hex(0xF3F3F5),
                fill_hover: Rgba::hex(0xFFFFFF),
                on_fill: Rgba::hex(0x1B1B1F),
                fill_off: Rgba::hexa(0xFFFFFF, 0.16),
                on_fill_off: Rgba::hexa(0xFFFFFF, 0.6),
                button: Rgba::hexa(0xFFFFFF, 0.07),
                button_hover: Rgba::hexa(0xFFFFFF, 0.12),
                button_edge: Rgba::hexa(0xFFFFFF, 0.09),
                button_edge_low: Rgba::hexa(0xFFFFFF, 0.12),
                ring: Rgba::hex(0xE8E8EC),
                ring_track: Rgba::hexa(0xFFFFFF, 0.16),
                divider: Rgba::hexa(0xFFFFFF, 0.12),
                pill: Rgba::hexa(0x28282C, 0.97),
                rec: Rgba::hex(0xD92C2C),
            }
        } else {
            Palette {
                dark,
                canopy: Rgba::hex(0x3D5BFF),
                canopy_hi: Rgba::hex(0x5B78FF),
                canopy_deep: Rgba::hex(0x2A43E0),
                sky: Rgba::hex(0x5E9BFF),
                hold: Rgba::hex(0xE8A90F),
                hold_deep: Rgba::hex(0xC9920F),
                cutaway: Rgba::hex(0xE5395B),
                landed: Rgba::hex(0x14A979),
                ink: Rgba::hex(0x1B1B1F),
                ink2: Rgba::hex(0x5D5E66),
                ink3: Rgba::hex(0x75767E),
                hairline: Rgba::hexa(0x000000, 0.08),
                hairline_strong: Rgba::hexa(0x000000, 0.14),
                surface: Rgba::hex(0xFFFFFF),
                surface_sunken: Rgba::hex(0xF1F2F4),
                material: Rgba::hexa(0xFCFCFD, 0.97),
                fill: Rgba::hex(0x1B1B1F),
                fill_hover: Rgba::hex(0x2E2E34),
                on_fill: Rgba::hex(0xFFFFFF),
                fill_off: Rgba::hexa(0x000000, 0.2),
                on_fill_off: Rgba::hex(0xFFFFFF),
                button: Rgba::hex(0xFFFFFF),
                button_hover: Rgba::hex(0xF6F6F7),
                button_edge: Rgba::hexa(0x000000, 0.14),
                button_edge_low: Rgba::hexa(0x000000, 0.2),
                ring: Rgba::hex(0x1B1B1F),
                ring_track: Rgba::hexa(0x000000, 0.1),
                divider: Rgba::hexa(0x000000, 0.065),
                pill: Rgba::hexa(0xFCFCFD, 0.97),
                rec: Rgba::hex(0xD92C2C),
            }
        }
    }

    /// Dot colour of the status pill per state (macOS `BuddyState.dot`).
    pub fn dot(&self, s: BuddyState) -> Rgba {
        match s {
            BuddyState::Waiting | BuddyState::Paused => self.hold,
            BuddyState::Error => self.cutaway,
            BuddyState::Done => self.landed,
            BuddyState::Listening => self.rec,
            _ => self.ink2,
        }
    }
}

/// How the companion moves (its drawing and size come from its asset,
/// `crate::companion`): points and seconds.
pub mod buddy {
    /// Where the hotspot rests relative to the user's pointer.
    pub const REST_OFFSET: (f64, f64) = (24.0, 20.0);
    pub const TRAIL_SAMPLES: usize = 12;
    pub const TRAIL_STEP: f64 = 0.022;
    pub const MAX_TILT: f64 = 40.0;

    /// Seconds to fly `d` points (macOS `flightDuration`, normal speed).
    pub fn flight_duration(d: f64) -> f64 {
        (d / 900.0).clamp(0.55, 1.2)
    }
    /// How far the flight arcs up, points.
    pub fn arc_lift(d: f64) -> f64 {
        (d * 0.22).min(110.0)
    }
}

pub mod size {
    pub const BUBBLE_RADIUS: f64 = 14.0;
    pub const CARD_RADIUS: f64 = 10.0;
    /// The status pill ("Listening", "Thinking"): the prototype's 32 pt capsule.
    pub const PILL_H: f64 = 32.0;
    pub const BUBBLE_MAX_W: f64 = 240.0;
    pub const BUBBLE_TAIL: f64 = 8.0;
    pub const BUBBLE_LINES: usize = 4;
}

/// Settings > Appearance > Text size (`text_size` in settings.json). It sets
/// the type of the question pill on the desktop (and the panel, in the
/// pages). An unknown value is the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextSize {
    Small,
    #[default]
    Default,
    Large,
    XLarge,
}

impl TextSize {
    pub const ALL: [TextSize; 4] = [TextSize::Small, TextSize::Default, TextSize::Large, TextSize::XLarge];
    pub fn key(self) -> &'static str {
        match self {
            TextSize::Small => "small",
            TextSize::Default => "default",
            TextSize::Large => "large",
            TextSize::XLarge => "xlarge",
        }
    }
    pub fn parse(s: &str) -> Option<TextSize> {
        Self::ALL.into_iter().find(|t| t.key() == s)
    }
    /// The pill's text and button labels, points (the prototype's `--p-btn`).
    pub fn pill_text(self) -> f32 {
        match self {
            TextSize::Small => 14.0,
            TextSize::Default => 15.0,
            TextSize::Large => 16.0,
            TextSize::XLarge => 18.0,
        }
    }
    /// The pill's buttons, points high (the prototype's `--p-bh` less 4).
    pub fn pill_button(self) -> f64 {
        match self {
            TextSize::Small => 32.0,
            TextSize::Default => 36.0,
            TextSize::Large => 40.0,
            TextSize::XLarge => 44.0,
        }
    }
}

/// Settings > Appearance > Font (`font` in settings.json): the system face
/// or one of the three open-licence faces that ship in `fonts/`. An unknown
/// value is the system face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontChoice {
    /// Segoe UI Variable (Segoe UI on Windows 10).
    #[default]
    System,
    Atkinson,
    Lexend,
    SourceSans,
}

impl FontChoice {
    pub const ALL: [FontChoice; 4] = [
        FontChoice::System,
        FontChoice::Atkinson,
        FontChoice::Lexend,
        FontChoice::SourceSans,
    ];
    pub fn key(self) -> &'static str {
        match self {
            FontChoice::System => "system",
            FontChoice::Atkinson => "atkinson",
            FontChoice::Lexend => "lexend",
            FontChoice::SourceSans => "source-sans",
        }
    }
    pub fn parse(s: &str) -> Option<FontChoice> {
        Self::ALL.into_iter().find(|f| f.key() == s)
    }
    /// The DirectWrite family name in the app's own font collection; None
    /// for the system face.
    pub fn family(self) -> Option<&'static str> {
        match self {
            FontChoice::System => None,
            FontChoice::Atkinson => Some("Atkinson Hyperlegible Next"),
            FontChoice::Lexend => Some("Lexend"),
            FontChoice::SourceSans => Some("Source Sans 3"),
        }
    }
}

/// What the person chose in Settings > Appearance, as the overlay uses it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Appearance {
    pub size: TextSize,
    pub font: FontChoice,
}

impl Appearance {
    /// From the settings' strings; anything unknown is the default.
    pub fn of(text_size: &str, font: &str) -> Appearance {
        Appearance {
            size: TextSize::parse(text_size).unwrap_or_default(),
            font: FontChoice::parse(font).unwrap_or_default(),
        }
    }
    /// Every combination: four sizes by four fonts.
    pub fn all() -> impl Iterator<Item = Appearance> {
        TextSize::ALL
            .into_iter()
            .flat_map(|size| FontChoice::ALL.into_iter().map(move |font| Appearance { size, font }))
    }
}

/// Fonts (DirectWrite): family, size in DIPs, weight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Font {
    /// The question pill's question and button labels: semibold, at the
    /// size and in the face the person chose (Settings > Appearance).
    Pill(Appearance),
    /// 13 semibold: the status pill's word ("Listening").
    Status,
    /// 12 semibold: drawn label pills.
    Label,
    /// 13 regular: say / transcript bubble (the prototype's bubble).
    Bubble,
    /// 11 semibold monospaced digits: the countdown number.
    Mono,
    /// 12.5 semibold: drawn labels.
    DrawLabel,
    /// 15 semibold: drawn `text`.
    DrawText,
    /// 12.5 regular: note cards.
    Card,
    /// 13 regular: answer body.
    Body,
    /// 15 semibold: answer heading.
    Heading,
    /// 13.5 semibold: answer sub-heading.
    Heading2,
    /// 11 medium: card header ("AI model").
    Caption,
    /// 13 bold: step badge numbers.
    Badge,
    /// 9.5 heavy: the "H" mark.
    Mark,
    /// 11 regular monospaced: code in the answer card.
    Code,
}

impl Font {
    pub fn size(self) -> f32 {
        match self {
            Font::Pill(a) => a.size.pill_text(),
            Font::Status => 13.0,
            Font::Label => 12.0,
            Font::Bubble => 13.0,
            Font::Heading2 => 13.5,
            Font::Mono | Font::Code => 11.0,
            Font::DrawLabel | Font::Card => 12.5,
            Font::DrawText | Font::Heading => 15.0,
            Font::Body | Font::Badge => 13.0,
            Font::Caption => 11.0,
            Font::Mark => 9.5,
        }
    }
    /// DirectWrite weight (400 regular, 500 medium, 600 semibold, 700 bold, 800 heavy).
    pub fn weight(self) -> i32 {
        match self {
            Font::Card | Font::Body | Font::Code | Font::Bubble => 400,
            Font::Caption => 500,
            Font::Badge => 700,
            Font::Mark => 800,
            _ => 600,
        }
    }
    /// Monospaced family (code). The countdown digits use Segoe UI, whose
    /// figures are already tabular.
    pub fn mono(self) -> bool {
        self == Font::Code
    }
    /// The face, when it is one of the app's own fonts.
    pub fn choice(self) -> FontChoice {
        match self {
            Font::Pill(a) => a.font,
            _ => FontChoice::System,
        }
    }
}
