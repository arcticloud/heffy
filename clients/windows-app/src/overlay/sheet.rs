//! `heffy --companion-sheet DIR`: draws every built-in companion in every
//! state through the overlay's own Direct2D path into PNG files, with no
//! window. Used to look at the art at 1x, 2x and 4x on light and dark
//! backgrounds (and at the app mark's sizes) before it ships.
//!
//! `heffy --companion-sheet DIR FILE.json ...` draws the given asset files
//! instead (a companion made by `svg2companion.py`, or a mark): a new art set
//! is looked at through the app's own renderer before it replaces anything.

use super::anim::{Rect, Vec2};
use super::model::{Model, home_tip};
use super::render::{Gfx, Mat, build_scene, mat_mul, scale, translate};
use super::theme::{Appearance, FontChoice, Palette, Rgba, TextSize};
use crate::companion::{self, Companion};
use crate::contracts::{BuddyState, OverlayCmd};
use std::path::{Path, PathBuf};

/// Light and dark desktop colours behind the tiles.
const BACKS: [(&str, Rgba); 2] = [
    (
        "light",
        Rgba {
            r: 0.965,
            g: 0.961,
            b: 0.949,
            a: 1.0,
        },
    ),
    (
        "dark",
        Rgba {
            r: 0.106,
            g: 0.110,
            b: 0.149,
            a: 1.0,
        },
    ),
];
const SCALES: [f64; 3] = [1.0, 2.0, 4.0];
/// Moments of each state drawn into the motion strips, seconds.
const AGES: [f64; 8] = [0.0, 0.15, 0.3, 0.5, 0.8, 1.2, 1.7, 2.4];

/// The companions and the mark the sheet draws: the built-in ones, or the
/// asset files named after DIR.
fn sources(files: &[String]) -> Result<(Vec<&'static Companion>, &'static str), String> {
    if files.is_empty() {
        return Ok((companion::all().iter().collect(), companion::MARK));
    }
    let mut list = Vec::new();
    let mut mark = companion::MARK;
    for f in files {
        let json: &'static str = Box::leak(
            std::fs::read_to_string(f)
                .map_err(|e| format!("{f}: {e}"))?
                .into_boxed_str(),
        );
        let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("{f}: {e}"))?;
        if v.get("states").is_some() {
            list.push(&*Box::leak(Box::new(
                Companion::parse(json).map_err(|e| format!("{f}: {e}"))?,
            )));
        } else if v.get("large").is_some() {
            mark = json;
        } else {
            return Err(format!("{f}: neither a companion nor a mark"));
        }
    }
    Ok((list, mark))
}

pub fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "--states") {
        let dir = args
            .iter()
            .find(|a| !a.starts_with("--"))
            .ok_or("usage: heffy --companion-sheet DIR --states")?;
        return states(Path::new(dir));
    }
    if args.iter().any(|a| a == "--pills") {
        let dir = args
            .iter()
            .find(|a| !a.starts_with("--"))
            .ok_or("usage: heffy --companion-sheet DIR --pills")?;
        return pills(Path::new(dir));
    }
    let dir = PathBuf::from(
        args.first()
            .ok_or("usage: heffy --companion-sheet DIR [ASSET.json ...] | DIR --pills")?,
    );
    let (list, mark) = sources(&args[1..])?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut g = Gfx::new().map_err(|e| e.to_string())?;
    let mut keys: Vec<&str> = companion::STATES.to_vec();
    keys.insert(1, companion::IDLE_WAKE);
    let mut index = String::new();
    for &c in &list {
        for key in &keys {
            for s in SCALES {
                for (bg, back) in BACKS {
                    // A still frame a little into the state (props have popped).
                    let name = format!("{}_{}_{}x_{}.png", c.id, key, s as u32, bg);
                    tile(&mut g, c, key, 1.0, 0.0, s, back, &dir.join(&name))?;
                    index.push_str(&format!("still {} {} {} {} {}\n", c.id, key, s as u32, bg, name));
                }
            }
            // Motion strip at 2x on both backgrounds, plus a 1x strip with a
            // loud and a quiet microphone for listening.
            for (bg, back) in BACKS {
                for (i, age) in AGES.iter().enumerate() {
                    let mic = if i % 2 == 0 { 0.8 } else { 0.1 };
                    let name = format!("{}_{}_t{}_{}.png", c.id, key, i, bg);
                    tile(&mut g, c, key, *age, mic, 2.0, back, &dir.join(&name))?;
                    index.push_str(&format!("motion {} {} {} {} {} {}\n", c.id, key, i, age, bg, name));
                }
            }
            // The full (picker) drawing at 96 px tall.
            for (bg, back) in BACKS {
                let name = format!("{}_{}_picker_{}.png", c.id, key, bg);
                picker(&mut g, c, key, back, bg == "dark", &dir.join(&name))?;
                index.push_str(&format!("picker {} {} {} {}\n", c.id, key, bg, name));
            }
        }
    }
    for size in [16u32, 20, 24, 32, 40, 48, 64, 128, 256] {
        for (kind, px) in [
            ("mark", companion::mark_bgra_of(mark, size)),
            ("listening", companion::mark_bgra_listening_of(mark, size)),
        ] {
            let name = format!("mark_{kind}_{size}.png");
            write_png(&dir.join(&name), size, size, &px, true)?;
            index.push_str(&format!("mark {kind} {size} {name}\n"));
        }
    }
    for &c in &list {
        for (bg, back) in BACKS {
            for s in [1.0, 2.0] {
                for (name, _) in SCENES {
                    let file = format!("scene_{}_{}_{}x_{}.png", c.id, name, s as u32, bg);
                    scene(&mut g, c, name, s, bg == "dark", back, &dir.join(&file))?;
                    index.push_str(&format!("scene {} {} {} {} {}\n", c.id, name, s as u32, bg, file));
                }
            }
        }
    }
    std::fs::write(dir.join("index.txt"), index).map_err(|e| e.to_string())?;
    println!("wrote {}", dir.display());
    Ok(())
}

