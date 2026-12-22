//! `heffy --ui-demo`: the panel with a canned AppView and no brain.
//! Logs every UiAction to the console it was started from, changes the view
//! every 2 s (a task working, waiting for you, listening, the brain failing,
//! an answer), and quits by itself after 60 s.
//!
//! For screenshots and tests:
//! - `HEFFY_UI_DEMO_OPEN` = `panel` (default), `settings`, `settings:keys`,
//!   `history`, `onboarding:voice`... (comma-separated for several);
//! - `HEFFY_UI_DEMO_PHASE` = 0..5 holds one view instead of cycling;
//! - `HEFFY_UI_DEMO_SECONDS` = how long it runs (default 60).
//!
//! `--ui-demo --visible-to-capture` turns on "Let the model see Heffy" in
//! the canned settings, so screenshots and recordings see the windows.

use super::Shell;
use super::page::PageKind;
use crate::contracts::*;
use std::io::Write;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

#[allow(clippy::too_many_arguments)]
fn item(
    id: &str,
    title: &str,
    status: &str,
    mode: &str,
    ago: f64,
    seconds: f64,
    steps: &[&str],
    answer: Option<&str>,
) -> HistoryItem {
    HistoryItem {
        id: id.into(),
        title: title.into(),
        status: status.into(),
        mode: mode.into(),
        started_at: now() - ago,
        seconds,
        steps: steps.iter().map(|s| s.to_string()).collect(),
        answer: answer.map(str::to_string),
        origin: None,
        local: None,
        how: None,
    }
}

pub fn base_view() -> AppView {
    let settings = Settings {
        mode: "background".into(),
        drive_consent: true,
        onboarded: true,
        disclosure_accepted: true,
        wake_on: true,
        ..Settings::default()
    };
    let keys = KEY_ENVS
        .iter()
        .map(|e| KeyStatus {
            env: e.to_string(),
            set: matches!(*e, "OPENROUTER_API_KEY" | "OPENAI_API_KEY"),
        })
        .collect();
    AppView {
        brain: BrainView {
            state: BrainState::Ready,
            detail: None,
        },
        brain_unverified: false,
        cant_think: None,
        dry_run: None,
        opened: None,
        settings_ask: None,
        buddy: BuddyState::Working,
        label: "Working".into(),
        listening: false,
        mic_level: 0.0,
        live_on: false,
        live_notice: None,
        mode: "background".into(),
        task: Some(TaskView {
            id: "t-now".into(),
            title: "Search the team directory for Jev".into(),
            status: "working".into(),
            step: Some("Heard \u{201C}search for Jev\u{201D}".into()),
            started_at: now() - 3.0,
        }),
        confirm: None,
        background_hint: None,
        answer: None,
        answer_local: false,
        transcript: None,
        recent: vec![
            item(
                "t1",
                "Rename the March invoices to the new pattern",
                "done",
                "background",
                540.0,
                38.2,
                &[
                    "Opened File Explorer",
                    "Selected 14 files in Invoices",
                    "Renamed 14 files",
                    "Checked the names",
                ],
                None,
            ),
            item(
                "t2",
                "What does this error in the terminal mean?",
                "done",
                "guide",
                2400.0,
                4.1,
                &["Read the terminal", "Pointed at line 42"],
                Some(
                    "The build cannot find OpenSSL. Install it with winget install ShiningLight.OpenSSL, then open a new terminal.",
                ),
            ),
            item(
                "t3",
                "Send the weekly report to Dana",
                "failed",
                "drive",
                7600.0,
                12.9,
                &[
                    "Opened Outlook",
                    "Started a new message",
                    "Stopped: you said no to Send",
                ],
                None,
            ),
            item(
                "t4",
                "Turn on dark mode in Notepad",
                "done",
                "background",
                90_000.0,
                6.4,
                &["Opened Notepad settings", "Chose Dark"],
                None,
            ),
            item(
                "t5",
                "Find the cheapest flight to Lisbon next Friday",
                "done",
                "dry-run",
                95_000.0,
                52.0,
                &[
                    "Opened the browser",
                    "Searched flights",
                    "Compared 6 results",
                    "Would click the cheapest",
                ],
                Some("TAP at 07:05 for 142 EUR is the cheapest direct flight."),
            ),
            item(
                "t6",
                "Mute the Slack channel #random",
                "stopped",
                "background",
                400_000.0,
                3.3,
                &["Opened Slack", "Stopped: Esc twice"],
                None,
            ),
        ],
        keys,
        speech_models: crate::controller::speech::CATALOG
            .iter()
            .map(|m| SpeechModelView {
                spec: m.spec.into(),
                name: m.name.into(),
                note: m.note.into(),
                languages: m.languages.into(),
                speed: m.speed.into(),
                best_for: m.best_for.iter().map(|c| c.to_string()).collect(),
                installed: m.spec == "parakeet:v3",
                size_mb: Some(m.size_mb),
                progress: (m.spec == "whisper:small").then_some(0.42),
                error: (m.spec == "whisper:turbo")
                    .then(|| "Download failed (ConnectError). Check your connection and try again.".into()),
                ..SpeechModelView::default()
            })
            .collect(),
        wake_test: WakeTestView::default(),
        wake: WakeView {
            listening: true,
            heard: false,
            talk_open: false,
            talk_left_s: 0,
            heard_as: vec!["HEH-fee".into(), "\u{0445}\u{0435}\u{0444}\u{0444}\u{0438}".into()],
            error: None,
            off: None,
            paused: false,
            audio_to: String::new(),
            cloud: false,
            local_offer: None,
            model: SpeechModelView {
                spec: WAKE_MODEL.into(),
                name: "Wake word".into(),
                note: "Hears the name on this computer. English and Russian.".into(),
                installed: true,
                size_mb: Some(crate::controller::speech::WAKE_SIZE_MB),
                ..SpeechModelView::default()
            },
            armed: true,
        },
        speech_problem: None,
        stt_check: None,
        speech_by_model: false,
        microphones: vec![
            ("{0.0.1.00000000}.{a1}".into(), "Microphone (Realtek(R) Audio)".into()),
            ("{0.0.1.00000000}.{b2}".into(), "Shure MV7".into()),
        ],
        connect: Default::default(),
        on_this_pc: Default::default(),
        settings,
        notices: Vec::new(),
        update: UpdateView::default(),
        diag: Default::default(),
        version: "0.2.0".into(),
    }
}

