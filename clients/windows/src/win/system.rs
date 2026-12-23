//! Locking the computer and changing the brightness of a screen: `system`
//! lines, which only Heffy's own instant commands send. A monitor may take a
//! second to answer over its cable, so brightness runs on a thread of its
//! own and the command thread polls it (`SystemWork`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use heffy_client_core::backend::{SYSTEM_TIMEOUT, SystemWork};
use heffy_client_core::protocol::{Brightness, SystemAction};
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, PHYSICAL_MONITOR, SetMonitorBrightness,
};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFOEXW,
    MonitorFromWindow,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize,
    EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY,
    WBEM_FLAG_RETURN_WBEM_COMPLETE, WbemLocator,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EDD_GET_DEVICE_INTERFACE_NAME, GetForegroundWindow, GetSystemMetrics, SM_CMONITORS,
};
use windows::core::{BSTR, IUnknown, PCWSTR, Param, w};

use crate::brightness;

/// This screen does not let programs change its brightness.
const UNSUPPORTED: &str = "brightness_unsupported";
const TIMEOUT: &str = "system_timeout";
const FAILED: &str = "system_failed";

/// The cable is slow and sometimes loses an answer: ask again after a pause.
const TRIES: u32 = 3;
const PAUSE: Duration = Duration::from_millis(50);
const WMI_WAIT_MS: i32 = 1000;
const RPC_C_AUTHN_WINNT: u32 = 10;
const RPC_C_AUTHZ_NONE: u32 = 0;

/// Taken while a brightness change runs, so requests do not pile up threads
/// behind a monitor that never answers.
static BUSY: AtomicBool = AtomicBool::new(false);

struct Busy;

impl Busy {
    fn take() -> Option<Busy> {
        (!BUSY.swap(true, Ordering::AcqRel)).then_some(Busy)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

pub fn start(action: SystemAction) -> Result<SystemWork, String> {
    let (send, reply) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + SYSTEM_TIMEOUT;
    match action {
        SystemAction::Lock => {
            // SAFETY: takes nothing; Windows locks on its own time.
            let locked = unsafe { LockWorkStation() };
            let _ = send.send(locked.map_err(|_| FAILED.into()));
        }
        SystemAction::Brightness(change) => {
            let busy = Busy::take().ok_or(TIMEOUT)?;
            // SAFETY: plain reads; a monitor handle is only a number. Read
            // now: another window may come to the front meanwhile.
            let screen = unsafe { MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY) }.0 as isize;
            let stop = cancelled.clone();
            std::thread::Builder::new()
                .name("heffy-brightness".into())
                .spawn(move || {
                    let _busy = busy;
                    let result = set_brightness(HMONITOR(screen as *mut _), change, &stop);
                    let _ = send.send(result.map_err(String::from));
                })
                .map_err(|_| FAILED)?;
        }
    }
    Ok(SystemWork::new(reply, cancelled, deadline))
}

/// A laptop's own screen is set through WMI, a monitor over its cable.
fn set_brightness(screen: HMONITOR, change: Brightness, stop: &AtomicBool) -> Result<(), &'static str> {
    match set_panel(screen, change, stop) {
        Some(result) => result,
        None => set_monitors(screen, change, stop),
    }
}

/// None when `screen` is not a laptop's own one.
fn set_panel(screen: HMONITOR, change: Brightness, stop: &AtomicBool) -> Option<Result<(), &'static str>> {
    let _com = Com::start()?;
    let wmi = connect().ok()?;
    let mut panels = rows(&wmi, "SELECT * FROM WmiMonitorBrightness WHERE Active = TRUE");
    let interfaces = interfaces(screen);
    // SAFETY: a plain read.
    let only_screen = unsafe { GetSystemMetrics(SM_CMONITORS) } == 1 && panels.len() == 1;
    let panel = panels
        .iter()
        .position(|p| {
            let name = text(p, w!("InstanceName")).unwrap_or_default();
            interfaces.iter().any(|i| brightness::same_screen(i, &name))
        })
        .or(only_screen.then_some(0))?;
    let panel = panels.swap_remove(panel);
    Some((|| {
        let name = text(&panel, w!("InstanceName")).ok_or(FAILED)?;
        let now = number(&panel, w!("CurrentBrightness")).ok_or(FAILED)?;
        let goal = brightness::wanted(now, change);
        if stop.load(Ordering::Acquire) {
            return Err(TIMEOUT);
        }
        if goal != now {
            write_panel(&wmi, &name, goal).map_err(|_| UNSUPPORTED)?;
        }
        Ok(())
    })())
}

