//! Global shortcuts. Work package E.
//!
//! - The talk key is held, so it needs its press *and* its release: a
//!   `WH_KEYBOARD_LL` hook on a thread of its own ([`TalkHook`]) watches for
//!   the configured combination, swallows only that combination, ignores
//!   injected input (`LLKHF_INJECTED`) and posts `UiAction::TalkDown` /
//!   `TalkUp` to a channel. The hook procedure does no work beyond the
//!   [`TalkMachine`] step and a channel send.
//! - The open-panel shortcut is watched by the same hook, so a key the
//!   agent presses with `SendInput` (Drive mode) can never open Heffy's
//!   own windows. `RegisterHotKey` fires for injected keys too. Whether
//!   another program holds the combination is still checked with a
//!   register-and-release probe ([`held_elsewhere`]).
//!
//! The pure part (names, parsing, the hook's state machine, the IME default,
//! reserved Windows shortcuts) builds and is tested on every platform.
#![allow(dead_code)]

use crate::contracts::Shortcut;

pub const VK_SHIFT: u32 = 0x10;
pub const VK_CONTROL: u32 = 0x11;
pub const VK_MENU: u32 = 0x12;
pub const VK_SPACE: u32 = 0x20;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_LWIN: u32 = 0x5B;
pub const VK_RWIN: u32 = 0x5C;
pub const VK_LSHIFT: u32 = 0xA0;
pub const VK_RSHIFT: u32 = 0xA1;
pub const VK_LCONTROL: u32 = 0xA2;
pub const VK_RCONTROL: u32 = 0xA3;
pub const VK_LMENU: u32 = 0xA4;
pub const VK_RMENU: u32 = 0xA5;
/// An unassigned key code. Tapped (injected, so our own hook ignores it)
/// before Alt or Win comes up after a swallowed combination, so Windows does
/// not open an app's menu bar or the Start menu for a "lone" Alt or Win.
pub const VK_MASK: u32 = 0xE8;

// ---------------------------------------------------------------------------
// Names

/// The key's name as Windows writes it in menus (`Space`, `F5`, `A`, `;`).
pub fn key_name(vk: u32) -> Option<String> {
    let s = match vk {
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        0x13 => "Pause",
        0x14 => "Caps Lock",
        0x1B => "Esc",
        0x20 => "Space",
        0x21 => "Page Up",
        0x22 => "Page Down",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2C => "Print Screen",
        0x2D => "Insert",
        0x2E => "Delete",
        0x30..=0x39 | 0x41..=0x5A => return char::from_u32(vk).map(|c| c.to_string()),
        0x60..=0x69 => return Some(format!("Num {}", vk - 0x60)),
        0x6A => "Num *",
        0x6B => "Num +",
        0x6D => "Num -",
        0x6E => "Num .",
        0x6F => "Num /",
        0x70..=0x87 => return Some(format!("F{}", vk - 0x6F)),
        0x91 => "Scroll Lock",
        0xBA => ";",
        0xBB => "=",
        0xBC => ",",
        0xBD => "-",
        0xBE => ".",
        0xBF => "/",
        0xC0 => "`",
        0xDB => "[",
        0xDC => "\\",
        0xDD => "]",
        0xDE => "'",
        _ => return None,
    };
    Some(s.to_string())
}

/// `Ctrl+Shift+Space`. Modifiers in the order Windows uses (`Win+Shift+S`,
/// `Ctrl+Alt+Del`, `Ctrl+Shift+Esc`).
pub fn format(s: &Shortcut) -> String {
    let mut parts: Vec<String> = Vec::new();
    if s.win {
        parts.push("Win".into());
    }
    if s.ctrl {
        parts.push("Ctrl".into());
    }
    if s.alt {
        parts.push("Alt".into());
    }
    if s.shift {
        parts.push("Shift".into());
    }
    parts.push(key_name(s.vk).unwrap_or_else(|| format!("Key {:#04X}", s.vk)));
    parts.join("+")
}