/// One overlay-size tile: the cursor-size or full drawing exactly as the
/// overlay places it at `s` px per pt, hotspot near the top-left, keyline on.
#[allow(clippy::too_many_arguments)]
fn tile(
    g: &mut Gfx,
    c: &'static Companion,
    key: &str,
    age: f64,
    mic: f64,
    s: f64,
    back: Rgba,
    out: &Path,
) -> Result<(), String> {
    let k = c.pt_per_unit();
    // The margin grows with the scale like the offset below, so a figure
    // that fills its box is not cut at 4x.
    let (w, h) = (
        (c.box_size.0 * k * s * 1.15 + 8.0 * s).ceil() as u32,
        (c.box_size.1 * k * s * 1.2 + 8.0 * s).ceil() as u32,
    );
    let place: Mat = mat_mul(
        mat_mul(translate(-c.hotspot.0, -c.hotspot.1), scale(k * s)),
        translate(c.hotspot.0 * k * s + 6.0 * s, c.hotspot.1 * k * s + 10.0 * s),
    );
    let px = g
        .offscreen(w, h, back, |g| g.figure(c, key, age, mic, s, place, true))
        .map_err(|e| e.to_string())?;
    write_png(out, w, h, &px, false)
}

/// The full drawing fitted 96 px tall, as the picker shows it.
fn picker(g: &mut Gfx, c: &'static Companion, key: &str, back: Rgba, dark: bool, out: &Path) -> Result<(), String> {
    let (bx, by, bw, bh) = {
        let b = c.art(key).bounds(false);
        (b.0, b.1, b.2 - b.0, b.3 - b.1)
    };
    let (w, h) = (160u32, 112u32);
    let fit = (96.0 / bh).min(148.0 / bw);
    let place: Mat = mat_mul(
        mat_mul(translate(-bx, -by), scale(fit)),
        translate((w as f64 - bw * fit) / 2.0, (h as f64 - bh * fit) / 2.0),
    );
    // The picker never draws the cursor-size art: pretend it is big.
    let px = g
        .offscreen(w, h, back, |g| g.figure(c, key, 1.0, 0.4, 100.0, place, dark))
        .map_err(|e| e.to_string())?;
    write_png(out, w, h, &px, false)
}

/// Whole overlay frames, drawn by the overlay's own model and scene code:
/// (name, what happens before the frame is taken).
const SCENES: [(&str, &str); 7] = [
    ("flight", "flies to a point while working: lean, trail, label"),
    ("listening", "listening to a loud voice"),
    ("thinking", "thinking, with its label"),
    ("say", "says something in a bubble"),
    ("confirm", "asks before a risky step: the pill"),
    (
        "handover",
        "asks a question too long for the pill: it hands over to the panel",
    ),
    ("done", "has landed after the task"),
];

