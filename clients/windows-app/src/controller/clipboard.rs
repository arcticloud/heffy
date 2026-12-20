//! `copy X Y W H`: the picture the brain cut from the frame it was sent
//! (`image.png` on the command, protocol `CommandItem`) goes on the Windows
//! clipboard, as a bitmap (CF_DIB) every app pastes and as "PNG" for the
//! apps that prefer it. "Screenshot" by voice is this line over the whole
//! frame, so what lands on the clipboard is exactly what Heffy saw, password
//! fields already blacked out by the capture.
//!
//! The line is handled by the app's line hook (core `LineHook`), always
//! installed. The hook runs before the session's own mode check, so the
//! line runs that check first (`LineContext::may_act`): a dry run, Guide,
//! Background with no app or Drive without consent never touch the
//! clipboard, whatever mode the brain put on the line.
//!
//! The picture stays on this computer: it is marked for neither the
//! clipboard history (Win+V) nor the cloud clipboard that syncs to the
//! person's other devices (`CanIncludeInClipboardHistory` and
//! `CanUploadToCloudClipboard`, both 0).

use heffy_client_core::protocol::{Mode, WireCommand};
use heffy_client_core::session::{LineContext, LineHook};
use serde_json::{Value, json};

/// The brain cuts at most a whole frame; this bounds a bad message.
pub const MAX_PNG_BYTES: usize = 40 * 1024 * 1024;
pub const MAX_SIDE: u32 = 16_384;

pub fn is_copy_line(line: &str) -> bool {
    line.split_whitespace()
        .next()
        .is_some_and(|v| v.eq_ignore_ascii_case("copy"))
}

/// Standard base64 (the brain's `base64.b64encode`), padding optional.
pub fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\r' | b'\n' => continue,
            _ => return Err("bad_command: the picture is not base64".into()),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

/// CF_DIB bytes for top-down BGRA rows: a BITMAPINFOHEADER (bottom-up, 32
/// bits, BI_RGB) and the rows from the last one up.
pub fn dib(width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
    let stride = width as usize * 4;
    let mut out = Vec::with_capacity(40 + bgra.len());
    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes()); // > 0: bottom-up
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bits
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(bgra.len() as u32).to_le_bytes());
    out.extend_from_slice(&[0; 16]); // resolution, colours
    for row in bgra.chunks(stride).rev() {
        out.extend_from_slice(row);
    }
    out
}

/// The clipboard formats a `copy` line sets, in order: the bitmap, the PNG,
/// and the two marks that keep a screenshot out of the clipboard history
/// and the cloud clipboard. A format Windows did not register (0) is left out.
#[derive(Clone, Copy, Debug)]
pub struct Formats {
    pub png: u32,
    pub history: u32,
    pub cloud: u32,
}

pub const CF_DIB: u32 = 8;
const NO: [u8; 4] = 0u32.to_le_bytes();

pub fn items<'a>(dib: &'a [u8], png: &'a [u8], f: Formats) -> Vec<(u32, &'a [u8])> {
    [(CF_DIB, dib), (f.png, png), (f.history, &NO[..]), (f.cloud, &NO[..])]
        .into_iter()
        .filter(|(format, _)| *format != 0)
        .collect()
}

/// The result of a `copy` line for the brain.
pub fn run(c: &WireCommand, ctx: &LineContext) -> Result<Value, String> {
    ctx.may_act(c.mode)?;
    if ctx.session_mode == Mode::DryRun || c.mode.is_none_or(|m| m == Mode::DryRun) {
        return Ok(json!({"via": "dry-run", "planned": ["copy the picture to the clipboard"]}));
    }
    let image = c.image.as_ref().ok_or("bad_command: copy came without its picture")?;
    if image.png.len() > MAX_PNG_BYTES / 3 * 4 + 4 {
        return Err("bad_command: the picture is too large".into());
    }
    let png = b64_decode(&image.png)?;
    let (w, h) = imp::copy_png(&png)?;
    Ok(json!({"via": "clipboard", "width": w, "height": h}))
}

