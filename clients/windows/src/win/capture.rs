//! Windows.Graphics.Capture. Full screen (the default): one capture item for
//! the chosen monitor. Private mode (opt-in): one item per top-level window of
//! the bound app instance, composited on black; no window means no frame,
//! and a failed window capture means no frame (never a fallback to the
//! monitor). D3D11 staging readback, then JPEG through WIC.
//!
//! Capture sessions stay open between frames, so Windows keeps its yellow
//! capture border around what is being shared for the whole run: the
//! system's own live indicator, next to the client's disclosure line.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use heffy_client_core::backend::{Capture, Frame};
use heffy_client_core::privacy::{CapturePlan, TargetBinding, WindowInfo};
use heffy_client_core::protocol::DisplayInfo;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
    ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, MONITORINFOF_PRIMARY};
use windows::core::{BOOL, Interface};

use super::jpeg::Jpeg;
use super::probe;
use super::secure::SecureMask;
use crate::frame::{self, Bgra, Layer};
use crate::secure;
use crate::winlist;

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const FIRST_FRAME_WAIT: Duration = Duration::from_secs(2);
/// How long to wait for another frame once a change already waited for one.
const AFTER_CHANGE_WAIT: Duration = Duration::from_millis(50);

/// Current QPC time in 100 ns units, the unit and clock of WGC's
/// `Direct3D11CaptureFrame::SystemRelativeTime` (the moment the compositor
/// rendered a frame).
fn qpc_100ns() -> Option<i64> {
    unsafe extern "system" {
        fn QueryPerformanceCounter(count: *mut i64) -> i32;
        fn QueryPerformanceFrequency(freq: *mut i64) -> i32;
    }
    let (mut ticks, mut freq) = (0i64, 0i64);
    // SAFETY: both calls write one i64 into valid, distinct locals.
    unsafe {
        if QueryPerformanceCounter(&mut ticks) != 0 && QueryPerformanceFrequency(&mut freq) != 0 && freq > 0 {
            return i64::try_from(i128::from(ticks) * 10_000_000 / i128::from(freq)).ok();
        }
    }
    None
}

/// Whether a frame rendered at `at` is proven to be composed after `after`.
/// An unknown timestamp (None) is not proof when a moment is required.
fn fresh(at: Option<i64>, after: Option<i64>) -> bool {
    match after {
        None => true,
        Some(t) => at.is_some_and(|a| a > t),
    }
}

/// Keeps an older frame only when it is already fresh after `after`; an
/// empty buffer or a failed read must never leave a pre-change frame usable.
fn keep_if_fresh(last: &mut Option<Bgra>, last_at: &mut Option<i64>, after: Option<i64>) -> bool {
    let keep = last.is_some() && fresh(*last_at, after);
    if !keep {
        *last = None;
        *last_at = None;
    }
    keep
}

/// Maps wall-clock `Instant`s (the app's visibility changes) to the
/// compositor's QPC 100 ns clock. Anchored once, like the QPC itself.
#[derive(Clone, Copy)]
struct Clock {
    at: Instant,
    qpc: i64,
}

impl Clock {
    fn new() -> Option<Clock> {
        // Sample the Instant first: sampling QPC after it makes a mapped
        // later moment a hair conservative (never earlier than the real QPC).
        let at = Instant::now();
        let qpc = qpc_100ns()?;
        Some(Clock { at, qpc })
    }

    fn at(&self, instant: Instant) -> Option<i64> {
        let ns = if instant >= self.at {
            i128::try_from(instant.duration_since(self.at).as_nanos()).ok()?
        } else {
            -i128::try_from(self.at.duration_since(instant).as_nanos()).ok()?
        };
        i64::try_from(i128::from(self.qpc) + ns * 10_000_000 / 1_000_000_000).ok()
    }
}

fn err(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |e| format!("capture: {what}: {e}")
}

struct D3d {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt: IDirect3DDevice,
}