/// The inverse of [`format`], forgiving about case, spaces and synonyms
/// (`control`, `ctl`, `windows`, `option`, `return`, `escape`, `del`).
pub fn parse(text: &str) -> Option<Shortcut> {
    let mut s = Shortcut {
        ctrl: false,
        shift: false,
        alt: false,
        win: false,
        vk: 0,
    };
    // `Ctrl++` and `Num +` keep their plus: split on '+' that follows a name.
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in t.chars() {
        if ch == '+' && !cur.trim().is_empty() && !cur.trim().eq_ignore_ascii_case("num") {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    parts.push(cur);
    let (key, mods) = parts.split_last()?;
    for m in mods {
        match m.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "ctl" | "strg" => s.ctrl = true,
            "shift" => s.shift = true,
            "alt" | "option" | "opt" => s.alt = true,
            "win" | "windows" | "super" | "meta" | "cmd" => s.win = true,
            _ => return None,
        }
    }
    let key = key.trim();
    let lower = key.to_ascii_lowercase();
    let synonym = match lower.as_str() {
        "return" => Some(0x0D),
        "escape" => Some(0x1B),
        "del" => Some(0x2E),
        "ins" => Some(0x2D),
        "pgup" => Some(0x21),
        "pgdn" => Some(0x22),
        "spacebar" => Some(0x20),
        "prtsc" => Some(0x2C),
        _ => None,
    };
    s.vk = match synonym {
        Some(vk) => vk,
        None => (0x01..=0xFEu32).find(|&vk| key_name(vk).is_some_and(|n| n.eq_ignore_ascii_case(key)))?,
    };
    if is_modifier(s.vk) {
        return None;
    }
    Some(s)
}

pub fn is_modifier(vk: u32) -> bool {
    matches!(
        vk,
        VK_SHIFT
            | VK_CONTROL
            | VK_MENU
            | VK_LWIN
            | VK_RWIN
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_LMENU
            | VK_RMENU
    )
}

// ---------------------------------------------------------------------------
// Rules

/// What Windows (or every keyboard) already does with a combination, when it
/// cannot be a Heffy shortcut. `None` when it is free to use.
pub fn reserved(s: &Shortcut) -> Option<&'static str> {
    let none = !s.ctrl && !s.shift && !s.alt && !s.win;
    let only = |c: bool, sh: bool, a: bool, w: bool| s.ctrl == c && s.shift == sh && s.alt == a && s.win == w;
    if s.vk == VK_ESCAPE {
        return Some("Esc stops Heffy and closes things");
    }
    let fkey = (0x70..=0x87).contains(&s.vk);
    // A bare key, or Shift and a key, fires while typing. Bare F13-F24 are
    // free (macro keys); Shift with an F key is fine.
    if none && !(0x7C..=0x87).contains(&s.vk) || only(false, true, false, false) && !fkey {
        return Some("it is a key you type with");
    }
    if s.alt && !s.ctrl && !s.win && (s.vk == 0x09 || s.vk == 0x73 || s.vk == VK_ESCAPE) {
        return Some("Windows switches and closes windows with it");
    }
    if only(false, false, true, false) && s.vk == VK_SPACE {
        return Some("Windows opens the window menu with it");
    }
    if s.ctrl && s.alt && !s.win && s.vk == 0x2E {
        return Some("it is Windows Security");
    }
    if only(true, true, false, false) && s.vk == VK_ESCAPE {
        return Some("it opens Task Manager");
    }
    if only(true, false, false, false) && matches!(s.vk, 0x41 | 0x43 | 0x56 | 0x58 | 0x5A | 0x59 | 0x53) {
        return Some("it is select all, copy, paste, cut, undo, redo or save");
    }
    if s.win {
        // Win+letter and Win+Space are taken by Windows almost without exception.
        if !s.ctrl && !s.alt && (0x41..=0x5A).contains(&s.vk) || only(false, false, false, true) && s.vk == VK_SPACE {
            return Some("Windows uses Win with that key");
        }
        if only(false, false, false, true) && (0x30..=0x39).contains(&s.vk) {
            return Some("Windows opens taskbar apps with it");
        }
        if only(false, true, false, true) && s.vk == 0x53 {
            return Some("it is the Snipping Tool");
        }
    }
    None
}

/// The two Heffy shortcuts must differ, and each must be usable.
pub fn check_pair(talk: &Shortcut, open: &Shortcut) -> Result<(), String> {
    if let Some(why) = reserved(talk) {
        return Err(format!("{} can't be the talk shortcut: {why}.", format(talk)));
    }
    if let Some(why) = reserved(open) {
        return Err(format!("{} can't open Heffy: {why}.", format(open)));
    }
    if talk == open {
        return Err(format!(
            "{} is set for both talking and opening Heffy. Each one needs its own keys.",
            format(talk)
        ));
    }
    Ok(())
}

/// Chinese, Japanese and Korean input methods switch with Ctrl+Space.
pub fn is_cjk_langid(langid: u16) -> bool {
    matches!(langid & 0x3FF, 0x04 | 0x11 | 0x12)
}

/// The talk default for this PC: Ctrl+Space, or Ctrl+Shift+Space with a
/// notice when a Chinese, Japanese or Korean keyboard is installed.
pub fn default_talk_for(langids: &[u16]) -> (Shortcut, Option<String>) {
    if langids.iter().any(|&l| is_cjk_langid(l)) {
        (Shortcut::CTRL_SHIFT_SPACE, Some(ime_notice()))
    } else {
        (Shortcut::CTRL_SPACE, None)
    }
}

pub fn ime_notice() -> String {
    "Hold Ctrl+Shift+Space to talk. Ctrl+Space switches the input method on this PC, so Heffy leaves it alone. Change it in Settings > Shortcuts.".into()
}

// ---------------------------------------------------------------------------
// The talk hook's state machine (pure: the hook procedure feeds it)

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
}

impl Mods {
    /// Held in both readings.
    pub fn both(self, o: Mods) -> Mods {
        Mods {
            ctrl: self.ctrl && o.ctrl,
            shift: self.shift && o.shift,
            alt: self.alt && o.alt,
            win: self.win && o.win,
        }
    }
}

/// The modifier keys a person holds, from the hook's own events with every
/// injected one left out (S14e). `GetAsyncKeyState` also reports a key the
/// agent holds with `SendInput` (`hold control`), which would make the
/// person's Space alone open the microphone or the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeldMods(u8);

impl HeldMods {
    fn bit(vk: u32) -> u8 {
        match vk {
            VK_LCONTROL | VK_CONTROL => 1,
            VK_RCONTROL => 2,
            VK_LSHIFT | VK_SHIFT => 4,
            VK_RSHIFT => 8,
            VK_LMENU | VK_MENU => 16,
            VK_RMENU => 32,
            VK_LWIN => 64,
            VK_RWIN => 128,
            _ => 0,
        }
    }

    pub fn on_key(&mut self, vk: u32, down: bool, injected: bool) {
        if injected {
            return;
        }
        let b = Self::bit(vk);
        if down { self.0 |= b } else { self.0 &= !b }
    }

