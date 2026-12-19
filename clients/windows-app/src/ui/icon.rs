//! The Heffy mark (the paper plane of `companions/mark.json`) as window and
//! tray icons, rasterized at the exact pixel size Windows asks for (16 px
//! tray at 100 %, 24 at 150 %, 32 for Alt-Tab...), so it is crisp at every
//! DPI. build.rs draws the exe's .ico from the same shapes and code
//! (`companion/raster.rs`).

#[cfg(windows)]
pub use imp::*;

#[cfg(windows)]
mod imp {
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject, HBITMAP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

    /// The mark as an icon of `size` pixels. The caller owns it (DestroyIcon).
    pub fn mark_icon(size: u32) -> Option<HICON> {
        icon_px(size, crate::companion::mark_bgra(size))
    }

    /// The tray's mark with the red dot: the microphone is open for the
    /// wake word (S20). The caller owns it (DestroyIcon).
    pub fn listening_icon(size: u32) -> Option<HICON> {
        icon_px(size, crate::companion::mark_bgra_listening(size))
    }

    fn icon_px(size: u32, px: Vec<u8>) -> Option<HICON> {
        if px.len() != (size * size * 4) as usize {
            return None;
        }
        unsafe {
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size as i32,
                    biHeight: -(size as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let color: HBITMAP = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
            let mask = CreateBitmap(size as i32, size as i32, 1, 1, None);
            let info = ICONINFO {
                fIcon: true.into(),
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: color,
            };
            let icon = CreateIconIndirect(&info).ok();
            let _ = DeleteObject(color.into());
            let _ = DeleteObject(mask.into());
            icon
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::companion::{mark_bgra, mark_bgra_listening};

    #[test]
    fn the_tray_dot_leaves_the_plane_untouched() {
        for size in [16u32, 20, 24, 32, 48] {
            let plain = mark_bgra(size);
            let on = mark_bgra_listening(size);
            // Pixels well away from the dot are the same in both.
            for y in size / 2..size {
                for x in 0..size / 2 {
                    let o = ((y * size + x) * 4) as usize;
                    assert_eq!(plain[o..o + 4], on[o..o + 4], "({x}, {y}) at {size}");
                }
            }
        }
    }

    #[test]
    fn edges_are_antialiased_and_the_colours_are_heffy_cobalt_and_paper() {
        let px = mark_bgra(32);
        let partial = px.chunks(4).filter(|p| p[3] > 0 && p[3] < 255).count();
        assert!(partial > 20, "soft edges, not jaggies ({partial})");
        let solid: Vec<&[u8]> = px.chunks(4).filter(|p| p[3] == 255).collect();
        // Cobalt wings (blue well above red) and the paper-white spine.
        assert!(solid.iter().any(|p| p[0] > 200 && p[2] < 140), "cobalt");
        assert!(solid.iter().any(|p| p[0] > 200 && p[1] > 200 && p[2] > 200), "paper");
        // The dark ink outline (#171A33), so the mark reads on a light taskbar.
        assert!(solid.iter().any(|p| p[0] < 90 && p[1] < 60 && p[2] < 60), "ink outline");
    }
}