impl D3d {
    fn new() -> Result<D3d, String> {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        // SAFETY: out pointers are valid for the call.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(err("D3D11 device"))?;
        let device = device.ok_or("capture: no D3D11 device")?;
        let context = context.ok_or("capture: no D3D11 context")?;
        // The frame pools are free-threaded: Windows uses this device from its
        // capture thread while ours copies and maps on the immediate context.
        // The immediate context is not thread-safe on its own.
        let guard: ID3D11Multithread = context.cast().map_err(err("D3D11 multithread"))?;
        // SAFETY: a valid context; the call only sets a flag.
        let _ = unsafe { guard.SetMultithreadProtected(true) };
        let dxgi: IDXGIDevice = device.cast().map_err(err("DXGI device"))?;
        // SAFETY: a valid DXGI device.
        let winrt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|i| i.cast())
            .map_err(err("WinRT device"))?;
        Ok(D3d { device, context, winrt })
    }

    fn read(&self, texture: &ID3D11Texture2D, size: SizeInt32) -> Result<Bgra, String> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: valid out pointer; the staging texture is created, copied,
        // mapped and unmapped on this thread, and read only while mapped.
        unsafe {
            texture.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;
            let mut staging: Option<ID3D11Texture2D> = None;
            self.device
                .CreateTexture2D(&desc, None, Some(&mut staging))
                .map_err(err("staging texture"))?;
            let staging = staging.ok_or("capture: no staging texture")?;
            self.context.CopyResource(&staging, texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(err("map"))?;
            let w = (size.Width.max(1) as u32).min(desc.Width);
            let h = (size.Height.max(1) as u32).min(desc.Height);
            let pitch = mapped.RowPitch as usize;
            let row = w as usize * 4;
            // D3D11 guarantees `pitch` bytes per row except the last, which
            // may end right after its pixels: never claim more than that.
            let img = if mapped.pData.is_null() || h == 0 || row == 0 || pitch < row {
                Err("capture: short texture readback".into())
            } else {
                let len = pitch * (h as usize - 1) + row;
                let bytes = std::slice::from_raw_parts(mapped.pData as *const u8, len);
                Bgra::from_rows(w, h, pitch, bytes)
            };
            self.context.Unmap(&staging, 0);
            img
        }
    }
}

/// One open capture: an item (monitor or window), its frame pool and session,
/// and the last frame (Windows only sends a frame when something changed).
struct Stream {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    last: Option<Bgra>,
    /// Compositor SystemRelativeTime of `last` (100 ns QPC), None unknown.
    last_at: Option<i64>,
    /// Whether this stream ever produced a readable frame.
    ever: bool,
}

impl Stream {
    fn open(d3d: &D3d, item: GraphicsCaptureItem) -> Result<Stream, String> {
        let size = item.Size().map_err(err("item size"))?;
        let pool =
            Direct3D11CaptureFramePool::CreateFreeThreaded(&d3d.winrt, FORMAT, 2, size).map_err(err("frame pool"))?;
        let session = pool.CreateCaptureSession(&item).map_err(err("session"))?;
        session.StartCapture().map_err(err("start"))?;
        Ok(Stream {
            pool,
            session,
            size,
            last: None,
            last_at: None,
            ever: false,
        })
    }

    /// Whether the current frame is proven to be composed after `after`.
    fn is_fresh(&self, after: Option<i64>) -> bool {
        self.last.is_some() && fresh(self.last_at, after)
    }