/// Handles `copy` lines, then hands every other line to `inner` (drawing).
pub fn hook(mut inner: Option<LineHook>) -> LineHook {
    Box::new(
        move |c: &WireCommand, ctx: &LineContext| -> Option<Result<Value, String>> {
            if is_copy_line(&c.line) {
                return Some(run(c, ctx));
            }
            inner.as_mut().and_then(|h| h(c, ctx))
        },
    )
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
        WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
    };
    use windows::core::w;

    /// PNG bytes to (width, height, top-down BGRA rows), with WIC.
    pub fn decode(png: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
        let err = |what: &'static str| move |e: windows::core::Error| format!("bad_command: the picture ({what}: {e})");
        // SAFETY: COM calls with valid pointers; `png` outlives the stream,
        // which is dropped before this returns.
        unsafe {
            // The session thread may not have COM yet; a thread that has it
            // in another model keeps it (WIC works in both).
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let f: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(err("factory"))?;
            let stream = f.CreateStream().map_err(err("stream"))?;
            stream.InitializeFromMemory(png).map_err(err("stream"))?;
            let d = f
                .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
                .map_err(err("decoder"))?;
            let frame = d.GetFrame(0).map_err(err("frame"))?;
            let (mut w, mut h) = (0u32, 0u32);
            frame.GetSize(&mut w, &mut h).map_err(err("size"))?;
            if w == 0 || h == 0 || w > super::MAX_SIDE || h > super::MAX_SIDE {
                return Err("bad_command: the picture has no size or is too large".into());
            }
            let conv = f.CreateFormatConverter().map_err(err("converter"))?;
            conv.Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(err("converter"))?;
            let stride = w * 4;
            let mut buf = vec![0u8; stride as usize * h as usize];
            conv.CopyPixels(std::ptr::null(), stride, &mut buf)
                .map_err(err("pixels"))?;
            Ok((w, h, buf))
        }
    }

    fn global(bytes: &[u8]) -> Result<HGLOBAL, String> {
        // SAFETY: a fresh movable block of `bytes.len()`, written while locked.
        unsafe {
            let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(|e| format!("clipboard: {e}"))?;
            let dst = GlobalLock(mem) as *mut u8;
            if dst.is_null() {
                let _ = GlobalFree(Some(mem));
                return Err("clipboard: no memory".into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
            let _ = GlobalUnlock(mem);
            Ok(mem)
        }
    }

    pub fn copy_png(png: &[u8]) -> Result<(u32, u32), String> {
        let (w, h, bgra) = decode(png)?;
        let dib = super::dib(w, h, &bgra);
        // SAFETY: the standard clipboard sequence, owned by a hidden
        // message-only window of this thread (with no owner, EmptyClipboard
        // leaves the clipboard to nobody and SetClipboardData may fail); a
        // block the clipboard did not take is freed here.
        unsafe {
            let formats = super::Formats {
                png: RegisterClipboardFormatW(w!("PNG")),
                history: RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")),
                cloud: RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")),
            };
            let owner = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                None,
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
            .map_err(|e| format!("clipboard: no window to own it ({e})"))?;
            let mut opened = false;
            for _ in 0..10 {
                // Another app may hold the clipboard for a moment.
                if OpenClipboard(Some(owner)).is_ok() {
                    opened = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            if !opened {
                let _ = DestroyWindow(owner);
                return Err("clipboard_busy: another app is using the clipboard".into());
            }
            let result = (|| -> Result<(), String> {
                EmptyClipboard().map_err(|e| format!("clipboard: {e}"))?;
                for (format, bytes) in super::items(&dib, png, formats) {
                    let mem = global(bytes)?;
                    if let Err(e) = SetClipboardData(format, Some(HANDLE(mem.0))) {
                        let _ = GlobalFree(Some(mem));
                        return Err(format!("clipboard: {e}"));
                    }
                }
                Ok(())
            })();
            if result.is_err() {
                // Half a picture (a bitmap with no "keep out of the cloud"
                // mark) is worse than none: the clipboard is left empty and
                // the task says it failed.
                let _ = EmptyClipboard();
            }
            let _ = CloseClipboard();
            let _ = DestroyWindow(owner);
            result
                .map(|()| (w, h))
                .map_err(|e| format!("{e}; the clipboard is now empty"))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn copy_png(_: &[u8]) -> Result<(u32, u32), String> {
        Err("bad_command: the clipboard is Windows only here".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use heffy_client_core::protocol::CopyImage;

    fn ctx(mode: Mode, drive_consent: bool, bound: bool) -> LineContext {
        LineContext {
            mapping: None,
            element: None,
            session_mode: mode,
            drive_consent,
            bound,
        }
    }

    fn cmd(line: &str, mode: Option<Mode>, image: Option<&str>) -> WireCommand {
        WireCommand {
            cmd_id: "c1".into(),
            line: line.into(),
            seq: Some(1),
            frame_seq: Some(1),
            mode,
            target: None,
            element: None,
            image: image.map(|png| CopyImage {
                png: png.into(),
                width: Some(2),
                height: Some(1),
            }),

            launch: None,
            task_id: None,
            step_id: None,
            retry: None,
            attempt: None,
            recording: None,
        }
    }

    #[test]
    fn base64_decodes_like_python() {
        assert_eq!(b64_decode("").unwrap(), b"");
        assert_eq!(b64_decode("Zg==").unwrap(), b"f");
        assert_eq!(b64_decode("Zm8=").unwrap(), b"fo");
        assert_eq!(b64_decode("Zm9v").unwrap(), b"foo");
        assert_eq!(b64_decode("+/8=").unwrap(), [0xfb, 0xff]);
        assert!(b64_decode("Zm9v!").is_err());
    }

    #[test]
    fn the_bitmap_is_bottom_up_32_bit() {
        // Two rows of one pixel: blue on top, red below.
        let d = dib(1, 2, &[255, 0, 0, 255, 0, 0, 255, 255]);
        assert_eq!(d.len(), 40 + 8);
        assert_eq!(&d[0..4], &40u32.to_le_bytes());
        assert_eq!(&d[8..12], &2i32.to_le_bytes());
        assert_eq!(&d[14..16], &32u16.to_le_bytes());
        assert_eq!(&d[40..44], &[0, 0, 255, 255], "the bottom row comes first");
    }

    #[test]
    fn a_dry_run_copies_nothing_and_a_copy_without_its_picture_is_refused() {
        let drive = ctx(Mode::Drive, true, false);
        let ok = run(
            &cmd("copy 0 0 2 1", Some(Mode::DryRun), None),
            &ctx(Mode::DryRun, false, false),
        )
        .unwrap();
        assert_eq!(ok["via"], "dry-run");
        let e = run(&cmd("copy 0 0 2 1", Some(Mode::Drive), None), &drive).unwrap_err();
        assert!(e.starts_with("bad_command"), "{e}");
        let e = run(&cmd("copy 0 0 2 1", Some(Mode::Drive), Some("not base64!")), &drive).unwrap_err();
        assert!(e.starts_with("bad_command"), "{e}");
        assert!(is_copy_line("COPY 1 2 3 4") && !is_copy_line("copyright") && !is_copy_line("type copy"));
    }

    #[test]
    fn a_copy_runs_only_where_the_session_mode_lets_it_act() {
        // The person switched to a dry run while a Drive task still runs: the
        // brain's line says drive, the session says no, nothing is written.
        let picture = Some("iVBORw0KGgo=");
        let e = run(
            &cmd("copy 0 0 2 1", Some(Mode::Drive), picture),
            &ctx(Mode::DryRun, true, true),
        )
        .unwrap_err();
        assert!(e.contains("dry-run session"), "{e}");
        let e = run(
            &cmd("copy 0 0 2 1", Some(Mode::Guide), picture),
            &ctx(Mode::Guide, true, true),
        )
        .unwrap_err();
        assert!(e.contains("guide"), "{e}");
        let e = run(
            &cmd("copy 0 0 2 1", Some(Mode::Background), picture),
            &ctx(Mode::Background, true, false),
        )
        .unwrap_err();
        assert_eq!(e, "no_target_app");
        let e = run(
            &cmd("copy 0 0 2 1", Some(Mode::Drive), picture),
            &ctx(Mode::Drive, false, false),
        )
        .unwrap_err();
        assert!(e.contains("consent"), "{e}");
        // A dry-run session reports the copy and writes nothing.
        let ok = run(&cmd("copy 0 0 2 1", None, picture), &ctx(Mode::DryRun, false, false)).unwrap();
        assert_eq!(ok["via"], "dry-run");
    }

    #[test]
    fn the_picture_is_kept_out_of_the_clipboard_history_and_the_cloud() {
        let f = Formats {
            png: 0xC001,
            history: 0xC002,
            cloud: 0xC003,
        };
        let got = items(b"dib", b"png", f);
        assert_eq!(got[0], (CF_DIB, &b"dib"[..]), "the bitmap first");
        assert_eq!(got[1], (0xC001, &b"png"[..]));
        assert!(
            got.contains(&(0xC002, &[0u8, 0, 0, 0][..])),
            "CanIncludeInClipboardHistory = 0"
        );
        assert!(
            got.contains(&(0xC003, &[0u8, 0, 0, 0][..])),
            "CanUploadToCloudClipboard = 0"
        );
        // A format Windows did not register is left out, never set as 0.
        let got = items(
            b"dib",
            b"png",
            Formats {
                png: 0xC001,
                history: 0,
                cloud: 0xC003,
            },
        );
        assert_eq!(got.len(), 3);
    }

    #[cfg(windows)]
    #[test]
    fn wic_decodes_the_png_the_brain_sends() {
        // A 2x1 PNG (red, then blue) as Pillow writes it; decoded only,
        // never put on this computer's clipboard.
        let png = b64_decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAAD0lEQVR4nGP4z8DAwPAfAAcAAf9+CLHQAAAAAElFTkSuQmCC",
        )
        .unwrap();
        let (w, h, bgra) = imp::decode(&png).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(bgra, vec![0, 0, 255, 255, 255, 0, 0, 255]);
    }
}
