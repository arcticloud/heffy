//! What a window really shows, for the data-folder rule (U3-3,
//! [`crate::datadir`]): the folder of every File Explorer tab, read from the
//! shell, and the folder and file name of a file dialog. Never a caption.
//!
//! File Explorer: `IShellWindows` lists every Explorer tab with its
//! top-level window; each tab's view gives its folder
//! (`IShellBrowser` -> `IFolderView` -> `IPersistFolder2::GetCurFolder`).
//! The list is read on a thread of its own (a COM call into explorer.exe
//! may hang) and kept for half a second. When it cannot be read in time,
//! every Explorer window counts as showing a data folder: closed, not open.
//!
//! File dialogs (`#32770`, from any app): the address band's text holds the
//! folder after a localized label, and the file-name box holds what was
//! typed (read with `WM_GETTEXT` under a time limit). Read by this process
//! only, never sent anywhere.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IServiceProvider,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellWindows, IWebBrowserApp, SHGetPathFromIDListW,
    SID_STopLevelBrowser, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GA_ROOT, GetAncestor, GetClassNameW, InternalGetWindowText, SMTO_ABORTIFHUNG, SMTO_BLOCK,
    SendMessageTimeoutW, WM_GETTEXT,
};
use windows::core::{BOOL, Interface};

/// How long one read of the Explorer list may take, and how long it is kept.
const READ_LIMIT: Duration = Duration::from_millis(600);
const KEEP: Duration = Duration::from_millis(500);

/// Top-level Explorer window -> the folders its tabs show. None: the list
/// could not be read.
type Folders = Option<HashMap<isize, Vec<String>>>;

static CACHE: Mutex<Option<(Instant, Folders)>> = Mutex::new(None);

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: a plain query into a local buffer.
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// File Explorer's top-level window classes.
pub fn is_explorer_class(class: &str) -> bool {
    class == "CabinetWClass" || class == "ExploreWClass"
}

/// The folders File Explorer window `root` shows (one per tab); None when
/// the shell's list could not be read in time.
pub fn explorer_folders(root: HWND) -> Option<Vec<String>> {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let fresh = cache.as_ref().is_some_and(|(at, _)| at.elapsed() < KEEP);
    if !fresh {
        *cache = Some((Instant::now(), read_folders()));
    }
    let (_, folders) = cache.as_ref()?;
    Some(folders.as_ref()?.get(&(root.0 as isize)).cloned().unwrap_or_default())
}

fn read_folders() -> Folders {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("shell-windows".into())
        .spawn(move || {
            let _ = tx.send(list_folders());
        })
        .ok()?;
    rx.recv_timeout(READ_LIMIT).ok().flatten()
}

/// Every Explorer tab: its top-level window and the file-system folder it
/// shows. Runs in an apartment of its own.
fn list_folders() -> Folders {
    // SAFETY: COM on this thread only, released before it ends.
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return None;
        }
        let out = (|| -> windows::core::Result<HashMap<isize, Vec<String>>> {
            let shell: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
            let mut out: HashMap<isize, Vec<String>> = HashMap::new();
            for i in 0..shell.Count()? {
                let Ok(item) = shell.Item(&VARIANT::from(i)) else {
                    continue;
                };
                let Ok(app) = item.cast::<IWebBrowserApp>() else {
                    continue;
                };
                let Ok(hwnd) = app.HWND() else { continue };
                let top = GetAncestor(HWND(hwnd.0 as _), GA_ROOT);
                let top = if top.0.is_null() { hwnd.0 } else { top.0 as isize };
                let path = folder_of(&app).unwrap_or_default();
                out.entry(top).or_default().push(path);
            }
            Ok(out)
        })();
        CoUninitialize();
        out.ok()
    }
}

/// The file-system folder a tab shows ("" for one that is not a folder,
/// such as This PC).
unsafe fn folder_of(app: &IWebBrowserApp) -> windows::core::Result<String> {
    unsafe {
        let sp: IServiceProvider = app.cast()?;
        let browser: IShellBrowser = sp.QueryService(&SID_STopLevelBrowser)?;
        let view = browser.QueryActiveShellView()?;
        let fv: IFolderView = view.cast()?;
        let folder: IPersistFolder2 = fv.GetFolder()?;
        let pidl = folder.GetCurFolder()?;
        let mut buf = [0u16; 260];
        let ok = SHGetPathFromIDListW(pidl, &mut buf).as_bool();
        CoTaskMemFree(Some(pidl as *const _));
        if !ok {
            return Ok(String::new());
        }
        let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        Ok(String::from_utf16_lossy(&buf[..n]))
    }
}