    /// Reads one frame into `last`, with its compositor timestamp. An empty
    /// buffer or a read error never leaves a frame older than the change as
    /// current: if the kept frame is not already fresh after `after`, it is
    /// dropped (S8/S11c).
    fn take_frame(&mut self, d3d: &D3d, f: Direct3D11CaptureFrame, after: Option<i64>) -> Result<bool, String> {
        let content = f.ContentSize().map_err(err("content size"))?;
        let at = f.SystemRelativeTime().ok().map(|t| t.Duration);
        if !frame::has_pixels(content.Width, content.Height) {
            // A minimized or mid-resize window sends an empty frame: skip it
            // (Recreate would fail with E_INVALIDARG). It is newer than
            // `last`; if `last` was not already fresh after the change, it
            // cannot stand for what is on screen now.
            let _ = f.Close();
            keep_if_fresh(&mut self.last, &mut self.last_at, after);
            return Ok(false);
        }
        let surface = f.Surface().map_err(err("surface"))?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().map_err(err("surface access"))?;
        // SAFETY: the surface wraps a D3D11 texture on our device.
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(err("texture"))?;
        let img = d3d.read(&texture, content);
        let _ = f.Close();
        if content.Width != self.size.Width || content.Height != self.size.Height {
            // The window or monitor changed size: new buffers for the next frames.
            self.pool
                .Recreate(&d3d.winrt, FORMAT, 2, content)
                .map_err(err("recreate"))?;
            self.size = content;
        }
        match img {
            Ok(img) => {
                self.last = Some(img);
                self.last_at = at;
                self.ever = true;
                Ok(true)
            }
            Err(e) => {
                // The newest frame could not be read: an older frame can
                // stand only if it is already fresh after the change.
                keep_if_fresh(&mut self.last, &mut self.last_at, after);
                Err(e)
            }
        }
    }