/// One overlay frame for `name` on a 460 x 260 pt piece of desktop at `s`
/// px per pt.
#[allow(clippy::too_many_arguments)]
fn scene(
    g: &mut Gfx,
    c: &'static Companion,
    name: &str,
    s: f64,
    dark: bool,
    back: Rgba,
    out: &Path,
) -> Result<(), String> {
    let (w, h) = ((460.0 * s) as u32, (260.0 * s) as u32);
    let mon = Rect::new(0.0, 0.0, w as f64, h as f64);
    let mut m = Model::new();
    let ptr = Vec2::new(90.0 * s, 170.0 * s);
    let mut now = 100.0;
    let run = |m: &mut Model, cmd: Option<OverlayCmd>, secs: f64, now: &mut f64| {
        if let Some(cmd) = cmd {
            m.apply(cmd, *now, ptr, s);
        }
        let end = *now + secs;
        while *now < end {
            *now += 1.0 / 60.0;
            m.advance(ptr, s, *now);
        }
    };
    // Set directly: an asset file from the command line is not built in.
    m.companion = c;
    m.set_home(home_tip(mon, m.tip_extent(s), s), s);
    // The pill's random spot, fixed so the frames can be compared.
    m.fixed_place = Some((0.55, 0.62));
    run(&mut m, Some(OverlayCmd::Show { visible: true }), 0.5, &mut now);
    let state = |st: BuddyState, t: Option<&str>| {
        Some(OverlayCmd::State {
            state: st,
            text: t.map(str::to_string),
        })
    };
    match name {
        "flight" => {
            run(
                &mut m,
                state(BuddyState::Working, Some("Clicking Search")),
                0.2,
                &mut now,
            );
            run(
                &mut m,
                Some(OverlayCmd::Point {
                    x: 380.0 * s,
                    y: 70.0 * s,
                }),
                0.32,
                &mut now,
            );
        }
        "listening" => {
            run(&mut m, state(BuddyState::Listening, None), 0.3, &mut now);
            run(&mut m, Some(OverlayCmd::MicLevel { level: 0.8 }), 0.6, &mut now);
        }
        "thinking" => run(&mut m, state(BuddyState::Thinking, None), 1.1, &mut now),
        "say" => {
            run(&mut m, state(BuddyState::Done, None), 1.0, &mut now);
            run(
                &mut m,
                Some(OverlayCmd::Say {
                    text: "Jev Lindqvist works in Product Design, in Stockholm.".into(),
                }),
                1.3,
                &mut now,
            );
        }
        "confirm" => {
            run(
                &mut m,
                Some(OverlayCmd::Point {
                    x: 150.0 * s,
                    y: 90.0 * s,
                }),
                1.2,
                &mut now,
            );
            run(
                &mut m,
                Some(OverlayCmd::Confirm {
                    id: "c1".into(),
                    summary: "Press Send in Mail".into(),
                    seconds: 8.0,
                    more: false,
                }),
                1.6,
                &mut now,
            );
        }
        "handover" => {
            run(
                &mut m,
                Some(OverlayCmd::Point {
                    x: 150.0 * s,
                    y: 90.0 * s,
                }),
                1.2,
                &mut now,
            );
            let ask = OverlayCmd::Confirm {
                id: "c1".into(),
                summary: LONG_Q.into(),
                seconds: 30.0,
                more: false,
            };
            run(&mut m, Some(ask), 1.6, &mut now);
        }
        _ => {
            run(&mut m, state(BuddyState::Working, None), 0.2, &mut now);
            run(
                &mut m,
                Some(OverlayCmd::Point {
                    x: 200.0 * s,
                    y: 110.0 * s,
                }),
                1.4,
                &mut now,
            );
            run(&mut m, state(BuddyState::Done, None), 1.2, &mut now);
        }
    }
    let sc = build_scene(&m, &g.text, Palette::new(dark), vec![(mon, s)], ptr, None);
    let px = g
        .offscreen(w, h, back, |g| g.scene(&sc, mon))
        .map_err(|e| e.to_string())?;
    write_png(out, w, h, &px, false)
}

/// The question that fits and the one that does not (the prototype's).
const SHORT_Q: &str = "Send this email to Anna Petrova?";
const LONG_Q: &str = "Reply to Grace Lin that Tuesday at 10:00 works, and ask her for the draft contract and the list of people who will join?";
const PILL_SCALES: [f64; 4] = [1.0, 1.25, 1.5, 2.0];