    pub fn mods(self) -> Mods {
        Mods {
            ctrl: self.0 & 3 != 0,
            shift: self.0 & 12 != 0,
            alt: self.0 & 48 != 0,
            win: self.0 & 192 != 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TalkEdge {
    Down,
    Up,
}

/// What the hook does with one key event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    /// Return 1 instead of calling the next hook.
    pub swallow: bool,
    pub emit: Option<TalkEdge>,
    /// Tap [`VK_MASK`] first: Alt or Win is coming up after a swallowed key.
    pub mask: bool,
    /// The open-panel shortcut was pressed (by a person).
    pub open: bool,
}

#[derive(Debug, Default)]
pub struct TalkMachine {
    pub combo: Option<Shortcut>,
    /// The open-panel shortcut.
    pub open: Option<Shortcut>,
    pub paused: bool,
    /// The open shortcut's key press was swallowed; its repeats and
    /// release are too.
    open_held: bool,
    /// The talk is on (TalkDown sent, TalkUp not yet).
    active: bool,
    /// The main key's press was swallowed; its release must be too.
    key_held: bool,
    /// Alt or Win was part of a swallowed press and has not come up yet.
    mask_pending: bool,
}

impl TalkMachine {
    pub fn active(&self) -> bool {
        self.active
    }

    /// Ends a talk in progress (combo changed, paused, hook stopping).
    pub fn reset(&mut self) -> Option<TalkEdge> {
        self.key_held = false;
        self.open_held = false;
        self.mask_pending = false;
        if std::mem::take(&mut self.active) {
            Some(TalkEdge::Up)
        } else {
            None
        }
    }

    /// One keyboard event. `mods` is the modifier state before this event
    /// (what GetAsyncKeyState says inside the hook).
    pub fn on_key(&mut self, vk: u32, down: bool, injected: bool, mods: Mods) -> Verdict {
        let mut v = Verdict::default();
        if injected || self.paused {
            return v;
        }
        let exact =
            |c: &Shortcut| mods.ctrl == c.ctrl && mods.shift == c.shift && mods.alt == c.alt && mods.win == c.win;
        if let Some(o) = self.open
            && vk == o.vk
        {
            if down && self.open_held {
                v.swallow = true;
                return v;
            }
            if down && !self.key_held && exact(&o) {
                v.swallow = true;
                v.open = true;
                self.open_held = true;
                self.mask_pending |= o.alt || o.win;
                return v;
            }
            if !down && self.open_held {
                self.open_held = false;
                v.swallow = true;
                return v;
            }
        }
        let c = self.combo;
        if let Some(c) = c
            && vk == c.vk
        {
            if down {
                if self.key_held {
                    // Auto-repeat of a swallowed press: never starts a talk.
                    v.swallow = true;
                } else if exact(&c) {
                    v.swallow = true;
                    self.key_held = true;
                    self.mask_pending = c.alt || c.win;
                    self.active = true;
                    v.emit = Some(TalkEdge::Down);
                }
            } else if self.key_held {
                self.key_held = false;
                v.swallow = true;
                if self.active {
                    self.active = false;
                    v.emit = Some(TalkEdge::Up);
                }
            }
            return v;
        }
        if is_modifier(vk) && !down {
            // Letting go of any key of the combination ends the talk; the
            // modifier's release itself always passes (its press did).
            let part = c.is_some_and(|c| match vk {
                VK_CONTROL | VK_LCONTROL | VK_RCONTROL => c.ctrl,
                VK_SHIFT | VK_LSHIFT | VK_RSHIFT => c.shift,
                VK_MENU | VK_LMENU | VK_RMENU => c.alt,
                VK_LWIN | VK_RWIN => c.win,
                _ => false,
            });
            let alt_or_win = matches!(vk, VK_MENU | VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN);
            if alt_or_win && self.mask_pending {
                self.mask_pending = false;
                v.mask = true;
            }
            if part && self.active {
                self.active = false;
                v.emit = Some(TalkEdge::Up);
            }
        }
        v
    }
}

/// Packs a shortcut for an atomic (bit 8.. flags, low byte vk); 0 = none.
pub fn pack(s: Option<Shortcut>) -> u32 {
    match s {
        None => 0,
        Some(s) => {
            (s.vk & 0xFF)
                | (s.ctrl as u32) << 8
                | (s.shift as u32) << 9
                | (s.alt as u32) << 10
                | (s.win as u32) << 11
                | 1 << 12
        }
    }
}

pub fn unpack(v: u32) -> Option<Shortcut> {
    if v & (1 << 12) == 0 {
        return None;
    }
    Some(Shortcut {
        vk: v & 0xFF,
        ctrl: v & (1 << 8) != 0,
        shift: v & (1 << 9) != 0,
        alt: v & (1 << 10) != 0,
        win: v & (1 << 11) != 0,
    })
}

// ---------------------------------------------------------------------------
// Windows

#[cfg(windows)]
pub use imp::*;

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::contracts::UiAction;
    use std::cell::RefCell;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
    use std::sync::mpsc::Sender;
    use windows::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetKeyboardLayoutList, HKL, HOT_KEY_MODIFIERS, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, SendInput,
        UnregisterHotKey, VIRTUAL_KEY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, PostMessageW, PostThreadMessageW,
        SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN,
        WM_SYSKEYUP,
    };

    /// Our own injected mask taps carry this in dwExtraInfo.
    const MASK_TAG: usize = 0x4646_4D4B; // "FFMK"