    /// Takes whatever Windows queued, keeping the newest as `last`, without
    /// waiting for another frame. True when a frame was taken.
    fn catch_up(&mut self, d3d: &D3d, after: Option<i64>) -> Result<bool, String> {
        let mut newest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            if let Some(old) = newest.replace(f) {
                let _ = old.Close();
            }
        }
        let Some(f) = newest else { return Ok(false) };
        self.take_frame(d3d, f, after)
    }

    /// The newest frame and whether it is proven fresh after `after`: drain
    /// what Windows queued, keep the last, read it back. Waits for the first
    /// frame; later, an unchanged screen reuses the previous one only when it
    /// is fresh (or no freshness is required).
    fn latest(&mut self, d3d: &D3d, after: Option<i64>) -> Result<(&Bgra, bool), String> {
        let deadline = Instant::now()
            + if self.last.is_some() {
                Duration::ZERO
            } else if !self.ever {
                FIRST_FRAME_WAIT
            } else if after.is_some() {
                AFTER_CHANGE_WAIT
            } else {
                Duration::ZERO
            };
        loop {
            let mut newest = None;
            while let Ok(f) = self.pool.TryGetNextFrame() {
                if let Some(old) = newest.replace(f) {
                    let _ = old.Close();
                }
            }
            if let Some(f) = newest {
                self.take_frame(d3d, f, after)?;
            }
            if self.is_fresh(after) || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let fresh = self.is_fresh(after);
        let img = self
            .last
            .as_ref()
            .ok_or_else(|| "capture: Windows.Graphics.Capture sent no frame".to_string())?;
        Ok((img, fresh))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Monitor {
    handle: HMONITOR,
    /// `[left, top, right, bottom]`, physical pixels.
    rect: [i32; 4],
}

unsafe extern "system" fn collect_monitor(m: HMONITOR, _: HDC, _: *mut RECT, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut Vec<(HMONITOR, bool, RECT)> passed below.
    let out = unsafe { &mut *(lparam.0 as *mut Vec<(HMONITOR, bool, RECT)>) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: valid monitor handle from the enumeration and a sized struct.
    if unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
        out.push((m, info.dwFlags & MONITORINFOF_PRIMARY != 0, info.rcMonitor));
    }
    BOOL(1)
}

/// Monitors, the primary first: display 1 is the primary monitor.
fn monitors() -> Vec<Monitor> {
    let mut found: Vec<(HMONITOR, bool, RECT)> = Vec::new();
    // SAFETY: the callback only pushes into `found`, which outlives the call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(collect_monitor), LPARAM(&mut found as *mut _ as isize)) };
    found.sort_by_key(|(_, primary, r)| (!primary, r.left, r.top));
    found
        .into_iter()
        .map(|(handle, _, r)| Monitor {
            handle,
            rect: [r.left, r.top, r.right, r.bottom],
        })
        .collect()
}

pub struct WinCapture {
    d3d: D3d,
    jpeg: Jpeg,
    monitors: Vec<Monitor>,
    /// Open streams: monitors keyed by -(display id), windows by HWND.
    streams: HashMap<isize, Stream>,
    /// Private mode: the bound app instance. None: full screen only.
    target: Option<TargetBinding>,
    /// Password fields blacked out of every frame (M3).
    mask: SecureMask,
    /// Frames must be composed after this compositor time (QPC 100 ns) to
    /// count as fresh; set when a window visibility or capture state changed.
    /// None: no freshness requirement (Private mode, first frames).
    fresh_after: Option<i64>,
    /// Maps the app's `Instant`s to the compositor's QPC 100 ns clock.
    clock: Option<Clock>,
    /// Whether the frame of the last grab is proven fresh after the last
    /// change (S8/S11c). Guarded holds the frame as HELD when false.
    last_fresh: bool,
}

impl WinCapture {
    pub fn new(target: Option<TargetBinding>) -> Result<WinCapture, String> {
        let mut session = 0u32;
        // SAFETY: a plain out-parameter call on this process's own id.
        let session = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }
            .ok()
            .map(|_| session);
        let supported =
            GraphicsCaptureSession::IsSupported().map_err(|e| format!("{} ({:#010x})", e.message(), e.code().0));
        if let Some(why) = frame::capture_unavailable(session, supported) {
            return Err(why);
        }
        let monitors = monitors();
        if monitors.is_empty() {
            return Err("capture: no monitor".into());
        }
        Ok(WinCapture {
            d3d: D3d::new()?,
            jpeg: Jpeg::new()?,
            monitors,
            streams: HashMap::new(),
            target,
            mask: SecureMask::new(),
            fresh_after: None,
            clock: Clock::new(),
            last_fresh: true,
        })
    }

    fn interop() -> Result<IGraphicsCaptureItemInterop, String> {
        windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().map_err(err("interop"))
    }

    /// Re-enumerate monitors and drop streams whose layout moved (#748).
    /// The session calls this at the top of every capture cycle, so
    /// bounds, the display list and the frame crop can never disagree
    /// with live window/input coordinates. Cheap (EnumDisplayMonitors
    /// only); a failed enumeration keeps the last known layout.
    fn refresh_layout(&mut self) {
        let fresh = monitors();
        if fresh.is_empty() {
            return;
        }
        let old_pairs: Vec<(isize, [i32; 4])> = self.monitors.iter().map(|m| (m.handle.0 as isize, m.rect)).collect();
        let new_pairs: Vec<(isize, [i32; 4])> = fresh.iter().map(|m| (m.handle.0 as isize, m.rect)).collect();
        for key in winlist::stale_monitor_keys(&old_pairs, &new_pairs) {
            self.streams.remove(&key);
        }
        self.monitors = fresh;
    }

    fn monitor_stream(&mut self, display: u32) -> Result<(&Bgra, [i32; 4], bool), String> {
        self.refresh_layout();
        let m = *self
            .monitors
            .get(display.wrapping_sub(1) as usize)
            .ok_or("capture: unknown display")?;
        let key = -(display as isize);
        // One monitor is shared at a time: when capture follows the pointer
        // to another monitor, the old one's session closes (its yellow
        // border goes) and its last frame can never be sent for the new one.
        self.streams.retain(|k, _| *k >= 0 || *k == key);
        if !self.streams.contains_key(&key) {
            // SAFETY: a monitor handle from EnumDisplayMonitors.
            let item: GraphicsCaptureItem =
                unsafe { Self::interop()?.CreateForMonitor(m.handle) }.map_err(err("monitor item"))?;
            self.streams.insert(key, Stream::open(&self.d3d, item)?);
        }
        let after = self.fresh_after;
        let d3d = &self.d3d;
        let (img, fresh) = self.streams.get_mut(&key).unwrap().latest(d3d, after)?;
        Ok((img, m.rect, fresh))
    }

    fn window_image(&mut self, hwnd: isize) -> Result<&Bgra, String> {
        if !self.streams.contains_key(&hwnd) {
            // SAFETY: a top-level window handle of the bound target, checked by the caller.
            let item: GraphicsCaptureItem =
                unsafe { Self::interop()?.CreateForWindow(probe::hwnd(hwnd)) }.map_err(err("window item"))?;
            self.streams.insert(hwnd, Stream::open(&self.d3d, item)?);
        }
        let after = self.fresh_after;
        let d3d = &self.d3d;
        self.streams
            .get_mut(&hwnd)
            .unwrap()
            .latest(d3d, after)
            .map(|(img, _)| img)
    }

    fn encode(&self, img: Bgra, owner: Option<TargetBinding>) -> Result<Frame, String> {
        let img = frame::fit(img, frame::MAX_EDGE);
        Ok(Frame {
            jpeg: self.jpeg.encode(&img)?,
            width: img.width,
            height: img.height,
            owner,
        })
    }
}

fn intersect(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = (a[0] + a[2]).min(b[0] + b[2]);
    let y2 = (a[1] + a[3]).min(b[1] + b[3]);
    (x2 > x1 && y2 > y1).then_some([x1, y1, x2 - x1, y2 - y1])
}

impl Capture for WinCapture {
    fn refresh(&mut self) {
        self.refresh_layout();
    }

    fn prepare(&mut self, plan: &CapturePlan) {
        // The password scan of the windows a frame would show starts now.
        let scope = if plan.keep.is_some() { self.target } else { None };
        if let Ok(shown) = super::secure::frame_windows(scope, plan.region) {
            self.mask.ask(&shown);
        }
    }

    fn before_affinity_change(&mut self) {
        // Heffy is about to hide its windows for this grab. Keep the newest
        // frame queued before that, so a grab with no on-screen window to
        // hide still has a current picture. Whether it is fresh enough after
        // the change is decided by its compositor timestamp in `latest`.
        let d3d = &self.d3d;
        let after = self.fresh_after;
        for s in self.streams.values_mut() {
            if let Err(e) = s.catch_up(d3d, after) {
                eprintln!("capture: {e}");
            }
        }
    }

    fn after_affinity_change(&mut self, since: Instant) {
        // In Private mode only the bound app's windows are captured, so
        // Heffy's own display affinity does not change the frame.
        if self.target.is_some() {
            return;
        }
        // Heffy's windows just disappeared from (or appeared in) capture, or
        // a window changed on screen at `since`. Every frame returned from
        // now on must be composed after that moment: a frame from before can
        // still show Heffy, which the password checks then skip. If the clock
        // or the frame timestamp is unknown, no frame counts as fresh (HELD).
        let after = Some(self.clock.and_then(|c| c.at(since)).unwrap_or(i64::MAX));
        self.fresh_after = after;
        let d3d = &self.d3d;
        let deadline = Instant::now() + Duration::from_millis(30);
        loop {
            for s in self.streams.values_mut() {
                if let Err(e) = s.catch_up(d3d, after) {
                    eprintln!("capture: {e}");
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            // Every open stream already has a fresh frame: no need to wait.
            if !self.streams.is_empty() && self.streams.values().all(|s| s.is_fresh(after)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn frame_fresh(&self) -> bool {
        self.last_fresh
    }

    fn displays(&self) -> Vec<DisplayInfo> {
        // Per-monitor DPI aware: points are physical pixels on Windows.
        self.monitors
            .iter()
            .enumerate()
            .map(|(i, m)| DisplayInfo {
                id: i as u32 + 1,
                width_pt: (m.rect[2] - m.rect[0]) as f64,
                height_pt: (m.rect[3] - m.rect[1]) as f64,
                scale: 1.0,
                origin: [m.rect[0] as f64, m.rect[1] as f64],
            })
            .collect()
    }

    fn active_display(&self) -> Option<u32> {
        // Full screen follows the user, as the macOS app does: the monitor
        // under the pointer now (a gap between monitors: the nearest).
        // GetCursorPos fails on a secure desktop: keep the session's display.
        let mut p = POINT::default();
        // SAFETY: a valid out pointer.
        unsafe { GetCursorPos(&mut p) }.ok()?;
        let rects: Vec<[i32; 4]> = self.monitors.iter().map(|m| m.rect).collect();
        winlist::display_at((p.x, p.y), &rects).map(|i| i as u32 + 1)
    }

    fn pointer(&self) -> Option<[f64; 2]> {
        // Physical pixels (the client is per-monitor DPI aware): global points.
        let mut p = POINT::default();
        // SAFETY: a valid out pointer.
        unsafe { GetCursorPos(&mut p) }.ok()?;
        Some([p.x as f64, p.y as f64])
    }

    fn frontmost(&self) -> Option<TargetBinding> {
        // The owner of the foreground window (a Store app's own process, not
        // the frame host); only the target's name is ever sent.
        // SAFETY: a plain read.
        let front = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        if front.0.is_null() {
            return None;
        }
        let (pid, _) = probe::owner_of(front);
        Some(TargetBinding {
            pid,
            start_time: probe::start_time(pid)?,
        })
    }

    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        // Layout is refreshed by the session (refresh()) before this read
        // each capture cycle; never the startup layout (#748).
        let m = self.monitors.get(display.checked_sub(1)? as usize)?;
        Some([
            m.rect[0] as f64,
            m.rect[1] as f64,
            (m.rect[2] - m.rect[0]) as f64,
            (m.rect[3] - m.rect[1]) as f64,
        ])
    }

    fn windows(&self) -> Vec<WindowInfo> {
        probe::windows().into_iter().map(|(_, w)| w).collect()
    }

    fn take_note(&mut self) -> Option<String> {
        self.mask.take_note()
    }

    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        // Password fields: the focus is read before and after the pixels, so
        // a field focused while the frame is read is masked or the frame held.
        // The windows the frame shows are scanned first, the wait bounded (N1).
        let scope = if plan.keep.is_some() { self.target } else { None };
        let initial = super::secure::frame_windows(scope, plan.region)?;
        self.mask.settle(&initial);
        let before = self.mask.focus(scope);
        let (mut img, owner, fresh) = self.pixels(display, plan)?;
        self.last_fresh = fresh;
        let after = self.mask.focus(scope);
        // Every window the frame shows is scanned where it is now, or
        // blacked out where it is visible (S9, N5).
        let shown = super::secure::frame_windows(scope, plan.region)?;
        secure::check_capture_windows(&initial, &shown)?;
        let rects = self.mask.verdict(&shown, before, after)?;
        secure::black_out(&mut img, [plan.region[0], plan.region[1]], &rects);
        self.encode(img, owner)
    }
}

impl WinCapture {
    /// The frame's pixels, one per global pixel of `plan.region`, before
    /// any mask; whose they are (Private mode); and whether the pixels are
    /// proven to be composed after the last visibility/affinity change.
    fn pixels(&mut self, display: u32, plan: &CapturePlan) -> Result<(Bgra, Option<TargetBinding>, bool), String> {
        let Some(keep) = &plan.keep else {
            // Full screen: the monitor, cropped to the plan's region.
            let (img, rect, fresh) = self.monitor_stream(display)?;
            let img = frame::crop(img, [rect[0] as f64, rect[1] as f64], plan.region)?;
            return Ok((img, None, fresh));
        };
        // Private mode: only the bound instance's own windows, each from its
        // own capture item. Anything missing fails closed.
        let target = self.target.ok_or("capture: Private mode without a bound target")?;
        let windows = probe::windows();
        let order = winlist::paint_order(&windows, target);
        let mut wanted: Vec<(isize, [f64; 4], [f64; 4])> = Vec::new();
        for (hwnd, rect) in order {
            // The app the window belongs to (a Store app frame: the app, not the frame host).
            let (pid, _) = probe::owner_of(probe::hwnd(hwnd));
            if pid != target.pid || probe::start_time(pid) != Some(target.start_time) {
                return Err("capture: a window changed owner".into());
            }
            for k in keep {
                if let Some(part) = intersect(rect, *k) {
                    wanted.push((hwnd, rect, part));
                }
            }
        }
        if wanted.is_empty() {
            return Err("capture: no window of the target app on screen".into());
        }
        // Close streams of windows that are gone; the monitor streams stay.
        let live: Vec<isize> = wanted.iter().map(|(h, _, _)| *h).collect();
        self.streams.retain(|k, _| *k < 0 || live.contains(k));
        let mut images: Vec<(Bgra, [f64; 4], [f64; 4])> = Vec::new();
        for (hwnd, rect, part) in wanted {
            let img = self.window_image(hwnd)?.clone();
            // Checked again after the read: a Store frame can be handed to
            // another app between the check above and the capture. Its pixels
            // are dropped, never composited.
            let (pid, _) = probe::owner_of(probe::hwnd(hwnd));
            if pid != target.pid || probe::start_time(pid) != Some(target.start_time) {
                self.streams.remove(&hwnd);
                continue;
            }
            images.push((img, rect, part));
        }
        if images.is_empty() {
            return Err("capture: no window of the target app on screen".into());
        }
        let layers: Vec<Layer> = images
            .iter()
            .map(|(image, rect, part)| Layer {
                image,
                origin: [rect[0], rect[1]],
                keep: *part,
            })
            .collect();
        let img = frame::composite(plan.region, &layers);
        // Private mode captures only the bound app's windows: Heffy's own
        // display affinity never changes those frames.
        Ok((img, Some(target), true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// S8/S11c: after an affinity change only a frame the compositor rendered
    /// strictly after that moment is fresh; an unknown timestamp is not proof.
    #[test]
    fn a_frame_is_fresh_only_after_the_affinity_change() {
        assert!(fresh(None, None), "no change: any frame");
        assert!(fresh(Some(100), None));
        assert!(fresh(Some(101), Some(100)), "composed after the change");
        assert!(!fresh(Some(100), Some(100)), "same tick is not proven after");
        assert!(!fresh(Some(99), Some(100)), "composed before the change");
        assert!(!fresh(None, Some(100)), "unknown timestamp fails closed");
    }

    /// S8/S11c: an empty buffer or a read error drops the cached frame unless
    /// it was already composed after the change. No new frame therefore means
    /// HELD, never an old frame that could still show Heffy.
    #[test]
    fn empty_buffers_and_read_errors_never_keep_a_stale_frame() {
        let mut last = Some(Bgra::black(2, 2));
        let mut at = Some(50);
        // No change: the last frame stays across an empty buffer/read error.
        assert!(keep_if_fresh(&mut last, &mut at, None));
        assert!(last.is_some());
        // The frame predates the change: it is dropped.
        assert!(!keep_if_fresh(&mut last, &mut at, Some(100)));
        assert!(last.is_none(), "stale frame dropped");
        // A frame composed after the change may stay.
        let mut last = Some(Bgra::black(2, 2));
        let mut at = Some(150);
        assert!(keep_if_fresh(&mut last, &mut at, Some(100)));
        assert!(last.is_some(), "fresh frame is kept");
        // The same frame at the exact change tick is not proven fresh.
        assert!(!keep_if_fresh(&mut last, &mut at, Some(150)));
        assert!(last.is_none());
        // Unknown timestamp with a required change is dropped too.
        let mut last = Some(Bgra::black(2, 2));
        let mut at = None;
        assert!(!keep_if_fresh(&mut last, &mut at, Some(1)));
        assert!(last.is_none());
    }

    /// The compositor timestamp clock is QPC in 100 ns units; mapping an
    /// Instant to it must not go backwards and must track wall time.
    #[test]
    fn the_compositor_clock_maps_instants_forward() {
        let clock = Clock::new().expect("QueryPerformanceCounter");
        let now = Instant::now();
        let a = clock.at(now).expect("QPC now");
        let b = clock.at(now + Duration::from_millis(25)).expect("QPC later");
        assert!(b > a, "{a} < {b}");
        let d = b - a;
        assert!((240_000..=260_000).contains(&d), "25 ms in 100 ns ticks: {d}");
        // A moment before the anchor maps before it (signed delta).
        let earlier = clock.at(now - Duration::from_millis(10)).expect("QPC earlier");
        assert!(earlier < a, "{earlier} < {a}");
    }
}