/// `heffy --companion-sheet DIR --pills`: the question pill as the overlay
/// draws it, for Settings > Appearance. One sheet per theme, scale and
/// font: the four text sizes in rows, the pill with a short question and
/// the pill that hands a long one to the panel in columns. Then whole
/// desktop scenes (1366 x 768 pt) with the plane asking, at 1x, 1.5x, 2x.
fn pills(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut g = Gfx::new().map_err(|e| e.to_string())?;
    let mut index = String::new();
    for (bg, back) in DESKS {
        let dark = bg == "dark";
        let pal = Palette::new(dark);
        for s in PILL_SCALES {
            for font in FontChoice::ALL {
                // Rows of 96 pt, a 210 pt caption column, two 640 pt columns.
                let (cap_w, col_w, row_h) = (210.0, 640.0, 96.0);
                let (w, h) = (
                    ((cap_w + 2.0 * col_w) * s).ceil() as u32,
                    ((row_h * 4.0 + 44.0) * s).ceil() as u32,
                );
                let mut frames = Vec::new();
                for (row, size) in TextSize::ALL.into_iter().enumerate() {
                    let look = Appearance { size, font };
                    for (col, q) in [SHORT_Q, LONG_Q].into_iter().enumerate() {
                        let m = asking(look, q, s);
                        frames.push((m, row, col));
                    }
                }
                let ink = pal.ink;
                let px = g
                    .offscreen(w, h, back, |g| {
                        g.caption(
                            &format!(
                                "{} at {}x, {bg}: the question fits / hands over to the panel",
                                font_name(font),
                                s
                            ),
                            Vec2::new(16.0 * s, 14.0 * s),
                            s,
                            ink,
                        );
                        for (m, row, col) in &frames {
                            let mon = Rect::new(0.0, 0.0, 1920.0 * s, 1080.0 * s);
                            let sc = build_scene(m, &g.text, pal, vec![(mon, s)], Vec2::new(5.0, 5.0), None);
                            let Some((pill, _, _)) = sc.confirm_px() else { continue };
                            let y = (44.0 + *row as f64 * row_h) * s;
                            let x = (cap_w + *col as f64 * col_w + 16.0) * s;
                            if *col == 0 {
                                g.caption(
                                    size_name(m.look.size),
                                    Vec2::new(16.0 * s, y + (row_h / 2.0 - 9.0) * s),
                                    s,
                                    ink,
                                );
                            }
                            let top = y + ((row_h * s) - pill.h) / 2.0;
                            g.scene(
                                &sc,
                                Rect::new(pill.x - x.round(), pill.y - top.round(), w as f64, h as f64),
                            );
                        }
                    })
                    .map_err(|e| e.to_string())?;
                let name = format!("pill_{}_{}_{}x.png", font.key(), bg, s);
                write_png(&dir.join(&name), w, h, &px, false)?;
                index.push_str(&format!("pills {} {bg} {s} {name}\n", font.key()));
            }
        }
    }
    // Whole desktops: the plane asking at the pointer with the pill in its
    // place, both forms, and listening.
    for (bg, back) in DESKS {
        for s in [1.0, 1.5, 2.0] {
            for (kind, look) in [
                ("fits", Appearance::default()),
                ("handover", Appearance::default()),
                (
                    "fits-xlarge-lexend",
                    Appearance {
                        size: TextSize::XLarge,
                        font: FontChoice::Lexend,
                    },
                ),
                ("listening", Appearance::default()),
                // The plane right where the pill's random spot fell: the pill
                // takes another random spot clear of it.
                ("clear-of-the-plane", Appearance::default()),
                (
                    "clear-of-the-plane-xlarge-lexend",
                    Appearance {
                        size: TextSize::XLarge,
                        font: FontChoice::Lexend,
                    },
                ),
            ] {
                let name = format!("desk_{kind}_{bg}_{s}x.png");
                desk(&mut g, kind, look, s, bg == "dark", back, &dir.join(&name))?;
                index.push_str(&format!("desk {kind} {bg} {s} {name}\n"));
            }
        }
    }
    std::fs::write(dir.join("index.txt"), index).map_err(|e| e.to_string())?;
    println!("wrote {}", dir.display());
    Ok(())
}