/// The view at one step of the cycle.
pub fn phase_view(base: &AppView, phase: usize, started: f64) -> AppView {
    let mut v = base.clone();
    let set_task = |v: &mut AppView, step: &str, status: &str| {
        if let Some(t) = v.task.as_mut() {
            t.step = Some(step.into());
            t.status = status.into();
            t.started_at = started;
        }
    };
    match phase % 6 {
        0 => set_task(&mut v, "Heard \u{201C}search for Jev\u{201D}", "working"),
        1 => set_task(&mut v, "Click the search field", "working"),
        2 => {
            set_task(&mut v, "Press Search", "waiting");
            v.buddy = BuddyState::Waiting;
            v.label = "Waiting for you".into();
            v.confirm = Some(ConfirmView {
                id: "c-demo".into(),
                summary: "Send the email to Dana Whitfield with the weekly report attached".into(),
                seconds_left: 30.0,
                voice: false,
                detail: None,
            });
        }
        3 => {
            v.task = None;
            v.buddy = BuddyState::Listening;
            v.label = "Listening".into();
            v.listening = true;
            v.mic_level = 0.55;
            v.transcript = Some("open the march invoices folder".into());
        }
        4 => {
            v.task = None;
            v.buddy = BuddyState::Error;
            v.label = String::new();
            v.brain = BrainView {
                state: BrainState::Failed,
                detail: Some(
                    "Heffy stopped: another program uses port 8765. Close it, or change the address in Settings."
                        .into(),
                ),
            };
        }
        _ => {
            v.task = None;
            v.buddy = BuddyState::Done;
            v.label = "Done".into();
            v.answer = Some(
                "Found one result: Jev Lindqvist, Product Design, Stockholm office. Their extension is 4417.".into(),
            );
        }
    }
    v
}

fn attach_console() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(pid: u32) -> i32;
    }
    unsafe {
        AttachConsole(u32::MAX); // ATTACH_PARENT_PROCESS
    }
}