/// `WmiMonitorBrightnessMethods.WmiSetBrightness` of the screen `name`.
fn write_panel(wmi: &IWbemServices, name: &str, percent: u8) -> windows::core::Result<()> {
    let none = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
    let method = w!("WmiSetBrightness");
    let path = rows(wmi, "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active = TRUE")
        .iter()
        .find(|r| text(r, w!("InstanceName")).is_some_and(|n| n.eq_ignore_ascii_case(name)))
        .and_then(|r| text(r, w!("__PATH")))
        .ok_or_else(none)?;
    // SAFETY: COM runs on this thread (`Com`), every out pointer is a local
    // that lives through its call.
    unsafe {
        let mut class = None;
        let complete = WBEM_FLAG_RETURN_WBEM_COMPLETE;
        wmi.GetObject(
            &BSTR::from("WmiMonitorBrightnessMethods"),
            complete,
            None,
            Some(&mut class),
            None,
        )?;
        let mut takes = None;
        let mut gives = None;
        class.ok_or_else(none)?.GetMethod(method, 0, &mut takes, &mut gives)?;
        let args = takes.ok_or_else(none)?.SpawnInstance(0)?;
        args.Put(w!("Timeout"), 0, &VARIANT::from(1i32), 0)?;
        args.Put(w!("Brightness"), 0, &VARIANT::from(percent), 0)?;
        wmi.ExecMethod(
            &BSTR::from(path),
            &BSTR::from_wide(method.as_wide()),
            complete,
            None,
            &args,
            None,
            None,
        )
    }
}

/// COM on this thread. Declared before what uses it, so it goes last.
struct Com;

impl Com {
    fn start() -> Option<Com> {
        // SAFETY: paired with CoUninitialize in Drop when it succeeds.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .is_ok()
            .then_some(Com)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: this thread's own successful CoInitializeEx.
        unsafe { CoUninitialize() }
    }
}

/// The local `root\wmi`, where screens report their brightness.
fn connect() -> windows::core::Result<IWbemServices> {
    let empty = BSTR::new();
    // SAFETY: COM runs on this thread; the strings live through the call.
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let wmi = locator.ConnectServer(&BSTR::from(r"root\wmi"), &empty, &empty, &empty, 0, &empty, None)?;
        allow(&wmi)?;
        Ok(wmi)
    }
}