/// Desktop colours behind the pill sheets: the prototype's light desk and a dark one.
const DESKS: [(&str, Rgba); 2] = [
    (
        "light",
        Rgba {
            r: 0.898,
            g: 0.910,
            b: 0.933,
            a: 1.0,
        },
    ),
    (
        "dark",
        Rgba {
            r: 0.114,
            g: 0.125,
            b: 0.153,
            a: 1.0,
        },
    ),
];

fn font_name(f: FontChoice) -> &'static str {
    f.family().unwrap_or("Segoe UI Variable")
}

fn size_name(t: TextSize) -> &'static str {
    match t {
        TextSize::Small => "Small",
        TextSize::Default => "Default",
        TextSize::Large => "Large",
        TextSize::XLarge => "Extra large",
    }
}

/// A model with the pill up, settled, 24 of 30 seconds left, the companion
/// hidden (the pill sheets show the pill alone).
fn asking(look: Appearance, q: &str, s: f64) -> Model {
    let mut m = Model::new();
    let ptr = Vec2::new(5.0, 5.0);
    m.fixed_place = Some((0.5, 0.4));
    m.apply(OverlayCmd::Show { visible: false }, 0.0, ptr, s);
    m.apply(
        OverlayCmd::Appearance {
            text_size: look.size.key().into(),
            font: look.font.key().into(),
        },
        0.0,
        ptr,
        s,
    );
    m.apply(
        OverlayCmd::Confirm {
            id: "c1".into(),
            summary: q.into(),
            seconds: 30.0,
            more: false,
        },
        0.0,
        ptr,
        s,
    );
    m.advance(ptr, s, 5.5);
    m
}

/// A 1366 x 768 pt desktop: the plane asking with its tip at the pointer
/// over a Send button (or listening), the pill at its random place.
#[allow(clippy::too_many_arguments)]
/// What the plane says when Heffy cannot do what was asked, and after a
/// Dry-run: the words the controller sends (`controller::state`).
const SAID: [(&str, BuddyState, &str); 6] = [
    ("cant-think-port", BuddyState::Error, "Port taken by another program"),
    ("lost-brain", BuddyState::Error, "Lost the connection: ask again"),
    ("no-speech-model", BuddyState::Error, "No speech model yet"),
    ("dry-run-done", BuddyState::Done, "Dry run: nothing was clicked"),
    // The launch step (TASK-OPEN-APP): the name is cut at 40 characters.
    ("opened-app", BuddyState::Done, "Opened Microsoft Edge"),
    (
        "opened-long",
        BuddyState::Done,
        "Opened Microsoft Visual Studio Code Ins\u{2026}",
    ),
];

/// `--states`: whole desktops with each line of [`SAID`], light and dark,
/// at 1x, 1.5x and 2x.
fn states(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut g = Gfx::new().map_err(|e| e.to_string())?;
    let mut index = String::new();
    for (bg, back) in DESKS {
        for s in [1.0, 1.5, 2.0] {
            for (kind, _, _) in SAID {
                let name = format!("desk_{kind}_{bg}_{s}x.png");
                desk(
                    &mut g,
                    kind,
                    Appearance::default(),
                    s,
                    bg == "dark",
                    back,
                    &dir.join(&name),
                )?;
                index.push_str(&format!("desk {kind} {bg} {s} {name}\n"));
                // The longest line at the largest type, for the width.
                let big = Appearance {
                    size: TextSize::XLarge,
                    font: FontChoice::Lexend,
                };
                let name = format!("desk_{kind}_xlarge-lexend_{bg}_{s}x.png");
                desk(&mut g, kind, big, s, bg == "dark", back, &dir.join(&name))?;
            }
        }
    }
    std::fs::write(dir.join("index.txt"), index).map_err(|e| e.to_string())?;
    println!("wrote {}", dir.display());
    Ok(())
}