fn log(line: &str) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// Plays a received action back into the demo view, like a controller would.
fn apply(v: &mut AppView, a: &UiAction) {
    match a {
        UiAction::SetMode { mode } => {
            v.mode = mode.clone();
            v.settings.mode = mode.clone();
        }
        UiAction::SaveSettings { settings } => {
            v.mode = settings.mode.clone();
            v.settings = settings.clone();
        }
        UiAction::Live { on } => v.live_on = *on,
        UiAction::SaveKey { env, .. } => v.keys.iter_mut().filter(|k| &k.env == env).for_each(|k| k.set = true),
        UiAction::DeleteKey { env } => v.keys.iter_mut().filter(|k| &k.env == env).for_each(|k| k.set = false),
        UiAction::RetryBrain => {
            v.brain = BrainView {
                state: BrainState::Starting,
                detail: Some("Starting the brain".into()),
            }
        }
        UiAction::InstallSpeechModel { spec } => {
            v.speech_models
                .iter_mut()
                .filter(|m| &m.spec == spec)
                .for_each(|m| m.progress = Some(0.0));
        }
        UiAction::RemoveSpeechModel { spec } => {
            v.speech_models.iter_mut().filter(|m| &m.spec == spec).for_each(|m| {
                m.installed = false;
                m.progress = None;
            });
        }
        UiAction::CancelSpeechModel => v.speech_models.iter_mut().for_each(|m| m.progress = None),
        UiAction::AcceptDisclosure => v.settings.disclosure_accepted = true,
        UiAction::FinishOnboarding => v.settings.onboarded = true,
        _ => {}
    }
}

pub fn demo() -> Result<(), String> {
    attach_console();
    let seconds: u64 = std::env::var("HEFFY_UI_DEMO_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let fixed: Option<usize> = std::env::var("HEFFY_UI_DEMO_PHASE").ok().and_then(|s| s.parse().ok());
    let open = std::env::var("HEFFY_UI_DEMO_OPEN").unwrap_or_else(|_| "panel".into());

    let (tx, rx) = mpsc::channel::<UiAction>();
    let mut shell = Shell::new(tx)?;
    let mut base = base_view();
    base.settings.see_heffy = std::env::args().any(|a| a == "--visible-to-capture");
    let (talk, note) = crate::hotkeys::platform_default_talk();
    base.settings.talk_shortcut = talk;
    if let Some(n) = note {
        base.notices.push(n);
    }
    if let Err(e) = shell.set_shortcuts(talk, base.settings.open_shortcut) {
        log(&format!("shortcuts: {e}"));
    }
    log(&format!(
        "heffy --ui-demo: {seconds} s, open {open}, phase {}",
        fixed.map(|p| p.to_string()).unwrap_or("cycling".into())
    ));

    let start = Instant::now();
    let task_started = now() - 3.0;
    let mut phase = fixed.unwrap_or(0);
    let mut last_phase_at = Instant::now();
    shell.render(&phase_view(&base, phase, task_started));
    for target in open.split(',') {
        let (page, nav) = target
            .split_once(':')
            .map(|(a, b)| (a, Some(b)))
            .unwrap_or((target, None));
        let kind = match page.trim() {
            "settings" => PageKind::Settings,
            "history" => PageKind::History,
            "onboarding" => PageKind::Onboarding,
            _ => PageKind::Panel,
        };
        shell.show_page(kind, nav);
    }

    let deadline = Duration::from_secs(seconds);
    shell.run(move |shell| {
        let mut changed = false;
        while let Ok(a) = rx.try_recv() {
            log(&format!("action: {}", serde_json::to_string(&a).unwrap_or_default()));
            apply(&mut base, &a);
            match &a {
                UiAction::Quit { .. } => shell.quit(),
                UiAction::SaveSettings { settings } => {
                    if let Err(e) = shell.set_shortcuts(settings.talk_shortcut, settings.open_shortcut) {
                        log(&format!("shortcuts: {e}"));
                    }
                }
                UiAction::DismissAnswer | UiAction::Stop => {
                    // Hold the calm view for a moment.
                    last_phase_at = Instant::now();
                }
                _ => {}
            }
            changed = true;
        }
        // Downloads in progress creep forward (held still for screenshots).
        for m in base.speech_models.iter_mut().filter(|_| fixed.is_none()) {
            if let Some(p) = m.progress {
                let p = p + 0.02;
                if p >= 1.0 {
                    m.progress = None;
                    m.installed = true;
                } else {
                    m.progress = Some(p);
                }
                changed = true;
            }
        }
        if fixed.is_none() && last_phase_at.elapsed() >= Duration::from_secs(2) {
            phase += 1;
            last_phase_at = Instant::now();
            changed = true;
        }
        let mut v = phase_view(&base, phase, task_started);
        if v.listening {
            let t = start.elapsed().as_secs_f32();
            v.mic_level = 0.35 + 0.3 * (t * 7.0).sin().abs();
            changed = true;
        }
        if changed {
            shell.render(&v);
        }
        if start.elapsed() >= deadline {
            log("heffy --ui-demo: time is up");
            shell.quit();
        }
    })
}
