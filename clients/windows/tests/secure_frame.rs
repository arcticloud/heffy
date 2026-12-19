//! Password fields are black in the frames that leave the client (M3): the
//! fixture's password field is focused, a full-screen and a Private-mode
//! frame are captured, decoded, and the field's pixels checked. Shows the
//! fixture window, so it runs only with HEFFY_WINDOWS_E2E=1.
#![cfg(windows)]

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use heffy_client_core::backend::{Capture, Frame};
use heffy_client_core::privacy::{self, CaptureScope, TargetBinding};
use heffy_windows::win::capture::WinCapture;
use heffy_windows::{win, winlist};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::{GetDlgItem, GetWindowRect};

const NAME_ID: i32 = 1;
const PASSWORD_ID: i32 = 2;

struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn fixture() -> (Proc, TargetBinding, HWND) {
    let mut child = Proc(
        Command::new(env!("CARGO_BIN_EXE_heffy-fixture"))
            .arg("--topmost")
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the fixture"),
    );
    let pid = child.0.id();
    let out = child.0.stdout.take().unwrap();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for _ in std::io::BufReader::new(out).lines() {}
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(start_time) = win::probe::start_time(pid) {
            let t = TargetBinding { pid, start_time };
            if let Some((h, _)) = winlist::paint_order(&win::probe::windows(), t).last() {
                return (child, t, win::probe::hwnd(*h));
            }
        }
        assert!(Instant::now() < deadline, "no fixture window");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn control_rect(window: HWND, id: i32) -> [f64; 4] {
    let mut r = RECT::default();
    // SAFETY: a child of the fixture's window; a valid out pointer.
    unsafe {
        GetWindowRect(GetDlgItem(Some(window), id).unwrap(), &mut r).unwrap();
    }
    [
        r.left as f64,
        r.top as f64,
        (r.right - r.left) as f64,
        (r.bottom - r.top) as f64,
    ]
}

fn focus_control(window: HWND, id: i32) {
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
    // SAFETY: UIA client calls on this thread, on a child of the fixture.
    unsafe {
        let child = GetDlgItem(Some(window), id).unwrap();
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        uia.ElementFromHandle(child).unwrap().SetFocus().unwrap();
    }
    std::thread::sleep(Duration::from_millis(400));
}

/// The JPEG back to BGRA pixels, with WIC.
fn decode(jpeg: &[u8]) -> (u32, u32, Vec<u8>) {
    let path = std::env::temp_dir().join(format!("heffy-secure-{}.jpg", std::process::id()));
    std::fs::write(&path, jpeg).unwrap();
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: WIC calls on this thread (COM initialized by win::init).
    let out = unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        let d = f
            .CreateDecoderFromFilename(
                windows::core::PCWSTR(wide.as_ptr()),
                None,
                windows::Win32::Foundation::GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .unwrap();
        let frame = d.GetFrame(0).unwrap();
        let conv = f.CreateFormatConverter().unwrap();
        conv.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .unwrap();
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).unwrap();
        let mut px = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut px).unwrap();
        (w, h, px)
    };
    let _ = std::fs::remove_file(&path);
    out
}

/// Mean brightness of the frame pixels inside global `rect` (shrunk by a
/// few pixels for JPEG edges), for a frame of `region` scaled to `w`.
fn mean_inside(frame: &Frame, region: [f64; 4], rect: [f64; 4]) -> f64 {
    let (w, h, px) = decode(&frame.jpeg);
    assert_eq!((w, h), (frame.width, frame.height));
    let s = w as f64 / region[2];
    let x0 = ((rect[0] - region[0]) * s + 4.0) as u32;
    let y0 = ((rect[1] - region[1]) * s + 4.0) as u32;
    let x1 = ((rect[0] + rect[2] - region[0]) * s - 4.0) as u32;
    let y1 = ((rect[1] + rect[3] - region[1]) * s - 4.0) as u32;
    assert!(
        x1 > x0 && y1 > y0 && x1 <= w && y1 <= h,
        "the field is inside the frame"
    );
    let (mut sum, mut n) = (0u64, 0u64);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * w + x) * 4) as usize;
            sum += px[i] as u64 + px[i + 1] as u64 + px[i + 2] as u64;
            n += 3;
        }
    }
    sum as f64 / n as f64
}

#[test]
fn the_focused_password_field_is_black_in_every_frame() {
    if std::env::var("HEFFY_WINDOWS_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: set HEFFY_WINDOWS_E2E=1 (shows the fixture window)");
        return;
    }
    win::init().unwrap();
    let (_fx, target, window) = fixture();
    focus_control(window, PASSWORD_ID);
    let password = control_rect(window, PASSWORD_ID);
    let name = control_rect(window, NAME_ID);

    // Full screen: the monitor the fixture is on.
    let mut cap = WinCapture::new(None).unwrap();
    cap.refresh();
    let display = cap
        .displays()
        .iter()
        .find(|d| {
            password[0] >= d.origin[0]
                && password[1] >= d.origin[1]
                && password[0] < d.origin[0] + d.width_pt
                && password[1] < d.origin[1] + d.height_pt
        })
        .map(|d| d.id)
        .expect("the fixture's monitor");
    let bounds = cap.display_bounds(display).unwrap();
    let plan = privacy::plan_capture(&CaptureScope::FullScreen { display }, bounds, &cap.windows()).unwrap();
    // The first frames of a new capture can be empty while Windows starts it.
    let mut frame = cap.grab(display, &plan);
    for _ in 0..10 {
        if frame.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
        frame = cap.grab(display, &plan);
    }
    let frame = frame.expect("a full-screen frame");
    let (pw, nm) = (
        mean_inside(&frame, plan.region, password),
        mean_inside(&frame, plan.region, name),
    );
    println!("full screen: password field mean {pw:.1}, name field mean {nm:.1} (0 black, 255 white)");
    assert!(pw < 12.0, "the password field is black: {pw}");
    assert!(nm > 150.0, "the plain field is not: {nm}");

    // Private mode on the fixture.
    let mut cap = WinCapture::new(Some(target)).unwrap();
    let scope = CaptureScope::Private {
        display,
        binding: target,
        name: "heffy-fixture".into(),
    };
    let plan = privacy::plan_capture(&scope, bounds, &cap.windows()).unwrap();
    let mut frame = cap.grab(display, &plan);
    for _ in 0..10 {
        if frame.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
        frame = cap.grab(display, &plan);
    }
    let frame = frame.expect("a Private-mode frame");
    let (pw, nm) = (
        mean_inside(&frame, plan.region, password),
        mean_inside(&frame, plan.region, name),
    );
    println!("private: password field mean {pw:.1}, name field mean {nm:.1}");
    assert!(pw < 12.0, "the password field is black: {pw}");
    assert!(nm > 150.0, "the plain field is not: {nm}");

    // Focus moved to the plain field: the password field is still found by
    // the background scan and stays black.
    focus_control(window, NAME_ID);
    std::thread::sleep(Duration::from_millis(800));
    let mut frame = cap.grab(display, &plan).expect("a frame");
    // Let the scan of this app land, then take the frame that uses it.
    for _ in 0..10 {
        let pw = mean_inside(&frame, plan.region, password);
        if pw < 12.0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
        frame = cap.grab(display, &plan).expect("a frame");
    }
    let pw = mean_inside(&frame, plan.region, password);
    println!("private, focus on the name field: password field mean {pw:.1}");
    assert!(pw < 12.0, "the unfocused password field is black too: {pw}");
}