fn desk(g: &mut Gfx, kind: &str, look: Appearance, s: f64, dark: bool, back: Rgba, out: &Path) -> Result<(), String> {
    let (w, h) = ((1366.0 * s).round() as u32, (768.0 * s).round() as u32);
    let mon = Rect::new(0.0, 0.0, w as f64, h as f64);
    let ptr = Vec2::new(430.0 * s, 440.0 * s);
    let mut m = Model::new();
    let work = Rect::new(mon.x, mon.y, mon.w, mon.h - 40.0 * s);
    m.set_home(home_tip(work, m.tip_extent(s), s), s);
    m.fixed_place = Some((0.42, 0.63));
    let mut now = 100.0;
    let run = |m: &mut Model, cmd: Option<OverlayCmd>, secs: f64, now: &mut f64| {
        if let Some(cmd) = cmd {
            m.apply(cmd, *now, ptr, s);
        }
        let end = *now + secs;
        while *now < end {
            *now += 1.0 / 60.0;
            m.advance(ptr, s, *now);
        }
    };
    run(&mut m, Some(OverlayCmd::Show { visible: true }), 0.5, &mut now);
    let set = OverlayCmd::Appearance {
        text_size: look.size.key().into(),
        font: look.font.key().into(),
    };
    run(&mut m, Some(set), 0.1, &mut now);
    if let Some((_, state, text)) = SAID.iter().find(|(k, _, _)| *k == kind) {
        run(
            &mut m,
            Some(OverlayCmd::State {
                state: *state,
                text: Some((*text).into()),
            }),
            0.9,
            &mut now,
        );
    } else if kind == "listening" {
        run(
            &mut m,
            Some(OverlayCmd::State {
                state: BuddyState::Listening,
                text: None,
            }),
            0.3,
            &mut now,
        );
        run(&mut m, Some(OverlayCmd::MicLevel { level: 0.7 }), 0.4, &mut now);
        run(
            &mut m,
            Some(OverlayCmd::Transcript {
                text: "forward the March invoice to Anna".into(),
            }),
            0.4,
            &mut now,
        );
    } else {
        // On the Send button; for "clear-of-the-plane", on the pill's spot.
        let (x, y) = if kind.starts_with("clear") {
            (560.0, 500.0)
        } else {
            (400.0, 420.0)
        };
        run(&mut m, Some(OverlayCmd::Point { x: x * s, y: y * s }), 1.4, &mut now);
        let q = if kind == "handover" { LONG_Q } else { SHORT_Q };
        run(
            &mut m,
            Some(OverlayCmd::Confirm {
                id: "c1".into(),
                summary: q.into(),
                seconds: 30.0,
                more: false,
            }),
            6.0,
            &mut now,
        );
    }
    let sc = build_scene(&m, &g.text, Palette::new(dark), vec![(mon, s)], ptr, None);
    let px = g
        .offscreen(w, h, back, |g| g.scene(&sc, mon))
        .map_err(|e| e.to_string())?;
    write_png(out, w, h, &px, false)
}

#[cfg(test)]
#[test]
fn the_corner_sheet_renders_offscreen() {
    let dir = crate::settings::temp_dir("companion-corner-sheet");
    let path = dir.join("companion-home.png");
    let mut gfx = Gfx::new().unwrap();
    desk(
        &mut gfx,
        "listening",
        Appearance::default(),
        1.0,
        false,
        DESKS[0].1,
        &path,
    )
    .unwrap();
    let png = std::fs::read(&path).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&png[16..20], &1366_u32.to_be_bytes());
    assert_eq!(&png[20..24], &768_u32.to_be_bytes());
    println!("{}", path.display());
}

/// PNG with stored (uncompressed) deflate blocks: tiny and dependency-free.
/// `bgra` is straight (not premultiplied) BGRA.
pub fn write_png(path: &Path, w: u32, h: u32, bgra: &[u8], alpha: bool) -> Result<(), String> {
    let ch = if alpha { 4 } else { 3 };
    let mut raw = Vec::with_capacity((w as usize * ch + 1) * h as usize);
    for y in 0..h as usize {
        raw.push(0);
        for x in 0..w as usize {
            let i = (y * w as usize + x) * 4;
            raw.extend_from_slice(&[bgra[i + 2], bgra[i + 1], bgra[i]]);
            if alpha {
                raw.push(bgra[i + 3]);
            }
        }
    }
    let mut z = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, c) in chunks.iter().enumerate() {
        z.push(u8::from(i + 1 == chunks.len()));
        let n = c.len() as u16;
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&(!n).to_le_bytes());
        z.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, if alpha { 6 } else { 2 }, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &z);
    chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, png).map_err(|e| format!("{}: {e}", path.display()))
}

fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    png.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = png.len();
    png.extend_from_slice(kind);
    png.extend_from_slice(data);
    let crc = crc32(&png[start..]);
    png.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(d: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in d {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}
