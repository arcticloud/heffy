//! Tray icon, the panel and its pages (WebView2), and global shortcuts.
//! Work package E. The page sources live in `windows-app/ui/` (one
//! `index.html` template, `style.css`, `app.js`, inlined at build time).
//!
//! The shell opens and closes its own windows (Open*, HidePanel, Ask and
//! InsertAnswer hide the panel, CopyAnswer copies `view.answer`) and then
//! forwards every [`UiAction`] to the controller, which keeps the state and
//! answers with [`AppView`] snapshots through [`Shell::render`].
#![allow(dead_code)]

pub mod geom;
pub mod icon;
pub mod lang;
pub mod page;
pub mod shield;

#[cfg(windows)]
pub(crate) mod clicks;
#[cfg(windows)]
mod demo;
#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use demo::demo;
#[cfg(windows)]
pub use win::{Shell, fatal};

#[cfg(not(windows))]
mod other {
    use crate::contracts::{AppView, Shortcut, UiAction, Waker};
    use std::sync::Arc;
    use std::sync::mpsc::Sender;

    /// The desktop shell exists on Windows only; this keeps the crate
    /// building (and its pure parts tested) elsewhere.
    pub struct Shell;

    struct NoWaker;
    impl Waker for NoWaker {
        fn wake(&self) {}
    }

    impl Shell {
        pub fn new(_actions: Sender<UiAction>) -> Result<Shell, String> {
            Err("the Heffy app runs on Windows".into())
        }
        pub fn waker(&self) -> Arc<dyn Waker> {
            Arc::new(NoWaker)
        }
        pub fn run(&mut self, _tick: impl FnMut(&mut Shell)) -> Result<(), String> {
            Err("the Heffy app runs on Windows".into())
        }
        pub fn render(&mut self, _view: &AppView) {}
        pub fn show_panel(&mut self) {}
        pub fn hide_panel(&mut self) {}
        pub fn show_settings(&mut self) {}
        pub fn show_history(&mut self) {}
        pub fn show_onboarding(&mut self) {}
        pub fn set_shortcuts(&mut self, _talk: Shortcut, _open: Shortcut) -> Result<(), String> {
            Ok(())
        }
        pub fn notify(&mut self, _title: &str, _body: &str) {}
        pub fn quit(&mut self) {}
    }

    pub fn demo() -> Result<(), String> {
        Err("--ui-demo runs on Windows".into())
    }

    pub fn fatal(message: &str) {
        eprintln!("heffy: {message}");
    }
}

#[cfg(not(windows))]
#[cfg_attr(not(windows), allow(unused_imports))]
pub use other::{Shell, demo, fatal};