/// The text of a child control: its caption, or `WM_GETTEXT` for an edit
/// box (whose text lives in the control), never waiting more than 100 ms.
fn text_of(h: HWND, edit: bool) -> String {
    let mut buf = [0u16; 1024];
    if edit {
        let mut got = 0usize;
        // SAFETY: WM_GETTEXT into a local buffer of the size passed; the
        // system copies across processes; a hung owner is skipped.
        let r = unsafe {
            SendMessageTimeoutW(
                h,
                WM_GETTEXT,
                WPARAM(buf.len()),
                LPARAM(buf.as_mut_ptr() as isize),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                100,
                Some(&mut got),
            )
        };
        if r.0 == 0 {
            return String::new();
        }
        return String::from_utf16_lossy(&buf[..got.min(buf.len())]);
    }
    // SAFETY: reads the stored caption without a message.
    let n = unsafe { InternalGetWindowText(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The address band's folder and the edit boxes' texts of a dialog.
pub fn dialog_texts(root: HWND) -> (Option<String>, Vec<String>) {
    struct Acc {
        address: Option<String>,
        edits: Vec<String>,
        seen: usize,
    }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        // SAFETY: `l` is the Acc below, alive for the enumeration.
        let acc = unsafe { &mut *(l.0 as *mut Acc) };
        acc.seen += 1;
        if acc.seen > 400 {
            return false.into();
        }
        match class_of(h).as_str() {
            "ToolbarWindow32" if acc.address.is_none() => {
                acc.address = crate::datadir::address_path(&text_of(h, false));
            }
            "Edit" => {
                let t = text_of(h, true);
                if !t.trim().is_empty() {
                    acc.edits.push(t);
                }
            }
            _ => {}
        }
        true.into()
    }
    let mut acc = Acc {
        address: None,
        edits: Vec::new(),
        seen: 0,
    };
    // SAFETY: the callback only touches `acc` through the LPARAM.
    unsafe {
        let _ = EnumChildWindows(Some(root), Some(each), LPARAM(&mut acc as *mut Acc as isize));
    }
    (acc.address, acc.edits)
}

/// U3-3: `root` (a top-level window) shows a guarded folder or points a
/// file dialog into one.
pub fn shows_guarded(root: HWND) -> bool {
    let g = crate::datadir::guard();
    let class = class_of(root);
    if is_explorer_class(&class) {
        match explorer_folders(root) {
            Some(folders) => {
                if folders.iter().any(|f| !f.is_empty() && g.covers_real(f)) {
                    return true;
                }
            }
            // The shell did not answer: closed rather than open.
            None => return true,
        }
    }
    if is_explorer_class(&class) || class == "#32770" {
        let (address, edits) = dialog_texts(root);
        if address.as_deref().is_some_and(|a| g.covers_real(a)) {
            return true;
        }
        let var = |k: &str| std::env::var(k).ok();
        return edits
            .iter()
            .flat_map(|t| crate::datadir::named_paths(t, address.as_deref(), &var))
            .any(|p| g.covers_real(&p));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_classes() {
        assert!(is_explorer_class("CabinetWClass") && is_explorer_class("ExploreWClass"));
        assert!(!is_explorer_class("#32770") && !is_explorer_class("Notepad"));
    }

    /// Reads the shell's list without opening anything: it answers in time
    /// (with whatever Explorer windows exist), and a window that is not
    /// Explorer has no folders.
    #[test]
    fn the_shell_list_is_read_in_time() {
        let started = Instant::now();
        let folders = read_folders();
        assert!(started.elapsed() < READ_LIMIT + Duration::from_millis(200));
        if let Some(f) = folders {
            assert!(!f.contains_key(&0));
        }
        assert!(!shows_guarded(HWND(std::ptr::null_mut())));
    }
}