    /// The shell's message window and the message that wakes it.
    static WAKE_HWND: AtomicIsize = AtomicIsize::new(0);
    static WAKE_MSG: AtomicU32 = AtomicU32::new(0);
    static COMBO: AtomicU32 = AtomicU32::new(0);
    static OPEN: AtomicU32 = AtomicU32::new(0);
    /// Posted to the shell's message window when the open shortcut is pressed.
    static OPEN_MSG: AtomicU32 = AtomicU32::new(0);
    static PAUSED: AtomicBool = AtomicBool::new(false);
    static TX: Mutex<Option<Sender<UiAction>>> = Mutex::new(None);

    thread_local! {
        static MACHINE: RefCell<TalkMachine> = RefCell::new(TalkMachine::default());
        static HELD: RefCell<HeldMods> = RefCell::new(HeldMods::default());
    }

    static CLOCK: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    /// Milliseconds (since CLOCK) of the last key press a person made; 0 = none.
    static LAST_REAL_KEY_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    /// The last key press of all was posted by a program.
    static LAST_KEY_INJECTED: AtomicBool = AtomicBool::new(true);
    /// The virtual-key code of the last key press a person made.
    static LAST_REAL_KEY_VK: AtomicU32 = AtomicU32::new(0);

    fn clock_ms() -> u64 {
        CLOCK.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
    }

    /// The last key pressed was a person's, at most `max_age` seconds ago
    /// (the tray icon chosen with the keyboard, S14e). False when the hook
    /// is not running.
    pub fn recent_real_key(max_age: f64) -> bool {
        let at = LAST_REAL_KEY_MS.load(Ordering::SeqCst);
        !LAST_KEY_INJECTED.load(Ordering::SeqCst)
            && at != 0
            && (clock_ms().saturating_sub(at) as f64) <= max_age * 1000.0
    }

    /// A key that picks a menu item: Enter, or Q (G2-1).
    pub fn is_confirm_key(vk: u32) -> bool {
        vk == 0x0D || vk == 0x51
    }

    /// The last key a person pressed, at most `max_age` seconds ago, was
    /// Enter or Q, and it counts once. Any other key a person pressed since
    /// (the menu stays open on it) replaces it, so it cannot be a confirm.
    pub fn take_real_confirm_key(max_age: f64) -> bool {
        let ok = recent_real_key(max_age) && is_confirm_key(LAST_REAL_KEY_VK.load(Ordering::SeqCst));
        if ok {
            LAST_REAL_KEY_MS.store(0, Ordering::SeqCst);
        }
        ok
    }