/// WMI answers only a caller it may act for. `proxy` is the interface that
/// gets the calls: each interface of an object keeps its own setting.
fn allow(proxy: impl Param<IUnknown>) -> windows::core::Result<()> {
    // SAFETY: a live COM proxy; this only sets how calls to it are signed.
    unsafe {
        CoSetProxyBlanket(
            proxy,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }
}

/// What a WMI query finds; nothing on a computer without such a screen.
fn rows(wmi: &IWbemServices, query: &str) -> Vec<IWbemClassObject> {
    let mut found = Vec::new();
    let flags = WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY;
    // SAFETY: COM runs on this thread; every out pointer is a local that
    // lives through its call.
    unsafe {
        let Ok(list) = wmi.ExecQuery(&BSTR::from("WQL"), &BSTR::from(query), flags, None) else {
            return found;
        };
        let _ = allow(&list);
        loop {
            let mut next = [None];
            let mut n = 0;
            if list.Next(WMI_WAIT_MS, &mut next, &mut n).is_err() || n == 0 {
                return found;
            }
            found.extend(next[0].take());
        }
    }
}

fn value(row: &IWbemClassObject, name: PCWSTR) -> Option<VARIANT> {
    let mut v = VARIANT::default();
    // SAFETY: COM runs on this thread; `v` is an owned, empty variant.
    unsafe { row.Get(name, 0, &mut v, None, None) }.ok()?;
    Some(v)
}

fn text(row: &IWbemClassObject, name: PCWSTR) -> Option<String> {
    Some(BSTR::try_from(&value(row, name)?).ok()?.to_string())
}

fn number(row: &IWbemClassObject, name: PCWSTR) -> Option<u8> {
    u8::try_from(u32::try_from(&value(row, name)?).ok()?).ok()
}

/// The interface names of the display devices behind `screen`.
fn interfaces(screen: HMONITOR) -> Vec<String> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: a MONITORINFOEXW of the size its cbSize says.
    if !unsafe { GetMonitorInfoW(screen, (&raw mut info).cast()) }.as_bool() {
        return Vec::new();
    }
    (0..)
        .map_while(|i| {
            let mut device = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            let adapter = PCWSTR(info.szDevice.as_ptr());
            // SAFETY: the adapter's null-terminated name and a device of the
            // size its cb says.
            unsafe { EnumDisplayDevicesW(adapter, i, &mut device, EDD_GET_DEVICE_INTERFACE_NAME) }
                .as_bool()
                .then_some(device.DeviceID)
        })
        .map(|id| {
            let end = id.iter().position(|&c| c == 0).unwrap_or(id.len());
            String::from_utf16_lossy(&id[..end])
        })
        .collect()
}

/// The monitors behind one screen (several when it is mirrored). Their
/// handles are given back whatever happens.
struct Monitors(Vec<PHYSICAL_MONITOR>);

impl Monitors {
    fn of(screen: HMONITOR) -> windows::core::Result<Monitors> {
        let mut count = 0;
        // SAFETY: a local out number, then a buffer of exactly that length.
        unsafe {
            GetNumberOfPhysicalMonitorsFromHMONITOR(screen, &mut count)?;
            let mut found = vec![PHYSICAL_MONITOR::default(); count as usize];
            GetPhysicalMonitorsFromHMONITOR(screen, &mut found)?;
            Ok(Monitors(found))
        }
    }
}

impl Drop for Monitors {
    fn drop(&mut self) {
        // SAFETY: the handles GetPhysicalMonitorsFromHMONITOR gave out.
        let _ = unsafe { DestroyPhysicalMonitors(&self.0) };
    }
}

fn set_monitors(screen: HMONITOR, change: Brightness, stop: &AtomicBool) -> Result<(), &'static str> {
    let monitors = Monitors::of(screen).map_err(|_| UNSUPPORTED)?;
    let mut done = false;
    for monitor in &monitors.0 {
        let handle = monitor.hPhysicalMonitor;
        let Some((min, now, max)) = again(stop, || read_monitor(handle)) else {
            continue;
        };
        let Some(goal) = brightness::wanted_step(now, min, max, change) else {
            continue;
        };
        // SAFETY: a handle this function owns until `monitors` goes.
        done |= goal == now
            || again(stop, || {
                (unsafe { SetMonitorBrightness(handle, goal) } != 0).then_some(())
            })
            .is_some();
    }
    if done {
        Ok(())
    } else if stop.load(Ordering::Acquire) {
        Err(TIMEOUT)
    } else {
        Err(UNSUPPORTED)
    }
}

/// Lowest, current and highest level as the monitor counts them.
fn read_monitor(handle: HANDLE) -> Option<(u32, u32, u32)> {
    let (mut min, mut now, mut max) = (0, 0, 0);
    // SAFETY: a handle the caller owns and three local out numbers.
    let read = unsafe { GetMonitorBrightness(handle, &mut min, &mut now, &mut max) };
    (read != 0).then_some((min, now, max))
}

/// `ask` until it gives an answer, a few times, and never after `stop`.
fn again<T>(stop: &AtomicBool, mut ask: impl FnMut() -> Option<T>) -> Option<T> {
    for i in 0..TRIES {
        if i > 0 {
            std::thread::sleep(PAUSE);
        }
        if stop.load(Ordering::Acquire) {
            return None;
        }
        if let Some(answer) = ask() {
            return Some(answer);
        }
    }
    None
}