    fn emit(edge: TalkEdge) {
        // Never block in the hook: a contended lock (only while the hook is
        // being set up or torn down) drops the event.
        if let Ok(g) = TX.try_lock() {
            if let Some(tx) = g.as_ref() {
                let _ = tx.send(match edge {
                    TalkEdge::Down => UiAction::TalkDown,
                    TalkEdge::Up => UiAction::TalkUp,
                });
            }
        }
        let h = WAKE_HWND.load(Ordering::Relaxed);
        if h != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(h as *mut _)),
                    WAKE_MSG.load(Ordering::Relaxed),
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    fn mods_now() -> Mods {
        let d = |vk: u32| unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 };
        Mods {
            ctrl: d(VK_CONTROL),
            shift: d(VK_SHIFT),
            alt: d(VK_MENU),
            win: d(VK_LWIN) || d(VK_RWIN),
        }
    }

    fn tap_mask() {
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(VK_MASK as u16),
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: MASK_TAG,
                },
            },
        };
        let inputs = [key(Default::default()), key(KEYEVENTF_KEYUP)];
        unsafe {
            SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }

    unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            let msg = wparam.0 as u32;
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
            if down || up {
                let injected = (k.flags.0 & LLKHF_INJECTED.0) != 0;
                if down {
                    LAST_KEY_INJECTED.store(injected, Ordering::SeqCst);
                    if !injected {
                        LAST_REAL_KEY_VK.store(k.vkCode, Ordering::SeqCst);
                        LAST_REAL_KEY_MS.store(clock_ms(), Ordering::SeqCst);
                    }
                }
                let combo = unpack(COMBO.load(Ordering::Relaxed));
                let open = unpack(OPEN.load(Ordering::Relaxed));
                let paused = PAUSED.load(Ordering::Relaxed);
                let verdict = MACHINE.with(|m| {
                    let mut m = m.borrow_mut();
                    let mut ended = None;
                    if m.combo != combo || m.open != open || m.paused != paused {
                        ended = m.reset();
                        m.combo = combo;
                        m.open = open;
                        m.paused = paused;
                    }
                    // Modifiers a person holds now: the hook's own record of
                    // real key events, and still down per the system.
                    let held = HELD.with(|h| h.borrow().mods());
                    let mods = if injected {
                        Mods::default()
                    } else {
                        mods_now().both(held)
                    };
                    let v = m.on_key(k.vkCode, down, injected, mods);
                    HELD.with(|h| h.borrow_mut().on_key(k.vkCode, down, injected));
                    (ended, v)
                });
                if let Some(e) = verdict.0 {
                    emit(e);
                }
                let v = verdict.1;
                if v.mask {
                    tap_mask();
                }
                if let Some(e) = v.emit {
                    emit(e);
                }
                if v.open {
                    let h = WAKE_HWND.load(Ordering::Relaxed);
                    if h != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(h as *mut _)),
                                OPEN_MSG.load(Ordering::Relaxed),
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
                if v.swallow {
                    return LRESULT(1);
                }
            }
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// The talk and open keys: a WH_KEYBOARD_LL hook on its own thread.
    pub struct TalkHook {
        thread_id: u32,
        join: Option<std::thread::JoinHandle<()>>,
    }

    impl TalkHook {
        /// Starts the hook thread. `wake_hwnd`/`wake_msg` wake the UI thread
        /// after each event sent to `tx`; `open_msg` goes to `wake_hwnd`
        /// when a person presses the `open` shortcut.
        pub fn start(
            tx: Sender<UiAction>,
            wake_hwnd: HWND,
            wake_msg: u32,
            open_msg: u32,
            combo: Option<Shortcut>,
            open: Option<Shortcut>,
        ) -> Result<TalkHook, String> {
            *TX.lock().map_err(|_| "talk hook lock")? = Some(tx);
            WAKE_HWND.store(wake_hwnd.0 as isize, Ordering::Relaxed);
            WAKE_MSG.store(wake_msg, Ordering::Relaxed);
            OPEN_MSG.store(open_msg, Ordering::Relaxed);
            COMBO.store(pack(combo), Ordering::Relaxed);
            OPEN.store(pack(open), Ordering::Relaxed);
            let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<u32, String>>();
            let join = std::thread::Builder::new()
                .name("heffy-talk-hook".into())
                .spawn(move || unsafe {
                    let tid = GetCurrentThreadId();
                    let module = GetModuleHandleW(None)
                        .ok()
                        .map(|m| windows::Win32::Foundation::HINSTANCE(m.0));
                    let hook: HHOOK = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), module, 0) {
                        Ok(h) => h,
                        Err(e) => {
                            let _ = ready_tx.send(Err(format!("the talk key could not be watched: {e}")));
                            return;
                        }
                    };
                    let _ = ready_tx.send(Ok(tid));
                    let mut msg = MSG::default();
                    loop {
                        let r = GetMessageW(&mut msg, None, 0, 0).0;
                        if r == 0 || r == -1 {
                            break;
                        }
                    }
                    let _ = UnhookWindowsHookEx(hook);
                    if let Some(e) = MACHINE.with(|m| m.borrow_mut().reset()) {
                        emit(e);
                    }
                })
                .map_err(|e| format!("talk hook thread: {e}"))?;
            match ready_rx.recv() {
                Ok(Ok(tid)) => Ok(TalkHook {
                    thread_id: tid,
                    join: Some(join),
                }),
                Ok(Err(e)) => {
                    let _ = join.join();
                    Err(e)
                }
                Err(_) => Err("the talk hook thread ended".into()),
            }
        }

        pub fn set_combo(&self, combo: Option<Shortcut>) {
            COMBO.store(pack(combo), Ordering::Relaxed);
        }

        pub fn set_open(&self, open: Option<Shortcut>) {
            OPEN.store(pack(open), Ordering::Relaxed);
        }

        /// While a shortcut is being recorded every key passes through.
        pub fn set_paused(&self, paused: bool) {
            PAUSED.store(paused, Ordering::Relaxed);
        }

        pub fn stop(&mut self) {
            if let Some(j) = self.join.take() {
                unsafe {
                    let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
                }
                let _ = j.join();
            }
            if let Ok(mut g) = TX.lock() {
                *g = None;
            }
        }
    }

    impl Drop for TalkHook {
        fn drop(&mut self) {
            self.stop();
        }
    }

    pub fn hotkey_mods(s: &Shortcut) -> HOT_KEY_MODIFIERS {
        let mut m = MOD_NOREPEAT;
        if s.ctrl {
            m |= MOD_CONTROL;
        }
        if s.shift {
            m |= MOD_SHIFT;
        }
        if s.alt {
            m |= MOD_ALT;
        }
        if s.win {
            m |= MOD_WIN;
        }
        m
    }

    /// RegisterHotKey on `hwnd` with `id`. Err names the shortcut when
    /// another program holds it.
    pub fn register(hwnd: HWND, id: i32, s: &Shortcut) -> Result<(), String> {
        unsafe {
            RegisterHotKey(Some(hwnd), id, hotkey_mods(s), s.vk).map_err(|_| {
                let code = GetLastError().0;
                if code == 1409 {
                    format!(
                        "{} is already used by another program. Pick another shortcut in Settings > Shortcuts.",
                        format(s)
                    )
                } else {
                    format!("{} could not be set up (error {code}).", format(s))
                }
            })
        }
    }

    pub fn unregister(hwnd: HWND, id: i32) {
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), id);
        }
    }

    /// Whether another program holds `s` as a hotkey: register and release it.
    pub fn held_elsewhere(hwnd: HWND, s: &Shortcut) -> Option<String> {
        const PROBE: i32 = 0x7F00;
        match register(hwnd, PROBE, s) {
            Ok(()) => {
                unregister(hwnd, PROBE);
                None
            }
            Err(e) => Some(e),
        }
    }

    /// Language ids of the installed keyboard layouts.
    pub fn installed_langids() -> Vec<u16> {
        unsafe {
            let n = GetKeyboardLayoutList(None);
            if n <= 0 {
                return Vec::new();
            }
            let mut v = vec![HKL::default(); n as usize];
            let got = GetKeyboardLayoutList(Some(&mut v));
            v.truncate(got.max(0) as usize);
            v.iter().map(|h| (h.0 as usize & 0xFFFF) as u16).collect()
        }
    }

    /// The talk default for this PC and the notice that goes with it.
    pub fn platform_default_talk() -> (Shortcut, Option<String>) {
        default_talk_for(&installed_langids())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CS: Shortcut = Shortcut::CTRL_SPACE;
    fn ctrl() -> Mods {
        Mods {
            ctrl: true,
            ..Default::default()
        }
    }

    /// S14e: `hold control` from the agent (an injected Ctrl down, which
    /// GetAsyncKeyState reports as held) plus the person's Space is not
    /// Ctrl+Space: the microphone and the panel stay closed.
    #[test]
    fn a_modifier_the_agent_holds_does_not_complete_a_shortcut() {
        let mut held = HeldMods::default();
        held.on_key(VK_LCONTROL, true, true);
        let system = ctrl(); // what GetAsyncKeyState says
        let mods = system.both(held.mods());
        assert_eq!(mods, Mods::default());
        let mut m = TalkMachine {
            combo: Some(CS),
            open: Some(Shortcut { vk: 0x4F, ..CS }),
            ..Default::default()
        };
        let v = m.on_key(VK_SPACE, true, false, mods);
        assert_eq!(v.emit, None);
        assert!(!v.swallow && !m.active());
        assert!(!m.on_key(0x4F, true, false, mods).open, "nor the open-panel shortcut");
        // The person's own Ctrl does.
        held.on_key(VK_RCONTROL, true, false);
        let mods = system.both(held.mods());
        assert_eq!(m.on_key(VK_SPACE, true, false, mods).emit, Some(TalkEdge::Down));
        // An injected release does not end the person's hold; theirs does.
        held.on_key(VK_RCONTROL, false, true);
        assert!(held.mods().ctrl);
        held.on_key(VK_RCONTROL, false, false);
        assert!(!held.mods().ctrl);
        // A key stuck in the record but up per the system does not count.
        held.on_key(VK_LSHIFT, true, false);
        assert!(!Mods::default().both(held.mods()).shift);
    }

    #[test]
    fn names_round_trip() {
        assert_eq!(format(&Shortcut::CTRL_SPACE), "Ctrl+Space");
        assert_eq!(format(&Shortcut::CTRL_SHIFT_SPACE), "Ctrl+Shift+Space");
        assert_eq!(format(&Shortcut::ALT_SHIFT_SPACE), "Alt+Shift+Space");
        let w = Shortcut {
            win: true,
            shift: true,
            ctrl: false,
            alt: false,
            vk: 0x53,
        };
        assert_eq!(format(&w), "Win+Shift+S");
        for vk in 1..=0xFEu32 {
            if is_modifier(vk) || key_name(vk).is_none() {
                continue;
            }
            for bits in 0..16u32 {
                let s = Shortcut {
                    ctrl: bits & 1 != 0,
                    shift: bits & 2 != 0,
                    alt: bits & 4 != 0,
                    win: bits & 8 != 0,
                    vk,
                };
                assert_eq!(parse(&format(&s)), Some(s), "{}", format(&s));
            }
        }
    }

    #[test]
    fn parse_is_forgiving_and_strict_where_it_matters() {
        assert_eq!(parse(" control + space "), Some(CS));
        assert_eq!(parse("ctrl+shift+SPACE"), Some(Shortcut::CTRL_SHIFT_SPACE));
        assert_eq!(parse("Ctrl+Num +").map(|s| s.vk), Some(0x6B));
        assert_eq!(parse("Ctrl+Return").map(|s| s.vk), Some(0x0D));
        assert_eq!(parse("Win+Escape").map(|s| (s.win, s.vk)), Some((true, 0x1B)));
        assert_eq!(parse("Ctrl+F5").map(|s| s.vk), Some(0x74));
        assert_eq!(parse(""), None);
        assert_eq!(parse("Ctrl+"), None);
        assert_eq!(parse("Hyper+Space"), None);
        assert_eq!(parse("Ctrl+Shift"), None, "a modifier alone is not a shortcut");
    }

    #[test]
    fn reserved_shortcuts_are_refused_with_a_reason() {
        assert!(reserved(&CS).is_none());
        assert!(reserved(&Shortcut::CTRL_SHIFT_SPACE).is_none());
        assert!(reserved(&Shortcut::ALT_SHIFT_SPACE).is_none());
        let s = |ctrl, shift, alt, win, vk| Shortcut {
            ctrl,
            shift,
            alt,
            win,
            vk,
        };
        assert!(
            reserved(&s(false, false, false, false, 0x41)).is_some(),
            "a bare letter"
        );
        assert!(
            reserved(&s(false, true, false, false, 0x41)).is_some(),
            "Shift+A types A"
        );
        assert!(reserved(&s(false, false, true, false, 0x09)).is_some(), "Alt+Tab");
        assert!(reserved(&s(false, false, true, false, 0x73)).is_some(), "Alt+F4");
        assert!(reserved(&s(false, false, true, false, VK_SPACE)).is_some(), "Alt+Space");
        assert!(reserved(&s(true, false, true, false, 0x2E)).is_some(), "Ctrl+Alt+Del");
        assert!(reserved(&s(true, false, false, false, 0x43)).is_some(), "Ctrl+C");
        assert!(reserved(&s(false, false, false, true, 0x4C)).is_some(), "Win+L");
        assert!(reserved(&s(false, false, false, true, VK_SPACE)).is_some(), "Win+Space");
        assert!(
            reserved(&s(true, false, false, false, VK_ESCAPE)).is_some(),
            "Esc is the stop key"
        );
        assert!(reserved(&s(false, false, false, false, 0x7B)).is_some(), "bare F12");
        assert!(
            reserved(&s(false, false, false, false, 0x80)).is_none(),
            "bare F17 is free"
        );
        assert!(
            reserved(&s(true, false, true, false, 0x46)).is_none(),
            "Ctrl+Alt+F is free"
        );
    }

    #[test]
    fn the_pair_must_differ() {
        assert!(check_pair(&CS, &Shortcut::ALT_SHIFT_SPACE).is_ok());
        let e = check_pair(&CS, &CS).unwrap_err();
        assert!(e.contains("Ctrl+Space") && e.contains("both"), "{e}");
        let alt_tab = Shortcut {
            ctrl: false,
            shift: false,
            alt: true,
            win: false,
            vk: 0x09,
        };
        assert!(check_pair(&alt_tab, &CS).unwrap_err().contains("Alt+Tab"));
    }

    #[test]
    fn a_cjk_keyboard_moves_the_talk_default() {
        assert_eq!(default_talk_for(&[0x0409]), (CS, None));
        assert_eq!(default_talk_for(&[]).0, CS);
        for l in [0x0804u16, 0x0404, 0x0411, 0x0412, 0x1004] {
            let (s, note) = default_talk_for(&[0x0409, l]);
            assert_eq!(s, Shortcut::CTRL_SHIFT_SPACE, "{l:#x}");
            assert!(note.unwrap().contains("Ctrl+Shift+Space"));
        }
        assert!(!is_cjk_langid(0x0419), "Russian");
    }

    #[test]
    fn press_and_release_are_reported_once_and_only_the_combo_is_swallowed() {
        let mut m = TalkMachine {
            combo: Some(CS),
            ..Default::default()
        };
        // Ctrl down passes.
        assert_eq!(m.on_key(VK_LCONTROL, true, false, Mods::default()), Verdict::default());
        // Space with Ctrl: talk starts, swallowed.
        let v = m.on_key(VK_SPACE, true, false, ctrl());
        assert_eq!((v.swallow, v.emit), (true, Some(TalkEdge::Down)));
        // Auto-repeat: swallowed, no second Down.
        let v = m.on_key(VK_SPACE, true, false, ctrl());
        assert_eq!((v.swallow, v.emit), (true, None));
        // Space up: talk ends, swallowed (its press was).
        let v = m.on_key(VK_SPACE, false, false, ctrl());
        assert_eq!((v.swallow, v.emit), (true, Some(TalkEdge::Up)));
        // Plain Space and Ctrl+Shift+Space pass untouched.
        assert_eq!(m.on_key(VK_SPACE, true, false, Mods::default()), Verdict::default());
        assert_eq!(m.on_key(VK_SPACE, false, false, Mods::default()), Verdict::default());
        let cs = Mods {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(m.on_key(VK_SPACE, true, false, cs), Verdict::default());
    }

    #[test]
    fn letting_go_of_the_modifier_first_ends_the_talk() {
        let mut m = TalkMachine {
            combo: Some(CS),
            ..Default::default()
        };
        assert_eq!(m.on_key(VK_SPACE, true, false, ctrl()).emit, Some(TalkEdge::Down));
        // Ctrl up: talk ends, and Ctrl's release passes.
        let v = m.on_key(VK_LCONTROL, false, false, ctrl());
        assert_eq!((v.swallow, v.emit), (false, Some(TalkEdge::Up)));
        // Space still down repeats: swallowed (the app never saw its press), no new talk.
        let v = m.on_key(VK_SPACE, true, false, Mods::default());
        assert_eq!((v.swallow, v.emit), (true, None));
        let v = m.on_key(VK_SPACE, true, false, ctrl());
        assert_eq!(
            (v.swallow, v.emit),
            (true, None),
            "a held key restarts only through a new press"
        );
        let mut m = TalkMachine {
            combo: Some(CS),
            ..Default::default()
        };
        m.on_key(VK_SPACE, true, false, ctrl());
        m.on_key(VK_LCONTROL, false, false, ctrl());
        // Space release: swallowed, nothing emitted twice.
        let v = m.on_key(VK_SPACE, false, false, Mods::default());
        assert_eq!((v.swallow, v.emit), (true, None));
        assert!(!m.active());
    }

    #[test]
    fn injected_input_and_a_paused_hook_pass_through() {
        let mut m = TalkMachine {
            combo: Some(CS),
            ..Default::default()
        };
        assert_eq!(
            m.on_key(VK_SPACE, true, true, ctrl()),
            Verdict::default(),
            "SendInput never talks"
        );
        m.paused = true;
        assert_eq!(m.on_key(VK_SPACE, true, false, ctrl()), Verdict::default());
        let mut m = TalkMachine::default();
        assert_eq!(
            m.on_key(VK_SPACE, true, false, ctrl()),
            Verdict::default(),
            "no combo, no hook work"
        );
    }

    #[test]
    fn alt_combos_mask_the_menu_bar() {
        let combo = Shortcut::ALT_SHIFT_SPACE;
        let mut m = TalkMachine {
            combo: Some(combo),
            ..Default::default()
        };
        let mods = Mods {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(m.on_key(VK_SPACE, true, false, mods).emit, Some(TalkEdge::Down));
        let v = m.on_key(VK_LMENU, false, false, mods);
        assert!(v.mask, "Alt released alone would open the menu bar");
        assert_eq!(v.emit, Some(TalkEdge::Up));
        assert!(!v.swallow);
        // Ctrl combos never inject anything.
        let mut m = TalkMachine {
            combo: Some(CS),
            ..Default::default()
        };
        m.on_key(VK_SPACE, true, false, ctrl());
        assert!(!m.on_key(VK_LCONTROL, false, false, ctrl()).mask);
    }

    #[test]
    fn reset_releases_a_talk_in_progress() {
        let mut m = TalkMachine {
            combo: Some(CS),
            ..Default::default()
        };
        m.on_key(VK_SPACE, true, false, ctrl());
        assert_eq!(m.reset(), Some(TalkEdge::Up));
        assert_eq!(m.reset(), None);
    }

    /// H1: the agent presses the open-panel shortcut with SendInput. The
    /// hook lets it through untouched and never opens the panel.
    #[test]
    fn only_a_person_opens_the_panel() {
        let open = Shortcut::ALT_SHIFT_SPACE;
        let mut m = TalkMachine {
            combo: Some(CS),
            open: Some(open),
            ..Default::default()
        };
        let mods = Mods {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            m.on_key(VK_SPACE, true, true, mods),
            Verdict::default(),
            "SendInput never opens Heffy"
        );
        assert_eq!(m.on_key(VK_SPACE, false, true, mods), Verdict::default());
        // A person: opens once, repeats and the release are swallowed.
        let v = m.on_key(VK_SPACE, true, false, mods);
        assert!(v.open && v.swallow && v.emit.is_none());
        let v = m.on_key(VK_SPACE, true, false, mods);
        assert!(!v.open && v.swallow, "auto-repeat does not open twice");
        let v = m.on_key(VK_SPACE, false, false, mods);
        assert!(!v.open && v.swallow);
        // Alt comes up after a swallowed Space: no menu bar.
        m.on_key(VK_SPACE, true, false, mods);
        m.on_key(VK_SPACE, false, false, mods);
        assert!(m.on_key(VK_LMENU, false, false, mods).mask);
        // The talk key on the same Space still talks, and does not open.
        let v = m.on_key(VK_SPACE, true, false, ctrl());
        assert_eq!((v.open, v.emit), (false, Some(TalkEdge::Down)));
        assert_eq!(m.on_key(VK_SPACE, false, false, ctrl()).emit, Some(TalkEdge::Up));
        // Without a talk key the open key still works; paused, nothing does.
        let mut m = TalkMachine {
            open: Some(open),
            ..Default::default()
        };
        assert!(m.on_key(VK_SPACE, true, false, mods).open);
        m.on_key(VK_SPACE, false, false, mods);
        m.paused = true;
        assert!(!m.on_key(VK_SPACE, true, false, mods).open);
    }

    #[test]
    fn packing_keeps_every_bit() {
        assert_eq!(unpack(pack(None)), None);
        for s in [
            CS,
            Shortcut::CTRL_SHIFT_SPACE,
            Shortcut::ALT_SHIFT_SPACE,
            Shortcut {
                ctrl: false,
                shift: false,
                alt: false,
                win: true,
                vk: 0x87,
            },
        ] {
            assert_eq!(unpack(pack(Some(s))), Some(s));
        }
    }
}

/// poc_hotkey_injected.py against the real hook: SendInput presses the
/// open-panel shortcut (Ctrl+Shift+F13 here) and nothing opens. Installs a
/// global keyboard hook and presses keys, so it runs only when asked:
/// `cargo test -p heffy-app -- --ignored injected_keys_never_open`.
#[cfg(all(test, windows))]
mod confirm_tests {
    /// G2-1: only Enter and Q pick a menu item.
    #[test]
    fn only_enter_and_q_confirm_a_menu_item() {
        assert!(super::is_confirm_key(0x0D) && super::is_confirm_key(0x51));
        for vk in [
            0x45u32, /* E */
            0x41,    /* A */
            0x08,    /* Backspace */
            0x10,    /* Shift */
            0x26,    /* Up */
            0x1B,    /* Esc */
        ] {
            assert!(!super::is_confirm_key(vk), "{vk:#x}");
        }
        // No hook runs in tests: nothing is a person's key.
        assert!(!super::take_real_confirm_key(5.0));
    }
}

#[cfg(all(test, windows))]
mod live {
    use super::*;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;

    #[test]
    #[ignore]
    fn injected_keys_never_open_the_panel() {
        const OPEN_MSG: u32 = WM_APP + 77;
        let open = Shortcut {
            ctrl: true,
            shift: true,
            alt: false,
            win: false,
            vk: 0x7C,
        };
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("probe"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut hook = TalkHook::start(tx, hwnd, WM_APP + 76, OPEN_MSG, None, Some(open)).unwrap();
        let key = |vk: u32, up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk as u16),
                    wScan: 0,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let seq = [
            key(0x11, false),
            key(0x10, false),
            key(0x7C, false),
            key(0x7C, true),
            key(0x10, true),
            key(0x11, true),
        ];
        let sent = unsafe { SendInput(&seq, std::mem::size_of::<INPUT>() as i32) };
        let mut opened = false;
        let end = std::time::Instant::now() + std::time::Duration::from_millis(800);
        let mut msg = MSG::default();
        while std::time::Instant::now() < end {
            while unsafe { PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE) }.as_bool() {
                opened |= msg.message == OPEN_MSG;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        hook.stop();
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyWindow(hwnd);
        }
        println!(
            "SendInput sent: {sent}; open-panel message from injected keys: {opened}; talk events: {}",
            rx.try_iter().count()
        );
        assert_eq!(sent, 6);
        assert!(!opened);
    }
}
