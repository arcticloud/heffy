//! Direct2D + DirectWrite drawing of one overlay frame into a premultiplied
//! DirectComposition swap chain. One device for every monitor. The device
//! context works in pixels (96 DPI); each element sets a transform that maps
//! its points to pixels at the DPI of the monitor it belongs to, so text and
//! strokes are rasterised at device resolution (crisp at 150 %, 200 %).

use super::anim::{Rect, Vec2, polyline};
use super::draw::{self, Block, Item, Shape};
use super::layout::{self, BubbleLayout, ConfirmHome, ConfirmPill, Measure, StatusPill, TopPill};
use super::model::{ConfirmButton, Model, TopButton};
use super::theme::{Font, Palette, Rgba};
use crate::companion::{self, Cap, Companion, Join, Seg};
use crate::contracts::BuddyState;
use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{HSTRING, Interface, Result};

/// `windows_numerics` types are not re-exported by `windows`; they are
/// plain `repr(C)` f32 structs, built here from arrays.
macro_rules! v2 {
    ($x:expr, $y:expr) => {{
        #[allow(unused_unsafe, clippy::missing_transmute_annotations)]
        let v = unsafe { core::mem::transmute::<[f32; 2], _>([$x as f32, $y as f32]) };
        v
    }};
}

/// 3x2 affine matrix, row-vector convention like D2D: [m11 m12 m21 m22 dx dy].
pub type Mat = [f32; 6];
pub const IDENTITY: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `a` then `b`.
pub fn mat_mul(a: Mat, b: Mat) -> Mat {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}
pub fn translate(x: f64, y: f64) -> Mat {
    [1.0, 0.0, 0.0, 1.0, x as f32, y as f32]
}
pub fn scale(s: f64) -> Mat {
    [s as f32, 0.0, 0.0, s as f32, 0.0, 0.0]
}
pub fn rotate(deg: f64) -> Mat {
    let (s, c) = deg.to_radians().sin_cos();
    [c as f32, s as f32, -s as f32, c as f32, 0.0, 0.0]
}

fn col(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}
fn col_of(c: companion::Colour) -> Rgba {
    Rgba {
        r: c[0],
        g: c[1],
        b: c[2],
        a: c[3],
    }
}

/// Asset units to points around the hotspot, then to pixels at `s` px per
/// pt, with the model's flight tilt, flight scale, mirror and shake; the
/// hotspot lands on the origin (translate to `model.tip` after).
pub fn figure_place(m: &Model, s: f64) -> Mat {
    let c = m.companion;
    let k = c.pt_per_unit() * m.pose_scale;
    let flip = if m.flip.abs() < 0.02 {
        0.02f64.copysign(m.flip)
    } else {
        m.flip
    };
    mat_mul(
        mat_mul(
            mat_mul(
                translate(-c.hotspot.0, -c.hotspot.1),
                [(k * flip) as f32, 0.0, 0.0, k as f32, 0.0, 0.0],
            ),
            rotate(m.tilt),
        ),
        mat_mul(translate(m.shake, 0.0), scale(s)),
    )
}

fn rf(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x as f32,
        top: r.y as f32,
        right: r.right() as f32,
        bottom: r.bottom() as f32,
    }
}

/// One monitor's swap chain and composition objects.
pub struct Target {
    pub swapchain: IDXGISwapChain1,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
}

struct Cached {
    layout: IDWriteTextLayout,
    w: f64,
    h: f64,
}

/// The layout cache's budget: what its strings and DirectWrite layouts
/// take, about (UTF-8 key + UTF-16 text + glyph data per character).
const CACHE_BYTES: usize = 4 << 20;
const CACHE_ENTRIES: usize = 400;
const BYTES_PER_CHAR: usize = 24;
/// No text is laid out longer than this: the bubble shows a few lines of
/// it, and a model's 8 MB reply must not become an 8 MB layout.
pub const MAX_LAYOUT_CHARS: usize = 2000;

/// DirectWrite formats and a cache of laid-out strings (points).
pub struct Text {
    dwrite: IDWriteFactory,
    family: HSTRING,
    mono_family: HSTRING,
    /// The app's own faces (`fonts.rs`), loaded from memory; None when this
    /// Windows cannot (before Windows 10 1703): the system face is used.
    own: Option<(IDWriteFontCollection, IDWriteInMemoryFontFileLoader)>,
    /// Why `own` is None.
    pub own_error: Option<String>,
    formats: RefCell<HashMap<(Font, bool), IDWriteTextFormat>>,
    cache: RefCell<HashMap<(String, Font, u32, usize), Cached>>,
    cache_bytes: std::cell::Cell<usize>,
}

impl Text {
    fn new() -> Result<Text> {
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let has = |name: &str| -> bool {
            unsafe {
                let mut fc: Option<IDWriteFontCollection> = None;
                if dwrite.GetSystemFontCollection(&mut fc, false).is_err() {
                    return false;
                }
                let Some(fc) = fc else { return false };
                let (mut i, mut ok) = (0u32, windows::core::BOOL(0));
                fc.FindFamilyName(&HSTRING::from(name), &mut i, &mut ok).is_ok() && ok.as_bool()
            }
        };
        let family = ["Segoe UI Variable Text", "Segoe UI"]
            .into_iter()
            .find(|f| has(f))
            .unwrap_or("Segoe UI");
        let mono = ["Cascadia Mono", "Consolas"]
            .into_iter()
            .find(|f| has(f))
            .unwrap_or("Consolas");
        let (own, own_error) = match own_fonts(&dwrite) {
            Ok(c) => (Some(c), None),
            Err(e) => (None, Some(e.to_string())),
        };
        Ok(Text {
            dwrite,
            family: family.into(),
            mono_family: mono.into(),
            own,
            own_error,
            formats: RefCell::new(HashMap::new()),
            cache: RefCell::new(HashMap::new()),
            cache_bytes: std::cell::Cell::new(0),
        })
    }

    fn format(&self, font: Font, single: bool) -> Result<IDWriteTextFormat> {
        if let Some(f) = self.formats.borrow().get(&(font, single)) {
            return Ok(f.clone());
        }
        let own = font.choice().family().zip(self.own.as_ref());
        let fam = match own {
            Some((name, _)) => HSTRING::from(name),
            None if font.mono() => self.mono_family.clone(),
            None => self.family.clone(),
        };
        let f = unsafe {
            self.dwrite.CreateTextFormat(
                &fam,
                own.map(|(_, (c, _))| c),
                DWRITE_FONT_WEIGHT(font.weight()),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font.size(),
                &HSTRING::from("en-us"),
            )?
        };
        unsafe {
            if single {
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            } else {
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            }
            let sign = self.dwrite.CreateEllipsisTrimmingSign(&f)?;
            let trim = DWRITE_TRIMMING {
                granularity: if single {
                    DWRITE_TRIMMING_GRANULARITY_CHARACTER
                } else {
                    DWRITE_TRIMMING_GRANULARITY_WORD
                },
                delimiter: 0,
                delimiterCount: 0,
            };
            f.SetTrimming(&trim, &sign)?;
        }
        self.formats.borrow_mut().insert((font, single), f.clone());
        Ok(f)
    }

    /// Laid-out text: wrapped at `max_w`, at most `max_lines` lines (1 = one
    /// line cut with an ellipsis).
    fn layout(&self, text: &str, font: Font, max_w: f64, max_lines: usize) -> Result<(IDWriteTextLayout, f64, f64)> {
        let capped;
        let text = if text.len() > MAX_LAYOUT_CHARS {
            capped = super::model::cap_text(text, MAX_LAYOUT_CHARS, false);
            capped.as_str()
        } else {
            text
        };
        let max_w = if max_w.is_finite() {
            max_w.clamp(1.0, 100_000.0)
        } else {
            1.0
        };
        let key = (text.to_string(), font, (max_w * 4.0) as u32, max_lines);
        if let Some(c) = self.cache.borrow().get(&key) {
            return Ok((c.layout.clone(), c.w, c.h));
        }
        let single = max_lines <= 1;
        let fmt = self.format(font, single)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe { self.dwrite.CreateTextLayout(&wide, &fmt, max_w as f32, 10_000.0)? };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut m)? };
        let mut h = m.height as f64;
        if !single && m.lineCount as usize > max_lines {
            h = h * max_lines as f64 / m.lineCount as f64;
            unsafe { layout.SetMaxHeight(h as f32 + 0.5)? };
        }
        let w = (m.width as f64).min(max_w);
        let mut cache = self.cache.borrow_mut();
        let cost = text.len() * BYTES_PER_CHAR + 256;
        if cache.len() >= CACHE_ENTRIES || self.cache_bytes.get() + cost > CACHE_BYTES {
            cache.clear();
            self.cache_bytes.set(0);
        }
        self.cache_bytes.set(self.cache_bytes.get() + cost);
        cache.insert(
            key,
            Cached {
                layout: layout.clone(),
                w,
                h,
            },
        );
        Ok((layout, w, h))
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        if let Some((_, loader)) = &self.own {
            let _ = unsafe { self.dwrite.UnregisterFontFileLoader(loader) };
        }
    }
}

/// The app's own faces as a private font collection, from the bytes built
/// into the exe: nothing is installed and no file is opened. Each variable
/// font brings its named weights (Regular, SemiBold, ...) as faces.
fn own_fonts(dwrite: &IDWriteFactory) -> Result<(IDWriteFontCollection, IDWriteInMemoryFontFileLoader)> {
    unsafe {
        let f5: IDWriteFactory5 = dwrite.cast()?;
        let loader = f5.CreateInMemoryFontFileLoader()?;
        f5.RegisterFontFileLoader(&loader)?;
        let built = (|| {
            let builder: IDWriteFontSetBuilder1 = f5.CreateFontSetBuilder()?.cast()?;
            for f in &super::fonts::FILES {
                // No owner object: DirectWrite keeps its own copy.
                let file = loader.CreateInMemoryFontFileReference(
                    &f5,
                    f.bytes.as_ptr() as *const _,
                    f.bytes.len() as u32,
                    None,
                )?;
                builder.AddFontFile(&file)?;
            }
            let set = builder.CreateFontSet()?;
            let coll: IDWriteFontCollection1 = f5.CreateFontCollectionFromFontSet(&set)?;
            coll.cast::<IDWriteFontCollection>()
        })();
        match built {
            Ok(c) => Ok((c, loader)),
            Err(e) => {
                let _ = f5.UnregisterFontFileLoader(&loader);
                Err(e)
            }
        }
    }
}

impl Measure for Text {
    fn measure(&self, text: &str, font: Font, max_w: f64, max_lines: usize) -> (f64, f64) {
        self.layout(text, font, max_w, max_lines)
            .map(|(_, w, h)| (w.ceil(), h.ceil()))
            .unwrap_or((0.0, 0.0))
    }
}

/// Everything laid out once per frame, drawn on every monitor it touches.
pub struct Scene<'a> {
    pub model: &'a Model,
    pub pal: Palette,
    /// Body centre, px, and the companion's px-per-pt.
    pub center: Vec2,
    pub s: f64,
    pub pill: Option<StatusPill>,
    /// Laid out relative to `home`, not to the companion (S14a).
    pub confirm: Option<ConfirmPill>,
    pub home: ConfirmHome,
    /// The compact top status pill, its monitor and scale (UX-3b).
    pub top: Option<TopPill>,
    pub top_mon: Rect,
    pub top_s: f64,
    pub top_alpha: f32,
    pub top_hover: Option<TopButton>,
    pub bubble: Option<BubbleLayout>,
    pub hover: Option<ConfirmButton>,
    pub pointer: Vec2,
    /// Monitors (px rect, px per pt) for placing labels and cards.
    pub monitors: Vec<(Rect, f64)>,
    pub time: f64,
}

impl Scene<'_> {
    pub fn monitor_of(&self, p: Vec2) -> (Rect, f64) {
        self.monitors
            .iter()
            .find(|(r, _)| r.contains(p))
            .copied()
            .or_else(|| {
                self.monitors.iter().copied().min_by(|a, b| {
                    a.0.center()
                        .dist(p)
                        .partial_cmp(&b.0.center().dist(p))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
            })
            .unwrap_or((Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.0))
    }

    /// Pixels the companion group (body, pill, bubble) may cover.
    pub fn group_bounds(&self) -> Rect {
        let s = self.s;
        Rect::new(
            self.center.x - 440.0 * s,
            self.center.y - 120.0 * s,
            880.0 * s,
            240.0 * s,
        )
    }

    /// Global px rect of everything the companion draws where it rests.
    pub fn companion_px(&self) -> Option<Rect> {
        self.model
            .visible
            .then(|| self.model.rest_extent(self.monitor_of(self.model.rest_point()).1))
    }

    fn answer_anchor(&self) -> Vec2 {
        if self.model.visible && !self.model.follow {
            self.model.tip
        } else {
            self.pointer
        }
    }

    /// Global px rects of the question pill, its No (only beside a question
    /// that fits) and its primary button (Yes, or "Open the panel").
    pub fn confirm_px(&self) -> Option<(Rect, Option<Rect>, Rect)> {
        let c = self.confirm.as_ref()?;
        let h = &self.home;
        Some((h.to_px(c.rect), c.no.map(|r| h.to_px(r)), h.to_px(c.yes)))
    }

    /// Global px rects of the compact top status pill and its Stop button.
    pub fn top_px(&self) -> Option<(Rect, Rect)> {
        let t = self.top.as_ref()?;
        let (mon, s) = (self.top_mon, self.top_s);
        let at = |r: Rect| Rect::new(mon.x + r.x * s, mon.y + r.y * s, r.w * s, r.h * s);
        Some((at(t.rect), at(t.stop)))
    }

    /// Global px rect of a group-space (pt from the body centre) rect.
    pub fn to_px(&self, r: Rect) -> Rect {
        Rect::new(
            self.center.x + r.x * self.s,
            self.center.y + r.y * self.s,
            r.w * self.s,
            r.h * self.s,
        )
    }
}

pub struct Gfx {
    pub d3d: ID3D11Device,
    dxgi_factory: IDXGIFactory2,
    factory: ID2D1Factory1,
    dc: ID2D1DeviceContext,
    pub dcomp: IDCompositionDevice,
    pub text: Text,
    brush: ID2D1SolidColorBrush,
    round: ID2D1StrokeStyle,
    /// The bitmap of the frame being drawn.
    current: Option<ID2D1Bitmap1>,
    xf: Mat,
    /// Companion shapes as Direct2D geometry, keyed by the built-in shape's address.
    shapes: RefCell<HashMap<usize, ID2D1PathGeometry>>,
    strokes: RefCell<HashMap<(Cap, Join), ID2D1StrokeStyle>>,
}

impl Gfx {
    pub fn new() -> Result<Gfx> {
        unsafe {
            let mut d3d: Option<ID3D11Device> = None;
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            let hw = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            );
            if hw.is_err() {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    HMODULE::default(),
                    flags,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut d3d),
                    None,
                    None,
                )?;
            }
            let d3d = d3d.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let dxgi_factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let device = factory.CreateDevice(&dxgi)?;
            let dc = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            dc.SetDpi(96.0, 96.0);
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let brush = dc.CreateSolidColorBrush(&col(Rgba::WHITE), None)?;
            let round = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES1 {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                    transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL,
                },
                None,
            )?;
            Ok(Gfx {
                d3d,
                dxgi_factory,
                factory: factory.clone(),
                dc,
                dcomp,
                text: Text::new()?,
                brush,
                round: round.cast()?,
                current: None,
                xf: IDENTITY,
                shapes: RefCell::new(HashMap::new()),
                strokes: RefCell::new(HashMap::new()),
            })
        }
    }

    /// A premultiplied swap chain for a window of `w` x `h` pixels.
    pub fn target(&self, hwnd: windows::Win32::Foundation::HWND, w: u32, h: u32) -> Result<Target> {
        unsafe {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w.max(1),
                Height: h.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let swapchain = self
                .dxgi_factory
                .CreateSwapChainForComposition(&self.d3d, &desc, None)?;
            let visual = self.dcomp.CreateVisual()?;
            visual.SetContent(&swapchain)?;
            let target = self.dcomp.CreateTargetForHwnd(hwnd, true)?;
            target.SetRoot(&visual)?;
            self.dcomp.Commit()?;
            Ok(Target {
                swapchain,
                _target: target,
                _visual: visual,
            })
        }
    }

    /// Draw `scene` on one monitor (`mon` in global px). `empty` draws a
    /// transparent frame only.
    pub fn frame(&mut self, t: &Target, mon: Rect, scene: Option<&Scene>) -> Result<()> {
        unsafe {
            let surface: IDXGISurface = t.swapchain.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: ManuallyDrop::new(None),
            };
            let bmp = self.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            self.dc.SetTarget(&bmp);
            self.current = Some(bmp);
            self.dc.BeginDraw();
            self.dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            if let Some(scene) = scene {
                self.scene(scene, mon);
            }
            self.set_xf(IDENTITY);
            let end = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None::<&ID2D1Image>);
            self.current = None;
            end?;
            t.swapchain.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    /// Draw with `f` into an opaque `w` x `h` bitmap over `back` and read
    /// it back as BGRA (the companion sheets; no window, no swap chain).
    pub fn offscreen(&mut self, w: u32, h: u32, back: Rgba, f: impl FnOnce(&mut Gfx)) -> Result<Vec<u8>> {
        unsafe {
            let fmt = D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            };
            let props = |opts| D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: fmt,
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: opts,
                colorContext: ManuallyDrop::new(None),
            };
            let size = D2D_SIZE_U { width: w, height: h };
            let bmp = self
                .dc
                .CreateBitmap(size, None, 0, &props(D2D1_BITMAP_OPTIONS_TARGET))?;
            let read = self.dc.CreateBitmap(
                size,
                None,
                0,
                &props(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW),
            )?;
            self.dc.SetTarget(&bmp);
            // Effects record into a command list and then restore `current`.
            let keep = self.current.replace(bmp.clone());
            self.dc.BeginDraw();
            self.dc.Clear(Some(&col(back)));
            f(self);
            self.set_xf(IDENTITY);
            let end = self.dc.EndDraw(None, None);
            self.current = keep;
            self.dc.SetTarget(None::<&ID2D1Image>);
            end?;
            read.CopyFromBitmap(None, &bmp, None)?;
            let map = read.Map(D2D1_MAP_OPTIONS_READ)?;
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h as usize {
                let row = std::slice::from_raw_parts(map.bits.add(y * map.pitch as usize), w as usize * 4);
                out.extend_from_slice(row);
            }
            read.Unmap()?;
            Ok(out)
        }
    }

    fn set_xf(&mut self, m: Mat) {
        self.xf = m;
        unsafe { self.dc.SetTransform(m.as_ptr() as *const _) };
    }

    fn color(&self, c: Rgba) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&col(c)) };
        &self.brush
    }

    fn fill_rrect(&self, r: Rect, radius: f64, c: Rgba) {
        let rr = D2D1_ROUNDED_RECT {
            rect: rf(r),
            radiusX: radius as f32,
            radiusY: radius as f32,
        };
        unsafe { self.dc.FillRoundedRectangle(&rr, self.color(c)) };
    }
    fn stroke_rrect(&self, r: Rect, radius: f64, c: Rgba, w: f64) {
        let rr = D2D1_ROUNDED_RECT {
            rect: rf(r),
            radiusX: radius as f32,
            radiusY: radius as f32,
        };
        unsafe { self.dc.DrawRoundedRectangle(&rr, self.color(c), w as f32, None) };
    }
    fn fill_circle(&self, c: Vec2, r: f64, color: Rgba) {
        let e = D2D1_ELLIPSE {
            point: v2!(c.x, c.y),
            radiusX: r as f32,
            radiusY: r as f32,
        };
        unsafe { self.dc.FillEllipse(&e, self.color(color)) };
    }
    fn stroke_circle(&self, c: Vec2, r: f64, color: Rgba, w: f64) {
        let e = D2D1_ELLIPSE {
            point: v2!(c.x, c.y),
            radiusX: r as f32,
            radiusY: r as f32,
        };
        unsafe { self.dc.DrawEllipse(&e, self.color(color), w as f32, None) };
    }

    fn text(&self, text: &str, font: Font, max_w: f64, lines: usize, at: Vec2, c: Rgba) {
        if let Ok((layout, _, _)) = self.text.layout(text, font, max_w, lines) {
            unsafe {
                self.dc
                    .DrawTextLayout(v2!(at.x, at.y), &layout, self.color(c), D2D1_DRAW_TEXT_OPTIONS_NONE)
            };
        }
    }
    fn text_brush(&self, text: &str, font: Font, max_w: f64, lines: usize, at: Vec2, brush: &ID2D1Brush) {
        if let Ok((layout, _, _)) = self.text.layout(text, font, max_w, lines) {
            unsafe {
                self.dc
                    .DrawTextLayout(v2!(at.x, at.y), &layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE)
            };
        }
    }

    fn path(&self, pts: &[Vec2], closed: bool) -> Result<ID2D1PathGeometry> {
        unsafe {
            let g = self.factory.CreatePathGeometry()?;
            let sink = g.Open()?;
            if let Some(f) = pts.first() {
                sink.BeginFigure(
                    v2!(f.x, f.y),
                    if closed {
                        D2D1_FIGURE_BEGIN_FILLED
                    } else {
                        D2D1_FIGURE_BEGIN_HOLLOW
                    },
                );
                for p in &pts[1..] {
                    sink.AddLine(v2!(p.x, p.y));
                }
                sink.EndFigure(if closed {
                    D2D1_FIGURE_END_CLOSED
                } else {
                    D2D1_FIGURE_END_OPEN
                });
            }
            sink.Close()?;
            g.cast()
        }
    }

    /// Record `draw` (in the current coordinate space) into a command list.
    fn record(&mut self, draw: impl FnOnce(&Self)) -> Result<ID2D1CommandList> {
        unsafe {
            let cl = self.dc.CreateCommandList()?;
            let keep = self.xf;
            self.dc.SetTarget(&cl);
            self.set_xf(IDENTITY);
            draw(self);
            self.set_xf(keep);
            cl.Close()?;
            if let Some(b) = &self.current {
                self.dc.SetTarget(b);
            }
            Ok(cl)
        }
    }

    /// A soft shadow of whatever `draw` fills (Shadow effect).
    fn shadow(&mut self, blur: f64, c: Rgba, dy: f64, draw: impl FnOnce(&Self)) {
        let Ok(cl) = self.record(draw) else { return };
        unsafe {
            let Ok(fx) = self.dc.CreateEffect(&CLSID_D2D1Shadow) else {
                return;
            };
            fx.SetInput(0, &cl, true);
            let _ = fx.SetValue(
                D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &((blur / 2.0) as f32).to_le_bytes(),
            );
            let v: [f32; 4] = [c.r, c.g, c.b, c.a];
            let bytes: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
            let _ = fx.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &bytes);
            if let Ok(out) = fx.GetOutput() {
                let off: [f32; 2] = [0.0, dy as f32];
                self.dc.DrawImage(
                    &out,
                    Some(off.as_ptr() as *const _),
                    None,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    D2D1_COMPOSITE_MODE_SOURCE_OVER,
                );
            }
        }
    }

    /// Gaussian-blurred copy of whatever `draw` paints (ink glow).
    fn blurred(&mut self, sigma: f64, draw: impl FnOnce(&Self)) {
        let Ok(cl) = self.record(draw) else { return };
        unsafe {
            let Ok(fx) = self.dc.CreateEffect(&CLSID_D2D1GaussianBlur) else {
                return;
            };
            fx.SetInput(0, &cl, true);
            let _ = fx.SetValue(
                D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &(sigma as f32).to_le_bytes(),
            );
            if let Ok(out) = fx.GetOutput() {
                self.dc.DrawImage(
                    &out,
                    None,
                    None,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    D2D1_COMPOSITE_MODE_SOURCE_OVER,
                );
            }
        }
    }

    /// macOS `floatingSurface`: two shadows, the material, a hairline.
    fn surface_rrect(&mut self, r: Rect, radius: f64, pal: &Palette, opacity: f32) {
        self.shadow(9.0, Rgba::BLACK.alpha(0.16 * opacity), 6.0, |g| {
            g.fill_rrect(r, radius, Rgba::BLACK)
        });
        self.shadow(1.0, Rgba::BLACK.alpha(0.10 * opacity), 1.0, |g| {
            g.fill_rrect(r, radius, Rgba::BLACK)
        });
        self.fill_rrect(r, radius, pal.material.alpha(opacity));
        self.stroke_rrect(
            r.inset(0.25, 0.25),
            radius - 0.25,
            pal.hairline_strong.alpha(opacity),
            0.5,
        );
    }

    // MARK: - The scene

    pub(super) fn scene(&mut self, sc: &Scene, mon: Rect) {
        let base = translate(-mon.x, -mon.y);
        let m = sc.model;
        // Drawings under everything else; while a question waits, none of
        // them near its pill (S14d), and no free answer card.
        let pill = sc.confirm_px().map(|(r, _, _)| r);
        for it in &m.board.items {
            let (mrect, ms) = sc.monitor_of(it.place.anchor);
            if it.place.free && !mon.contains(sc.answer_anchor()) {
                continue;
            }
            if !it.place.free && !it.place.rect.inset(-400.0, -400.0).intersects(&mon) {
                continue;
            }
            if let Some(pill) = pill {
                // Cards and labels reach past `rect` from their anchor.
                let a = it.place.anchor;
                let reach = Rect::new(a.x - 420.0 * ms, a.y - 420.0 * ms, 840.0 * ms, 840.0 * ms);
                if it.place.free || layout::near_pill(&it.place.rect.union(&reach), &pill, sc.home.s) {
                    continue;
                }
            }
            self.item(sc, it, base, mrect, ms);
        }
        if m.visible && (sc.group_bounds().intersects(&mon) || !m.trail.is_empty() || m.ripple.is_some()) {
            self.companion(sc, base);
        }
        // The compact status pill at the top centre, independent of the
        // companion and shown even while the companion is hidden.
        if let Some(t) = &sc.top {
            if sc.top_px().is_some_and(|(r, _)| r.intersects(&mon)) {
                self.set_xf(mat_mul(
                    scale(sc.top_s),
                    mat_mul(translate(sc.top_mon.x, sc.top_mon.y), base),
                ));
                self.top_pill(sc, t);
                self.set_xf(IDENTITY);
            }
        }
        // The confirmation on top of everything, in its own place, shown
        // even while the companion is hidden: a question nobody can see
        // must not be answerable.
        if let (Some(c), Some(cl), Some((px, _, _))) = (&m.confirm, &sc.confirm, sc.confirm_px()) {
            if px.intersects(&mon) {
                let h = sc.home;
                self.set_xf(mat_mul(scale(h.s), mat_mul(translate(h.origin.x, h.origin.y), base)));
                self.confirm(sc, c, cl);
            }
        }
    }

    /// A caption on a sheet (`--companion-sheet --pills`), `at` in px, `s` px per pt.
    pub(super) fn caption(&mut self, words: &str, at: Vec2, s: f64, c: Rgba) {
        self.set_xf(mat_mul(scale(s), translate(at.x, at.y)));
        self.text(words, Font::Status, 1200.0, 1, Vec2::default(), c);
        self.set_xf(IDENTITY);
    }

    fn companion(&mut self, sc: &Scene, base: Mat) {
        let m = sc.model;
        let s = sc.s;
        // The flight's trail: a tapering paper streamer behind the hotspot,
        // and the arrival ripple where it acts (global px).
        self.set_xf(base);
        let trail = col_of(m.companion.trail);
        for w in m.trail.windows(2) {
            let ((p, d, a), (q, _, _)) = (w[0], w[1]);
            if let Ok(g) = self.path(&[p, q], false) {
                unsafe {
                    self.dc
                        .DrawGeometry(&g, self.color(trail.alpha(a as f32)), (d * 0.7 * s) as f32, &self.round)
                };
            }
        }
        if let Some((p, t0)) = m.ripple {
            let k = ((sc.time - t0) / 0.6).clamp(0.0, 1.0);
            self.stroke_circle(
                p,
                10.0 * s * (0.4 + 1.2 * k),
                sc.pal.canopy.alpha((0.6 * (1.0 - k)) as f32),
                1.6 * s,
            );
        }
        let place = mat_mul(figure_place(m, s), mat_mul(translate(m.tip.x, m.tip.y), base));
        self.figure(
            m.companion,
            m.art_key(),
            m.state_age(sc.time),
            m.mic_level,
            s,
            place,
            true,
        );
        // Bubble, pill and confirmation in points around the body centre.
        let group = mat_mul(scale(s), mat_mul(translate(sc.center.x, sc.center.y), base));
        self.set_xf(group);
        if let (Some(b), Some(bl)) = (m.shown_bubble(), &sc.bubble) {
            self.bubble(sc, b, bl);
        }
        if let Some(p) = &sc.pill {
            self.status_pill(sc, p);
        }
    }

    /// One frame of a companion's drawing for state `key`, `age` seconds
    /// into it. `place` maps asset units to device pixels (the figure's
    /// placement); `px_per_pt` picks the cursor-size or the full drawing.
    /// `keyline` draws the light rim layers (for unknown or dark surroundings).
    #[allow(clippy::too_many_arguments)]
    pub fn figure(
        &mut self,
        c: &'static Companion,
        key: &str,
        age: f64,
        mic: f64,
        px_per_pt: f64,
        place: Mat,
        keyline: bool,
    ) {
        let small = c.small_at(px_per_pt);
        let art = c.art(key);
        let poses = companion::pose(c, art, small, age, mic);
        for (layer, (aff, op)) in art.layers(small).iter().zip(poses) {
            if (layer.keyline && !keyline) || op <= 0.001 {
                continue;
            }
            let m: Mat = [
                aff[0] as f32,
                aff[1] as f32,
                aff[2] as f32,
                aff[3] as f32,
                aff[4] as f32,
                aff[5] as f32,
            ];
            self.set_xf(mat_mul(m, place));
            for shape in &layer.shapes {
                let Some(g) = self.shape_geometry(shape) else { continue };
                if let Some(f) = shape.fill {
                    unsafe { self.dc.FillGeometry(&g, self.color(col_of(f).alpha(op as f32)), None) };
                }
                if let Some((sc, w, cap, join)) = shape.stroke {
                    let style = self.stroke_style(cap, join);
                    unsafe {
                        self.dc
                            .DrawGeometry(&g, self.color(col_of(sc).alpha(op as f32)), w as f32, style.as_ref())
                    };
                }
            }
        }
    }

    /// The Direct2D geometry of a built-in shape, made once.
    fn shape_geometry(&self, shape: &'static companion::Shape) -> Option<ID2D1PathGeometry> {
        let key = shape as *const companion::Shape as usize;
        if let Some(g) = self.shapes.borrow().get(&key) {
            return Some(g.clone());
        }
        let g = unsafe { self.build_geometry(&shape.segs) }.ok()?;
        self.shapes.borrow_mut().insert(key, g.clone());
        Some(g)
    }

    unsafe fn build_geometry(&self, segs: &[Seg]) -> Result<ID2D1PathGeometry> {
        unsafe {
            let g = self.factory.CreatePathGeometry()?;
            let sink = g.Open()?;
            let mut open = false;
            for seg in segs {
                match *seg {
                    Seg::Move(x, y) => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        sink.BeginFigure(v2!(x, y), D2D1_FIGURE_BEGIN_FILLED);
                        open = true;
                    }
                    Seg::Line(x, y) => sink.AddLine(v2!(x, y)),
                    Seg::Cubic(x1, y1, x2, y2, x, y) => sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: v2!(x1, y1),
                        point2: v2!(x2, y2),
                        point3: v2!(x, y),
                    }),
                    Seg::Quad(x1, y1, x, y) => sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                        point1: v2!(x1, y1),
                        point2: v2!(x, y),
                    }),
                    Seg::Arc(rx, ry, rot, large, sweep, x, y) => sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: v2!(x, y),
                        size: D2D_SIZE_F {
                            width: rx as f32,
                            height: ry as f32,
                        },
                        rotationAngle: rot as f32,
                        sweepDirection: if sweep {
                            D2D1_SWEEP_DIRECTION_CLOCKWISE
                        } else {
                            D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                        },
                        arcSize: if large {
                            D2D1_ARC_SIZE_LARGE
                        } else {
                            D2D1_ARC_SIZE_SMALL
                        },
                    }),
                    Seg::Close => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                            open = false;
                        }
                    }
                }
            }
            if open {
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            sink.Close()?;
            g.cast()
        }
    }

    fn stroke_style(&self, cap: Cap, join: Join) -> Option<ID2D1StrokeStyle> {
        if let Some(s) = self.strokes.borrow().get(&(cap, join)) {
            return Some(s.clone());
        }
        let c = match cap {
            Cap::Butt => D2D1_CAP_STYLE_FLAT,
            Cap::Round => D2D1_CAP_STYLE_ROUND,
            Cap::Square => D2D1_CAP_STYLE_SQUARE,
        };
        let j = match join {
            Join::Miter => D2D1_LINE_JOIN_MITER_OR_BEVEL,
            Join::Round => D2D1_LINE_JOIN_ROUND,
            Join::Bevel => D2D1_LINE_JOIN_BEVEL,
        };
        let style = unsafe {
            self.factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES1 {
                    startCap: c,
                    endCap: c,
                    dashCap: c,
                    lineJoin: j,
                    miterLimit: 4.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                    transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL,
                },
                None,
            )
        }
        .ok()?
        .cast::<ID2D1StrokeStyle>()
        .ok()?;
        self.strokes.borrow_mut().insert((cap, join), style.clone());
        Some(style)
    }

    fn linear(&self, a: Vec2, b: Vec2, stops: &[(f32, Rgba)]) -> Result<ID2D1LinearGradientBrush> {
        unsafe {
            let st: Vec<D2D1_GRADIENT_STOP> = stops
                .iter()
                .map(|(p, c)| D2D1_GRADIENT_STOP {
                    position: *p,
                    color: col(*c),
                })
                .collect();
            let coll =
                ID2D1RenderTarget::CreateGradientStopCollection(&self.dc, &st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            self.dc.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: v2!(a.x, a.y),
                    endPoint: v2!(b.x, b.y),
                },
                None,
                &coll,
            )
        }
    }

    /// UX-3b: the compact status pill at the top centre of the monitor:
    /// graphite capsule, dot (or red listening bars), one line of words and
    /// a Stop button.
    fn top_pill(&mut self, sc: &Scene, p: &TopPill) {
        let pal = sc.pal;
        let m = sc.model;
        let a = sc.top_alpha.clamp(0.0, 1.0);
        if a <= 0.001 {
            return;
        }
        let r = p.rect.h / 2.0;
        if p.wave {
            self.shadow(12.0, pal.rec.alpha(0.28 * a), 4.0, |g| {
                g.fill_rrect(p.rect, r, Rgba::BLACK)
            });
            self.shadow(2.0, Rgba::BLACK.alpha(0.12 * a), 1.0, |g| {
                g.fill_rrect(p.rect, r, Rgba::BLACK)
            });
            self.fill_rrect(p.rect, r, pal.rec.alpha(a));
            let lvl = m.mic_level.clamp(0.0, 1.0);
            for i in 0..5 {
                let ph = sc.time * 5.0 + i as f64 * 1.3;
                let shape = [0.45, 0.8, 1.0, 0.7, 0.5][i];
                let h = (4.0 + 12.0 * shape * (0.35 + 0.65 * lvl) * (0.75 + 0.25 * ph.sin())).clamp(4.0, 14.0);
                let x = p.dot.0 - layout::STATUS_WAVE / 2.0 + i as f64 * 5.0;
                let bar = Rect::new(x, p.dot.1 - h / 2.0, 3.0, h);
                self.fill_rrect(bar, 1.5, Rgba::WHITE.alpha(a));
            }
        } else {
            self.surface(p.rect, r, &pal, a, false);
            self.fill_circle(Vec2::new(p.dot.0, p.dot.1), 3.5, pal.dot(m.top_shown_state()).alpha(a));
        }
        let ink = if p.wave { Rgba::WHITE } else { pal.ink };
        self.text(
            m.top_shown_label(),
            Font::Status,
            p.text.w + 2.0,
            1,
            Vec2::new(p.text.x, p.text.y),
            ink.alpha(a),
        );
        let face = if sc.top_hover == Some(TopButton::Stop) {
            pal.button_hover
        } else {
            pal.button
        };
        self.fill_rrect(p.stop, p.stop.h / 2.0, face.alpha(a));
        let low = if pal.dark { pal.button_edge } else { pal.button_edge_low };
        let top = if pal.dark { pal.button_edge_low } else { pal.button_edge };
        self.button_edge(p.stop, top.alpha(a), low.alpha(a));
        self.text(
            layout::TOP_STOP,
            Font::Status,
            p.stop_text.w + 2.0,
            1,
            Vec2::new(p.stop_text.x, p.stop_text.y),
            pal.ink.alpha(a),
        );
    }

    /// The prototype's status capsule: "Listening" is the red pill with
    /// white sound bars that follow the microphone; every other state is a
    /// neutral capsule with a dot in its mood colour.
    fn status_pill(&mut self, sc: &Scene, p: &StatusPill) {
        let pal = sc.pal;
        let m = sc.model;
        let r = p.rect.h / 2.0;
        let listening = p.wave;
        if listening {
            self.shadow(12.0, pal.rec.alpha(0.28), 4.0, |g| g.fill_rrect(p.rect, r, Rgba::BLACK));
            self.shadow(2.0, Rgba::BLACK.alpha(0.12), 1.0, |g| {
                g.fill_rrect(p.rect, r, Rgba::BLACK)
            });
            self.fill_rrect(p.rect, r, pal.rec);
            // Five bars, 3 pt wide, 2 pt apart, up to 16 pt high.
            let lvl = m.mic_level.clamp(0.0, 1.0);
            for i in 0..5 {
                let ph = sc.time * 5.0 + i as f64 * 1.3;
                let shape = [0.45, 0.8, 1.0, 0.7, 0.5][i];
                let h = (4.0 + 12.0 * shape * (0.35 + 0.65 * lvl) * (0.75 + 0.25 * ph.sin())).clamp(4.0, 16.0);
                let x = p.rect.x + 10.0 + i as f64 * 5.0;
                let bar = Rect::new(x, p.dot.1 - h / 2.0, 3.0, h);
                self.fill_rrect(bar, 1.5, Rgba::WHITE);
            }
        } else {
            self.surface(p.rect, r, &pal, 1.0, false);
            self.fill_circle(Vec2::new(p.dot.0, p.dot.1), 3.5, pal.dot(m.state));
        }
        let at = Vec2::new(p.text.x, p.text.y);
        let ink = if listening { Rgba::WHITE } else { pal.ink };
        self.text(m.shown_label(), Font::Status, 260.0, 1, at, ink);
        if m.state == BuddyState::Thinking {
            let phase = ((sc.time % 1.1) / 1.1) as f32;
            let clear = pal.sky.alpha(0.0);
            let stops = [
                (0.0, clear),
                ((phase - 0.25).max(0.0), clear),
                (phase, pal.sky),
                ((phase + 0.25).min(1.0), clear),
                (1.0, clear),
            ];
            if let Ok(g) = self.linear(at, Vec2::new(p.text.right(), at.y), &stops) {
                let b: ID2D1Brush = g.cast().expect("brush");
                self.text_brush(m.shown_label(), Font::Status, 260.0, 1, at, &b);
            }
        }
    }

    /// A light (or dark) face with the prototype's shadows and a hairline
    /// ring: the question pill (`big`: its deeper flyout shadow), the
    /// status pill, the bubbles.
    fn surface(&mut self, r: Rect, radius: f64, pal: &Palette, a: f32, big: bool) {
        if big {
            self.shadow(40.0, Rgba::BLACK.alpha(0.12 * a), 20.0, |g| {
                g.fill_rrect(r, radius, Rgba::BLACK)
            });
            self.shadow(14.0, Rgba::BLACK.alpha(0.12 * a), 6.0, |g| {
                g.fill_rrect(r, radius, Rgba::BLACK)
            });
        } else {
            self.shadow(10.0, Rgba::BLACK.alpha(0.08 * a), 4.0, |g| {
                g.fill_rrect(r, radius, Rgba::BLACK)
            });
        }
        self.fill_rrect(r, radius, pal.pill.alpha(a));
        let ring = if pal.dark {
            pal.hairline
        } else {
            Rgba::BLACK.alpha(if big { 0.09 } else { 0.08 })
        };
        self.stroke_rrect(r.inset(0.5, 0.5), (radius - 0.5).max(0.0), ring.alpha(a), 1.0);
    }

    /// A capsule button's edge: `top` above, `bottom` along the lower edge
    /// (the prototype's darker bottom border).
    fn button_edge(&self, r: Rect, top: Rgba, bottom: Rgba) {
        let e = r.inset(0.5, 0.5);
        if let Ok(g) = self.linear(
            Vec2::new(e.x, e.y),
            Vec2::new(e.x, e.bottom()),
            &[(0.0, top), (0.6, top), (1.0, bottom)],
        ) {
            let rr = D2D1_ROUNDED_RECT {
                rect: rf(e),
                radiusX: (e.h / 2.0) as f32,
                radiusY: (e.h / 2.0) as f32,
            };
            unsafe { self.dc.DrawRoundedRectangle(&rr, &g, 1.0, None) };
        }
    }

    /// The question pill (round 3, graphite): the countdown ring, the
    /// whole question, No and Yes; or the handover line and "Open the
    /// panel". Yes looks pressable only once a press on it can count.
    fn confirm(&mut self, sc: &Scene, c: &super::model::Confirm, l: &ConfirmPill) {
        let pal = sc.pal;
        let rem = c.remaining(sc.time);
        let secs = rem.ceil().max(0.0) as i64;
        // Pop in; it counts as shown when this is over (model::FADE_IN).
        let age = sc.time - c.start;
        let k = super::anim::ease_out_cubic(age / super::model::FADE_IN) as f32;
        let a = k.clamp(0.0, 1.0);
        let radius = if l.stacked { 26.0 } else { l.rect.h / 2.0 };
        self.surface(l.rect, radius, &pal, a, true);
        // Countdown ring: r 11, 2.5 wide, from the top, clockwise.
        let rc = l.ring.center();
        self.stroke_circle(rc, 11.0, pal.ring_track.alpha(a), 2.5);
        let frac = if c.total > 0.0 { rem / c.total } else { 0.0 };
        if frac > 0.001 {
            let n = (64.0 * frac).ceil().max(2.0) as usize;
            let pts: Vec<Vec2> = (0..=n)
                .map(|i| {
                    let ang = -std::f64::consts::FRAC_PI_2 + std::f64::consts::TAU * frac * i as f64 / n as f64;
                    Vec2::new(rc.x + 11.0 * ang.cos(), rc.y + 11.0 * ang.sin())
                })
                .collect();
            if let Ok(p) = self.path(&pts, false) {
                unsafe {
                    self.dc
                        .DrawGeometry(&p, self.color(pal.ring.alpha(a)), 2.5, &self.round)
                };
            }
        }
        let num = secs.to_string();
        let (nw, nh) = self.text.measure(&num, Font::Mono, 40.0, 1);
        self.text(
            &num,
            Font::Mono,
            40.0,
            1,
            Vec2::new(rc.x - nw / 2.0, rc.y - nh / 2.0),
            pal.ink.alpha(a),
        );
        let font = Font::Pill(l.look);
        // The question whole, or the handover line; never cut (its box is
        // its measured width, rounded up to the monitor's pixels).
        let line = if l.fits {
            layout::question_text(&c.summary)
        } else {
            layout::HANDOVER
        };
        self.text(
            line,
            font,
            l.text.w,
            l.lines,
            Vec2::new(l.text.x, l.text.y),
            pal.ink.alpha(a),
        );
        if let Some(d) = l.divider {
            unsafe { self.dc.FillRectangle(&rf(d), self.color(pal.divider.alpha(a))) };
        }
        if let (Some(no), Some(nt)) = (l.no, l.no_text) {
            let face = if sc.hover == Some(ConfirmButton::No) {
                pal.button_hover
            } else {
                pal.button
            };
            self.fill_rrect(no, no.h / 2.0, face.alpha(a));
            let low = if pal.dark { pal.button_edge } else { pal.button_edge_low };
            let top = if pal.dark { pal.button_edge_low } else { pal.button_edge };
            self.button_edge(no, top.alpha(a), low.alpha(a));
            self.text(layout::NO, font, nt.w + 2.0, 1, Vec2::new(nt.x, nt.y), pal.ink.alpha(a));
        }
        // Yes is greyed until a press on it can count (S14a: settled); it
        // takes its hover shade once it is armed (the pointer came from
        // away and rested on it). "Open the panel" can always be pressed.
        let ready = !l.fits || sc.time >= c.settled_at();
        let hot = if l.fits {
            c.yes_armed(sc.time)
        } else {
            sc.hover == Some(ConfirmButton::Panel)
        };
        let (face, ink) = if !ready {
            (pal.fill_off, pal.on_fill_off)
        } else if hot {
            (pal.fill_hover, pal.on_fill)
        } else {
            (pal.fill, pal.on_fill)
        };
        let radius = if l.stacked {
            8.0_f64.min(l.yes.h / 2.0)
        } else {
            l.yes.h / 2.0
        };
        self.fill_rrect(l.yes, radius, face.alpha(a));
        if ready {
            let (t, b) = if pal.dark { (0.1, 0.35) } else { (0.08, 0.32) };
            if !l.stacked {
                self.button_edge(l.yes, Rgba::BLACK.alpha(t * a), Rgba::BLACK.alpha(b * a));
            }
        }
        let label = if l.fits { layout::YES } else { layout::PANEL };
        self.text(
            label,
            font,
            l.yes_text.w + 2.0,
            1,
            Vec2::new(l.yes_text.x, l.yes_text.y),
            ink.alpha(a),
        );
    }

    fn bubble(&mut self, sc: &Scene, b: &super::model::Bubble, l: &BubbleLayout) {
        let pal = sc.pal;
        let op = b.opacity(sc.time) as f32;
        if op <= 0.001 {
            return;
        }
        let keep = self.xf;
        self.set_xf(mat_mul(translate(0.0, -4.0 * (1.0 - op as f64)), keep));
        // The prototype's bubble: a rounded card, no tail.
        let body = l.body;
        self.surface(
            body,
            super::theme::size::BUBBLE_RADIUS.min(body.h / 2.0),
            &pal,
            op,
            false,
        );
        if b.say {
            // The model's words, marked as the model's (S14d).
            self.text(
                layout::MODEL_MARK,
                Font::Caption,
                200.0,
                1,
                Vec2::new(l.body.x + 12.0, l.body.y + 7.0),
                pal.ink2.alpha(op),
            );
        }
        let shown: String = b.text.chars().take(b.visible_chars(sc.time)).collect();
        let ink = pal.ink;
        let inner = super::theme::size::BUBBLE_MAX_W - 24.0;
        self.text(
            &shown,
            Font::Bubble,
            inner,
            super::theme::size::BUBBLE_LINES,
            Vec2::new(l.text.x, l.text.y),
            ink.alpha(op),
        );
        if !b.say && (sc.time % 1.0) < 0.5 {
            // Blinking caret after the last character.
            if let Ok((layout, _, _)) = self
                .text
                .layout(&shown, Font::Bubble, inner, super::theme::size::BUBBLE_LINES)
            {
                let (mut x, mut y) = (0f32, 0f32);
                let mut hm = DWRITE_HIT_TEST_METRICS::default();
                let pos = shown.encode_utf16().count().saturating_sub(1) as u32;
                unsafe {
                    if layout.HitTestTextPosition(pos, true, &mut x, &mut y, &mut hm).is_ok() {
                        let r = Rect::new(
                            l.text.x + x as f64 + 2.5,
                            l.text.y + hm.top as f64 + 1.0,
                            1.5,
                            (hm.height as f64 - 2.0).max(8.0),
                        );
                        self.dc.FillRectangle(&rf(r), self.color(pal.ink2.alpha(op)));
                    }
                }
            }
        }
        self.set_xf(keep);
    }

    // MARK: - Drawings

    fn item(&mut self, sc: &Scene, it: &Item, base: Mat, mon: Rect, s: f64) {
        let t = sc.time;
        let alpha = it.opacity(t) as f32;
        if alpha <= 0.001 {
            return;
        }
        let k = it.progress(t);
        let color = draw::color_rgba(it.spec.color.as_deref())
            .map(|c| Rgba {
                r: c[0],
                g: c[1],
                b: c[2],
                a: c[3],
            })
            .unwrap_or(sc.pal.canopy);
        let w = draw::line_width(&it.spec) * s;
        self.set_xf(base);
        match it.spec.shape() {
            Shape::Step => self.badge(it, color, alpha, k, base, mon, s),
            Shape::Label => {
                let txt = it.spec.text.clone().unwrap_or_default();
                self.label_pill(&txt, it.place.anchor, color, alpha, base, s);
            }
            Shape::Text => self.text_item(it, color, alpha, base, s),
            Shape::Card => self.card(sc, it, color, alpha, base, mon, s),
            Shape::Answer => self.answer(sc, it, color, alpha, base, mon, s),
            _ => {
                let Some(full) = draw::outline(it, s) else { return };
                let pts = if k < 1.0 {
                    polyline::trim(&full, k)
                } else {
                    full.clone()
                };
                if pts.len() < 2 {
                    return;
                }
                let closed = k >= 1.0
                    && matches!(
                        it.spec.shape(),
                        Shape::Box | Shape::Highlight | Shape::Circle | Shape::Ellipse
                    );
                let Ok(path) = self.path(&pts, closed) else { return };
                if it.spec.shape() == Shape::Marker {
                    unsafe {
                        self.dc
                            .DrawGeometry(&path, self.color(color.alpha(0.38 * alpha)), w as f32, &self.round)
                    };
                    return;
                }
                // Soft glow, a dark halo for light backgrounds, then the ink.
                let p2 = path.clone();
                let round = self.round.clone();
                self.blurred(5.0 * s / 2.0, move |g| unsafe {
                    g.dc.DrawGeometry(&p2, g.color(color.alpha(0.55 * alpha)), (w + 5.0 * s) as f32, &round)
                });
                unsafe {
                    self.dc.DrawGeometry(
                        &path,
                        self.color(Rgba::BLACK.alpha(0.28 * alpha)),
                        (w + 2.5 * s) as f32,
                        &self.round,
                    );
                    self.dc
                        .DrawGeometry(&path, self.color(color.alpha(alpha)), w as f32, &self.round);
                }
                if closed && matches!(it.spec.shape(), Shape::Box | Shape::Highlight) {
                    unsafe { self.dc.FillGeometry(&path, self.color(color.alpha(0.08 * alpha)), None) };
                }
                if it.spec.shape() == Shape::Arrow && k > 0.8 {
                    if let (Some(a), Some(b)) = (it.place.points.first(), it.place.points.last()) {
                        let ha = alpha * ((k - 0.8) / 0.2).min(1.0) as f32;
                        let ctl = draw::arrow_control(*a, *b, it.spec.straight);
                        let ang = draw::head_angle(*a, *b, ctl);
                        let size = (11.0 + draw::line_width(&it.spec) * 1.6) * s;
                        let (l, r) = draw::head_corners(*b, ang, size);
                        if let Ok(tip) = self.path(&[*b, l, r], true) {
                            unsafe {
                                self.dc.DrawGeometry(
                                    &tip,
                                    self.color(Rgba::BLACK.alpha(0.28 * ha)),
                                    (2.5 * s) as f32,
                                    &self.round,
                                );
                                self.dc.FillGeometry(&tip, self.color(color.alpha(ha)), None);
                            }
                        }
                    }
                }
                if let Some(label) = it.spec.text.clone().filter(|l| !l.is_empty()) {
                    if k > 0.6 {
                        let la = alpha * ((k - 0.6) / 0.4).min(1.0) as f32;
                        let at = self.label_anchor(it, &label, mon, s);
                        self.label_pill(&label, at, color, la, base, s);
                    }
                }
            }
        }
    }

    /// Label pill size in points.
    fn label_size(&self, text: &str) -> (f64, f64, f64, f64) {
        let (tw, th) = self.text.measure(text, Font::DrawLabel, 280.0, 1);
        (tw + 20.0 + 18.0, (th + 8.0).max(22.0), tw, th)
    }

    /// Where a shape's label goes (its pill's top centre, px): beside the
    /// shape when there is room on the monitor, else under it, else over it.
    fn label_anchor(&self, it: &Item, text: &str, mon: Rect, s: f64) -> Vec2 {
        let (w, h, _, _) = self.label_size(text);
        let (w, h) = (w * s, h * s);
        let p = &it.place;
        match it.spec.shape() {
            Shape::Arrow | Shape::Line => {
                let a = p.points.first().copied().unwrap_or(p.anchor);
                let b = p.points.last().copied().unwrap_or(p.anchor);
                if a.y <= b.y {
                    Vec2::new(a.x, a.y - h - 8.0 * s)
                } else {
                    Vec2::new(a.x, a.y + 8.0 * s)
                }
            }
            Shape::Step => {
                let left = Vec2::new(p.anchor.x - 13.0 * s - 6.0 * s - w / 2.0, p.anchor.y - h / 2.0);
                if left.x - w / 2.0 >= mon.x + 8.0 * s {
                    left
                } else {
                    Vec2::new(p.anchor.x + 13.0 * s + 6.0 * s + w / 2.0, p.anchor.y - h / 2.0)
                }
            }
            _ => {
                let side = Vec2::new(p.rect.right() + 10.0 * s + w / 2.0, p.rect.center().y - h / 2.0);
                if side.x + w / 2.0 <= mon.right() - 8.0 * s {
                    return side;
                }
                let below = Vec2::new(p.rect.center().x, p.rect.bottom() + 8.0 * s);
                if below.y + h + 8.0 * s > mon.bottom() {
                    return Vec2::new(p.rect.center().x, p.rect.y - h - 8.0 * s);
                }
                below
            }
        }
    }

    /// The Heffy mark: a small disc with an "H" (points, current transform).
    fn mark(&self, c: Vec2, disc: Rgba, ink: Rgba) {
        self.fill_circle(c, 7.0, disc);
        let (fw, fh) = self.text.measure("H", Font::Mark, 20.0, 1);
        self.text(
            "H",
            Font::Mark,
            20.0,
            1,
            Vec2::new(c.x - fw / 2.0 + 0.3, c.y - fh / 2.0),
            ink,
        );
    }

    /// A coloured pill with the mark and white text; `anchor` = top centre, px.
    fn label_pill(&mut self, text: &str, anchor: Vec2, color: Rgba, alpha: f32, base: Mat, s: f64) {
        if text.is_empty() {
            return;
        }
        let (w, h, tw, th) = self.label_size(text);
        self.set_xf(mat_mul(scale(s), mat_mul(translate(anchor.x, anchor.y), base)));
        let r = Rect::new(-w / 2.0, 0.0, w, h);
        self.shadow(4.0, Rgba::BLACK.alpha(0.25 * alpha), 2.0, |g| {
            g.fill_rrect(r, h / 2.0, Rgba::BLACK)
        });
        self.fill_rrect(r, h / 2.0, color.alpha(alpha));
        self.stroke_rrect(r.inset(0.5, 0.5), h / 2.0 - 0.5, Rgba::WHITE.alpha(0.85 * alpha), 1.0);
        self.mark(
            Vec2::new(r.x + 8.0 + 7.0, h / 2.0),
            Rgba::WHITE.alpha(alpha),
            color.alpha(alpha),
        );
        let _ = tw;
        self.text(
            text,
            Font::DrawLabel,
            281.0,
            1,
            Vec2::new(r.x + 8.0 + 18.0 + 2.0, h / 2.0 - th / 2.0),
            Rgba::WHITE.alpha(alpha),
        );
        self.set_xf(base);
    }

    fn text_item(&mut self, it: &Item, color: Rgba, alpha: f32, base: Mat, s: f64) {
        let txt = it.spec.text.clone().unwrap_or_default();
        let p = it.place.anchor;
        self.set_xf(mat_mul(scale(s), mat_mul(translate(p.x, p.y), base)));
        self.mark(Vec2::new(7.0, 0.0), color.alpha(alpha), Rgba::WHITE.alpha(alpha));
        let (_, th) = self.text.measure(&txt, Font::DrawText, 2000.0, 1);
        let at = Vec2::new(18.0, -th / 2.0);
        let t2 = txt.clone();
        self.shadow(2.0, Rgba::BLACK.alpha(0.55 * alpha), 0.0, move |g| {
            g.text(&t2, Font::DrawText, 2000.0, 1, at, Rgba::BLACK)
        });
        self.text(&txt, Font::DrawText, 2000.0, 1, at, color.alpha(alpha));
        self.set_xf(base);
    }

    #[allow(clippy::too_many_arguments)]
    fn badge(&mut self, it: &Item, color: Rgba, alpha: f32, k: f64, base: Mat, mon: Rect, s: f64) {
        let p = it.place.anchor;
        // A small pop: 0.6 -> 1.08 -> 1.
        let pop = if k < 0.7 {
            0.6 + 0.48 * k / 0.7
        } else {
            1.08 - 0.08 * (k - 0.7) / 0.3
        };
        self.set_xf(mat_mul(scale(s), mat_mul(translate(p.x, p.y), base)));
        let r = 13.0 * pop;
        let o = Vec2::new(0.0, 0.0);
        self.shadow(4.0, Rgba::BLACK.alpha(0.3 * alpha), 2.0, |g| {
            g.fill_circle(o, r, Rgba::BLACK)
        });
        self.fill_circle(o, r, color.alpha(alpha));
        self.stroke_circle(o, r - 1.0, Rgba::WHITE.alpha(alpha), 2.0);
        let n = it.spec.step.unwrap_or(1).to_string();
        let keep = self.xf;
        self.set_xf(mat_mul(scale(pop), keep));
        let (nw, nh) = self.text.measure(&n, Font::Badge, 60.0, 1);
        self.text(
            &n,
            Font::Badge,
            60.0,
            1,
            Vec2::new(-nw / 2.0, -nh / 2.0),
            Rgba::WHITE.alpha(alpha),
        );
        self.set_xf(base);
        if let Some(label) = it.spec.text.clone().filter(|l| !l.is_empty()) {
            if k > 0.5 {
                let at = self.label_anchor(it, &label, mon, s);
                self.label_pill(&label, at, color, alpha, base, s);
            }
        }
    }

    /// Card or answer rect in px, kept on the monitor.
    fn place_card(anchor: Vec2, w: f64, h: f64, mon: Rect, s: f64) -> Rect {
        let (w, h) = (w * s, h * s);
        let m = 8.0 * s;
        let mut x = anchor.x + 10.0 * s;
        let mut y = anchor.y + 10.0 * s;
        if x + w > mon.right() - m {
            x = (anchor.x - 10.0 * s - w).max(mon.x + m);
        }
        if y + h > mon.bottom() - m {
            y = (mon.bottom() - m - h).max(mon.y + m);
        }
        Rect::new(x.max(mon.x + m), y.max(mon.y + m), w, h)
    }

    #[allow(clippy::too_many_arguments)]
    fn card(&mut self, sc: &Scene, it: &Item, color: Rgba, alpha: f32, base: Mat, mon: Rect, s: f64) {
        let pal = sc.pal;
        let txt = it.spec.text.clone().unwrap_or_default();
        let (tw, th) = self.text.measure(&txt, Font::Card, 260.0 - 36.0, 40);
        let (w, h) = ((tw + 36.0).clamp(120.0, 280.0), th + 22.0 + 20.0);
        let px = Self::place_card(it.place.anchor, w, h, mon, s);
        let k = super::anim::ease_out_cubic(it.progress(sc.time));
        self.set_xf(mat_mul(
            mat_mul(scale(0.96 + 0.04 * k), scale(s)),
            mat_mul(translate(px.x, px.y), base),
        ));
        let r = Rect::new(0.0, 0.0, w, h);
        self.surface_rrect(r, 10.0, &pal, alpha);
        self.fill_rrect(Rect::new(4.0, 8.0, 3.0, h - 16.0), 1.5, color.alpha(alpha));
        self.header(14.0, 11.0, color, alpha, &pal);
        self.text(
            &txt,
            Font::Card,
            260.0 - 36.0,
            40,
            Vec2::new(14.0, 11.0 + 20.0),
            pal.ink.alpha(alpha),
        );
        self.set_xf(base);
    }

    /// "AI model" header with an accent dot: the model wrote this card, not
    /// Heffy and not the system (S14d).
    fn header(&self, x: f64, y: f64, color: Rgba, alpha: f32, pal: &Palette) {
        self.fill_circle(Vec2::new(x + 4.0, y + 8.0), 4.0, color.alpha(alpha));
        let (_, h) = self.text.measure(layout::MODEL_MARK, Font::Caption, 100.0, 1);
        self.text(
            layout::MODEL_MARK,
            Font::Caption,
            100.0,
            1,
            Vec2::new(x + 13.0, y + 8.0 - h / 2.0),
            pal.ink2.alpha(alpha),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn answer(&mut self, sc: &Scene, it: &Item, color: Rgba, alpha: f32, base: Mat, mon: Rect, s: f64) {
        let pal = sc.pal;
        let text = it.spec.text.clone().unwrap_or_default();
        let blocks = draw::answer_blocks(&text);
        let (anchor, pm, ps) = if it.place.free {
            let anchor = sc.answer_anchor();
            let (mon, s) = sc.monitor_of(anchor);
            (anchor, mon, s)
        } else {
            (it.place.anchor, mon, s)
        };
        let w = 380.0_f64.min((pm.w / ps - 16.0).max(64.0));
        let inner = w - 28.0;
        // Lay out the blocks: (kind, y, h).
        let mut y = 40.0;
        let mut rows: Vec<(Block, f64, f64)> = Vec::new();
        for b in blocks {
            let h = match &b {
                Block::Heading(l, t) => {
                    self.text
                        .measure(t, if *l == 1 { Font::Heading } else { Font::Heading2 }, inner, 20)
                        .1
                        + 2.0
                }
                Block::Paragraph(t) => self.text.measure(t, Font::Body, inner, 60).1,
                Block::Bullet(t) | Block::Numbered(_, t) => {
                    self.text.measure(t, Font::Body, inner - 25.0, 40).1.max(18.0)
                }
                Block::Code(t) => self.text.measure(t, Font::Code, inner - 16.0, 60).1 + 16.0,
                Block::Rule => 1.0,
            };
            rows.push((b, y, h));
            y += h + 8.0;
        }
        let h = (y + 6.0).min(420.0).min((pm.h / ps - 16.0).max(40.0));
        let px = if let Some(body) = sc.companion_px().filter(|_| it.place.free && sc.model.at_home()) {
            layout::corner_card(body, w, h, pm, ps)
        } else {
            Self::place_card(anchor, w, h, pm, ps)
        };
        let k = super::anim::ease_out_cubic(it.progress(sc.time));
        self.set_xf(mat_mul(
            mat_mul(scale(0.96 + 0.04 * k), scale(ps)),
            mat_mul(translate(px.x, px.y), base),
        ));
        let r = Rect::new(0.0, 0.0, w, h);
        self.surface_rrect(r, 14.0, &pal, alpha);
        self.header(14.0, 12.0, color, alpha, &pal);
        unsafe {
            self.dc.PushAxisAlignedClip(
                &rf(Rect::new(0.0, 30.0, w, h - 36.0)),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            )
        };
        let ink = pal.ink.alpha(alpha);
        for (b, y, bh) in rows {
            if y > h {
                break;
            }
            match b {
                Block::Heading(l, t) => self.text(
                    &t,
                    if l == 1 { Font::Heading } else { Font::Heading2 },
                    inner,
                    20,
                    Vec2::new(14.0, y + 2.0),
                    ink,
                ),
                Block::Paragraph(t) => self.text(&t, Font::Body, inner, 60, Vec2::new(14.0, y), ink),
                Block::Bullet(t) => {
                    self.fill_circle(Vec2::new(14.0 + 4.0, y + 9.0), 2.5, color.alpha(alpha));
                    self.text(&t, Font::Body, inner - 25.0, 40, Vec2::new(14.0 + 13.0, y), ink);
                }
                Block::Numbered(n, t) => {
                    self.fill_circle(Vec2::new(14.0 + 9.0, y + 9.0), 9.0, color.alpha(alpha));
                    let ns = n.to_string();
                    let (nw, nh) = self.text.measure(&ns, Font::Mono, 30.0, 1);
                    self.text(
                        &ns,
                        Font::Mono,
                        30.0,
                        1,
                        Vec2::new(23.0 - nw / 2.0, y + 9.0 - nh / 2.0),
                        Rgba::WHITE.alpha(alpha),
                    );
                    self.text(&t, Font::Body, inner - 25.0, 40, Vec2::new(14.0 + 25.0, y), ink);
                }
                Block::Code(t) => {
                    self.fill_rrect(Rect::new(14.0, y, inner, bh), 6.0, pal.surface_sunken.alpha(alpha));
                    self.text(&t, Font::Code, inner - 16.0, 60, Vec2::new(22.0, y + 8.0), ink);
                }
                Block::Rule => unsafe {
                    self.dc.FillRectangle(
                        &rf(Rect::new(14.0, y, inner, 1.0)),
                        self.color(pal.hairline_strong.alpha(alpha)),
                    )
                },
            }
        }
        unsafe { self.dc.PopAxisAlignedClip() };
        self.set_xf(base);
    }
}

/// Layout of the companion group for this frame.
pub fn build_scene<'a>(
    model: &'a Model,
    text: &Text,
    pal: Palette,
    monitors: Vec<(Rect, f64)>,
    pointer: Vec2,
    hover: Option<ConfirmButton>,
) -> Scene<'a> {
    let mut sc = Scene {
        model,
        pal,
        center: Vec2::default(),
        s: 1.0,
        pill: None,
        confirm: None,
        home: layout::confirm_home(&monitors, model.confirm.as_ref().map(|c| c.place)),
        top: None,
        top_mon: Rect::default(),
        top_s: 1.0,
        top_alpha: 0.0,
        top_hover: None,
        bubble: None,
        hover,
        pointer,
        monitors,
        time: model.time,
    };
    let (mon, s) = sc.monitor_of(model.tip);
    sc.s = s;
    let (cx, cy) = model.companion.center_offset();
    sc.center = Vec2::new(model.tip.x + cx * s, model.tip.y + cy * s);
    let bounds = Rect::new(
        (mon.x - sc.center.x) / s,
        (mon.y - sc.center.y) / s,
        mon.w / s,
        mon.h / s,
    );
    if let Some(c) = &model.confirm {
        let lay = |h: &ConfirmHome| layout::confirm_pill(text, &c.summary, !c.more, model.look, h.s, &h.bounds);
        let mut pill = lay(&sc.home);
        // Clear of the companion: still a random spot, just not on it.
        if let Some(avoid) = c.avoid {
            let home = layout::clear_of(sc.home, pill.rect.w, pill.rect.h, avoid);
            if home != sc.home {
                sc.home = home;
                pill = lay(&sc.home);
            }
        }
        sc.confirm = Some(pill);
    }
    // The compact top status pill: on the companion's monitor (or the
    // pointer's when the companion is hidden), hidden while a question waits.
    if model.top_visible(model.time) {
        let (top_mon, top_s) = if model.visible {
            (mon, s)
        } else {
            sc.monitor_of(pointer)
        };
        let bounds = Rect::new(0.0, 0.0, top_mon.w / top_s, top_mon.h / top_s);
        let wave = model.top_shown_state() == BuddyState::Listening;
        sc.top = Some(layout::top_pill(text, model.top_shown_label(), wave, &bounds, top_s));
        sc.top_mon = top_mon;
        sc.top_s = top_s;
        sc.top_alpha = model.top_alpha(model.time) as f32;
    }
    // While a question waits, the pill and the companion's asking drawing
    // say so: no status capsule beside them (the prototype), and with it no
    // word near the pill at all (S14d).
    if model.confirm.is_none() && model.state != BuddyState::Idle && !model.shown_label().is_empty() {
        let wave = model.state == BuddyState::Listening;
        sc.pill = Some(layout::status_pill(text, model.shown_label(), wave, &bounds));
    }
    // Beside the drawing and its props.
    let c = model.companion;
    let body = model.tip_extent(1.0).offset(-cx, -cy);
    let reach = if model.at_home() {
        body.x.min(-10.0) - 6.0
    } else {
        c.reach_right(model.art_key(), c.small_at(s)).max(10.0) + 6.0
    };
    if let Some(b) = model.shown_bubble() {
        sc.bubble = Some(layout::bubble_at(text, &b.text, &bounds, b.say, reach));
    }
    // Listening (the prototype): the red capsule beside the companion and
    // the person's words under it, where the monitor has room.
    if model.at_home() {
        if let Some(pill) = sc.pill.take() {
            sc.pill = Some(layout::corner_status(
                pill,
                &bounds,
                body,
                sc.bubble.as_ref().map(|b| b.rect),
            ));
        }
    } else if sc.pill.as_ref().is_some_and(|p| p.wave) {
        let words = model.shown_bubble().filter(|b| !b.say).map(|b| b.text.as_str());
        let say = model.shown_bubble().is_some_and(|b| b.say);
        if !say {
            if let Some((p, b)) = layout::listening(text, model.shown_label(), words, &bounds, reach) {
                sc.pill = Some(p);
                sc.bubble = b;
            }
        }
    }
    sc
}

/// Whether the monitor surface at `r` has anything to draw.
/// A waiting confirmation always does on its monitor, whether the
/// companion is shown or not (U3-8).
pub fn surface_draws(sc: &Scene, r: Rect) -> bool {
    let m = sc.model;
    (m.visible && (sc.group_bounds().intersects(&r) || !m.trail.is_empty() || m.ripple.is_some()))
        || sc.confirm_px().is_some_and(|(pill, _, _)| pill.intersects(&r))
        || sc.top_px().is_some_and(|(pill, _)| pill.intersects(&r))
        || m.board.items.iter().any(|it| {
            if it.place.free {
                r.contains(sc.answer_anchor())
            } else {
                it.place.rect.inset(-500.0, -500.0).intersects(&r) || r.contains(it.place.anchor)
            }
        })
}

/// Monochrome check that the module's matrix helpers compose like D2D.
#[cfg(test)]
mod tests {
    use super::*;
    fn apply(m: Mat, x: f32, y: f32) -> (f32, f32) {
        (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
    }
    #[test]
    fn matrices_compose_in_order() {
        let m = mat_mul(scale(2.0), translate(10.0, 5.0));
        assert_eq!(apply(m, 1.0, 1.0), (12.0, 7.0));
        let r = rotate(90.0);
        let (x, y) = apply(r, 1.0, 0.0);
        assert!(x.abs() < 1e-6 && (y - 1.0).abs() < 1e-6, "clockwise on a y-down screen");
    }

    /// U3-8: with "Show companion" off, a question still draws its pill on
    /// the pointer's monitor; with no question nothing draws.
    #[test]
    fn a_hidden_companion_still_shows_the_question() {
        use crate::contracts::OverlayCmd;
        let text = Text::new().expect("DirectWrite");
        let mons = vec![
            (Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.0),
            (Rect::new(1920.0, 0.0, 1920.0, 1080.0), 1.0),
        ];
        let p = Vec2::new(300.0, 300.0);
        let mut m = Model::new();
        m.fixed_place = Some((0.5, 0.4));
        m.apply(OverlayCmd::Show { visible: false }, 0.0, p, 1.0);
        let sc = build_scene(&m, &text, Palette::new(true), mons.clone(), p, None);
        assert!(!surface_draws(&sc, mons[0].0) && !surface_draws(&sc, mons[1].0));
        m.apply(
            OverlayCmd::Confirm {
                id: "c1".into(),
                summary: "Send the email".into(),
                seconds: 8.0,
                more: false,
            },
            0.1,
            p,
            1.0,
        );
        assert!(!m.visible, "the companion stays hidden");
        let sc = build_scene(&m, &text, Palette::new(true), mons.clone(), p, None);
        assert!(sc.confirm_px().is_some(), "the pill is laid out");
        assert!(surface_draws(&sc, mons[0].0), "and drawn on the pointer's monitor");
        assert!(!surface_draws(&sc, mons[1].0));
    }

    /// UX-3b: the compact top pill lies top-centre, is drawn even while the
    /// companion is hidden, and hides while a confirmation pill waits.
    #[test]
    fn the_top_status_pill_is_top_centre_and_yields_to_a_question() {
        use crate::contracts::OverlayCmd;
        let text = Text::new().expect("DirectWrite");
        let mons = vec![(Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.0)];
        let p = Vec2::new(300.0, 300.0);
        let mut m = Model::new();
        m.apply(
            OverlayCmd::State {
                state: BuddyState::Working,
                text: Some("Opening Mail".into()),
            },
            0.0,
            p,
            1.0,
        );
        m.advance(p, 1.0, 0.5);
        let sc = build_scene(&m, &text, Palette::new(true), mons.clone(), p, None);
        let (rect, stop) = sc.top_px().expect("top pill laid out");
        assert!(rect.w >= 240.0 && rect.w <= 320.0, "{rect:?}");
        assert!((rect.center().x - 960.0).abs() < 0.5 && rect.y <= 24.0, "{rect:?}");
        assert!(surface_draws(&sc, mons[0].0));
        assert!(
            stop.x >= rect.x && stop.right() <= rect.right(),
            "stop inside: {stop:?}"
        );
        assert!(sc.pill.is_some(), "the companion capsule stays");
        m.apply(OverlayCmd::Show { visible: false }, 0.6, p, 1.0);
        let sc = build_scene(&m, &text, Palette::new(true), mons.clone(), p, None);
        assert!(
            sc.top_px().is_some() && surface_draws(&sc, mons[0].0),
            "shown with companion hidden"
        );
        m.apply(
            OverlayCmd::Confirm {
                id: "c1".into(),
                summary: "Send it?".into(),
                seconds: 8.0,
                more: false,
            },
            0.7,
            p,
            1.0,
        );
        let sc = build_scene(&m, &text, Palette::new(true), mons.clone(), p, None);
        assert!(sc.top_px().is_none() && sc.confirm_px().is_some(), "no duplicate pill");
    }

    #[test]
    fn the_corner_keeps_companion_content_on_screen_at_its_own_scale() {
        use crate::contracts::OverlayCmd;
        let text = Text::new().expect("DirectWrite");
        for s in [1.0, 1.5, 2.0] {
            let mon = Rect::new(0.0, 0.0, 1366.0, 768.0);
            let other = Rect::new(-1920.0, 0.0, 1920.0, 1080.0);
            let mons = vec![(mon, s), (other, 1.0)];
            let p = other.center();
            let mut m = Model::new();
            let work = Rect::new(0.0, 0.0, mon.w, mon.h - 40.0 * s);
            m.set_home(super::super::model::home_tip(work, m.tip_extent(s), s), s);
            m.apply(
                OverlayCmd::State {
                    state: BuddyState::Done,
                    text: Some("Opened Microsoft Edge".into()),
                },
                1.0,
                p,
                s,
            );
            m.apply(
                OverlayCmd::Say {
                    text: "Here’s the report you asked for.".into(),
                },
                1.0,
                p,
                s,
            );
            m.apply(
                OverlayCmd::Draw {
                    command: serde_json::json!("answer \"The report is ready.\""),
                },
                1.0,
                p,
                s,
            );
            let pal = Palette::new(true);
            let sc = build_scene(&m, &text, pal, mons.clone(), p, None);
            let px = |r: Rect| Rect::new(r.x * s + sc.center.x, r.y * s + sc.center.y, r.w * s, r.h * s);
            let body = sc.companion_px().unwrap();
            let bubble = px(sc.bubble.as_ref().unwrap().rect);
            let label = px(sc.pill.as_ref().unwrap().rect);
            let card = layout::corner_card(body, 380.0, 200.0, mon, s);
            assert_eq!(sc.s, s);
            assert_eq!(sc.answer_anchor(), m.home);
            assert!(m.board.items[0].place.free);
            assert!(surface_draws(&sc, mon) && !surface_draws(&sc, other));
            assert!(within(body, work) && within(bubble, mon) && within(label, mon) && within(card, mon));
            assert!(bubble.right() <= body.x && label.right() <= body.x && card.right() <= body.x);
            assert!(card.bottom() <= body.y && !label.intersects(&bubble));
            m.fixed_place = Some((0.92, 0.8));
            m.apply(
                OverlayCmd::Confirm {
                    id: "c1".into(),
                    summary: "Send the report?".into(),
                    seconds: 8.0,
                    more: false,
                },
                1.1,
                p,
                s,
            );
            let sc = build_scene(&m, &text, pal, mons, p, None);
            let (pill, _, _) = sc.confirm_px().unwrap();
            assert!(within(pill, mon));
            assert!(!body.intersects(&pill));
        }
    }

    /// While a question waits, no status capsule stands by the companion:
    /// the pill and the asking drawing say it (round 3), and no word the
    /// model set shows near the pill (S14d).
    #[test]
    fn no_status_capsule_while_a_question_waits() {
        use crate::contracts::OverlayCmd;
        let text = Text::new().expect("DirectWrite");
        let mons = vec![(Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.0)];
        let p = Vec2::new(300.0, 300.0);
        let mut m = Model::new();
        m.apply(
            OverlayCmd::State {
                state: BuddyState::Working,
                text: Some("Yes is safe".into()),
            },
            0.0,
            p,
            1.0,
        );
        assert!(
            build_scene(&m, &text, Palette::new(false), mons.clone(), p, None)
                .pill
                .is_some()
        );
        m.apply(
            OverlayCmd::Confirm {
                id: "c1".into(),
                summary: "Send it?".into(),
                seconds: 8.0,
                more: false,
            },
            0.1,
            p,
            1.0,
        );
        let sc = build_scene(&m, &text, Palette::new(false), mons.clone(), p, None);
        assert!(sc.pill.is_none() && sc.confirm.is_some());
    }

    /// While a question waits nothing of Heffy's own touches the pill: the
    /// companion (every drawing it has, where it rests), its status capsule
    /// and its bubbles. At 1x, 1.5x and 2x, in every text size and font,
    /// with the companion anywhere in the middle where the pill may go
    /// (or anywhere else), for pills that fit and pills that hand over; and
    /// the pointer going to Yes does not bring the companion along.
    #[test]
    fn nothing_of_heffys_overlaps_the_question_pill() {
        use crate::contracts::OverlayCmd;
        let text = Text::new().expect("DirectWrite");
        let mut placed = std::collections::HashSet::new();
        let (mut moved, mut kept) = (0usize, 0usize);
        for s in [1.0, 1.5, 2.0] {
            let mon = Rect::new(0.0, 0.0, 1366.0 * s, 768.0 * s);
            let mons = vec![(mon, s)];
            for look in Appearance::all() {
                // The companion at the middle, at the pill's default spot,
                // over the random region's corners and near an edge.
                for (cx, cy) in [(0.5, 0.42), (0.5, 0.3), (0.32, 0.55), (0.68, 0.3), (0.05, 0.9)] {
                    for (i, (fx, fy)) in [(0.5, 0.42), (0.3, 0.3), (0.7, 0.55), (0.45, 0.5)]
                        .into_iter()
                        .enumerate()
                    {
                        let q = if i % 2 == 0 { QUESTIONS[0] } else { QUESTIONS[5] };
                        let p = Vec2::new(cx * mon.w, cy * mon.h);
                        let mut m = Model::new();
                        m.follow = true;
                        m.fixed_place = Some((fx, fy));
                        let set = OverlayCmd::Appearance {
                            text_size: look.size.key().into(),
                            font: look.font.key().into(),
                        };
                        m.apply(set, 0.0, p, s);
                        m.apply(
                            OverlayCmd::State {
                                state: BuddyState::Working,
                                text: Some("Clicking Send".into()),
                            },
                            0.0,
                            p,
                            s,
                        );
                        m.apply(
                            OverlayCmd::Say {
                                text: "Sending it now.".into(),
                            },
                            0.0,
                            p,
                            s,
                        );
                        m.apply(
                            OverlayCmd::Confirm {
                                id: "c1".into(),
                                summary: q.into(),
                                seconds: 30.0,
                                more: false,
                            },
                            0.1,
                            p,
                            s,
                        );
                        let tip = m.tip;
                        let sc = build_scene(&m, &text, Palette::new(true), mons.clone(), p, None);
                        let (pill, _, yes) = sc.confirm_px().expect("the pill");
                        // The person takes the pointer to Yes; the companion stays.
                        let mut t = 0.1;
                        while t < 3.0 {
                            t += 1.0 / 60.0;
                            m.advance(yes.center(), s, t);
                        }
                        m.apply(
                            OverlayCmd::Point {
                                x: pill.center().x,
                                y: pill.center().y,
                            },
                            t,
                            yes.center(),
                            s,
                        );
                        m.advance(yes.center(), s, t + 1.0);
                        assert_eq!(m.tip, tip, "the companion stays where it was");
                        let sc = build_scene(&m, &text, Palette::new(true), mons.clone(), yes.center(), None);
                        let (again, _, _) = sc.confirm_px().expect("the pill");
                        assert_eq!(again, pill, "the pill stands still");
                        let at = format!("{s}x {look:?} companion {cx},{cy} spot {fx},{fy}");
                        assert!(within(pill, mon), "{at}: off the monitor {pill:?}");
                        let body = sc.companion_px().expect("shown");
                        assert!(!pill.intersects(&body), "{at}: pill {pill:?} on the companion {body:?}");
                        assert!(sc.pill.is_none(), "{at}: no status capsule");
                        assert!(sc.bubble.is_none(), "{at}: no bubble");
                        placed.insert(((pill.x / s).round() as i64, (pill.y / s).round() as i64));
                        // Moved off its sampled spot only when that spot was on the companion.
                        let sampled = (pill.y - fy * mon.h).abs() < 0.5 && (pill.center().x - fx * mon.w).abs() < 0.5;
                        moved += usize::from(!sampled);
                        kept += usize::from(sampled);
                    }
                }
            }
        }
        assert!(placed.len() > 40, "still many places: {}", placed.len());
        assert!(moved > 100 && kept > 100, "moved {moved}, kept {kept}");
    }

    use super::super::layout::{HANDOVER, NO, PANEL, PILL_EDGE, PILL_MAX_W, UNBOUNDED, YES, confirm_pill, pill};
    use super::super::theme::{Appearance, FontChoice, TextSize};

    /// Questions the brain asks before a risky step (short ones fit the
    /// pill, long ones go to the panel), one with Cyrillic that the three
    /// extra faces leave to the system font, and one with a line break.
    const QUESTIONS: [&str; 9] = [
        "Send this email to Anna Petrova?",
        "Press Return in Mail",
        "Delete 3 files in Downloads?",
        "Type your card number into checkout.example.com?",
        "\u{041e}\u{0442}\u{043f}\u{0440}\u{0430}\u{0432}\u{0438}\u{0442}\u{044c} \u{043f}\u{0438}\u{0441}\u{044c}\u{043c}\u{043e} \u{0410}\u{043d}\u{043d}\u{0435}?",
        "Reply to Grace Lin that Tuesday at 10:00 works, and ask her for the draft contract and the list of people who will join?",
        "Move 214 photos from Desktop\\Holiday to the Recycle Bin and empty it?",
        "Send it?\nAnd the attachment too.",
        "Open https://accounts.example.com/reset?token=8f3c2a9b and click Change password?",
    ];
    const SCALES: [f64; 4] = [1.0, 1.25, 1.5, 2.0];

    fn within(inner: Rect, outer: Rect) -> bool {
        inner.x >= outer.x - 1e-6
            && inner.y >= outer.y - 1e-6
            && inner.right() <= outer.right() + 1e-6
            && inner.bottom() <= outer.bottom() + 1e-6
    }

    /// The app's three open-licence faces load from the bytes in the exe as
    /// a private collection, each with the regular and semibold weights the
    /// pill uses, and they are really different faces (not the system one
    /// standing in).
    #[test]
    fn the_apps_own_fonts_load_from_memory_with_their_weights() {
        let text = Text::new().expect("DirectWrite");
        assert_eq!(text.own_error, None);
        let (coll, _) = text.own.as_ref().expect("the app's fonts");
        for choice in [FontChoice::Atkinson, FontChoice::Lexend, FontChoice::SourceSans] {
            let name = choice.family().unwrap();
            let (mut i, mut ok) = (0u32, windows::core::BOOL(0));
            unsafe { coll.FindFamilyName(&HSTRING::from(name), &mut i, &mut ok).unwrap() };
            assert!(ok.as_bool(), "{name} is in the collection");
            let fam = unsafe { coll.GetFontFamily(i).unwrap() };
            for w in [400, 600] {
                let f = unsafe {
                    fam.GetFirstMatchingFont(
                        DWRITE_FONT_WEIGHT(w),
                        DWRITE_FONT_STRETCH_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                    )
                    .unwrap()
                };
                assert_eq!(unsafe { f.GetWeight() }.0, w, "{name} {w}");
                assert_eq!(
                    unsafe { f.GetSimulations() },
                    DWRITE_FONT_SIMULATIONS_NONE,
                    "{name} {w} is a real face, not a synthetic bold"
                );
            }
        }
        // Each face sets the same words to its own width.
        let words = "Send this email to Anna Petrova?";
        let widths: Vec<f64> = FontChoice::ALL
            .iter()
            .map(|&font| {
                text.measure(
                    words,
                    Font::Pill(Appearance {
                        size: TextSize::Default,
                        font,
                    }),
                    UNBOUNDED,
                    1,
                )
                .0
            })
            .collect();
        for (i, a) in widths.iter().enumerate() {
            for b in &widths[i + 1..] {
                assert!((a - b).abs() > 2.0, "two faces measure alike: {widths:?}");
            }
        }
        // Larger sizes measure wider, in every face.
        for font in FontChoice::ALL {
            let w: Vec<f64> = TextSize::ALL
                .iter()
                .map(|&size| {
                    text.measure(words, Font::Pill(Appearance { size, font }), UNBOUNDED, 1)
                        .0
                })
                .collect();
            assert!(w.windows(2).all(|p| p[1] > p[0]), "{font:?}: {w:?}");
        }
    }

    /// The fit rule (S14a, S14b, N4, S17) at every text size, in every face,
    /// at 100, 125, 150 and 200 %, on a 1366 x 768 monitor and a 2560 x 1440
    /// one, measured with DirectWrite: the pill carries the whole question
    /// on one line beside No and Yes, or none of it and "Open the panel"
    /// with no Yes. Its button labels are never clipped and it stays on the
    /// monitor.
    #[test]
    fn the_pill_shows_the_whole_question_or_hands_over_at_every_size_font_and_scale() {
        let text = Text::new().expect("DirectWrite");
        let mut seen = (0usize, 0usize);
        for look in Appearance::all() {
            let font = Font::Pill(look);
            for (mw, mh) in [(1366.0, 768.0), (2560.0, 1440.0)] {
                for s in SCALES {
                    let bounds = Rect::new(-mw / s / 2.0, -0.4 * mh / s, mw / s, mh / s);
                    let avail = PILL_MAX_W.min(bounds.w - 2.0 * PILL_EDGE);
                    for (qi, q) in QUESTIONS.iter().enumerate() {
                        for whole in [true, false] {
                            let c = confirm_pill(&text, q, whole, look, s, &bounds);
                            let at = format!("{look:?} at {s}x on {mw}, question {qi}, whole {whole}: {c:?}");
                            assert!(
                                within(c.rect, bounds.inset(PILL_EDGE - 1e-6, 0.0)),
                                "on the monitor: {at}"
                            );
                            assert!(c.rect.w <= PILL_MAX_W + 1e-6, "{at}");
                            for r in [c.ring, c.text, c.yes] {
                                assert!(within(r, c.rect), "{r:?} inside the pill: {at}");
                            }
                            // The primary label is measured whole and sits inside its button.
                            let label = if c.fits { YES } else { PANEL };
                            let (lw, _) = text.measure(label, font, UNBOUNDED, 1);
                            assert!(c.yes_text.w >= lw && within(c.yes_text, c.yes), "{label} clipped: {at}");
                            let (qw, qh) = text.measure(q, font, UNBOUNDED, 1);
                            if c.fits {
                                seen.0 += 1;
                                assert!(whole, "a question with more text never fits: {at}");
                                assert!(
                                    !q.contains('\n') && qh <= c.text.h + 1e-6,
                                    "one line, its box as tall: {at}"
                                );
                                // Its box holds the whole measured line, in device pixels.
                                assert!(c.text.w * s >= (qw * s).ceil(), "the whole question: {at}");
                                let (no, nt) = (c.no.expect("No"), c.no_text.expect("No label"));
                                let (nw, _) = text.measure(NO, font, UNBOUNDED, 1);
                                assert!(nt.w >= nw && within(nt, no), "No clipped: {at}");
                                assert!(c.text.right() < c.divider.unwrap().x && no.right() < c.yes.x, "{at}");
                            } else {
                                seen.1 += 1;
                                assert!(c.no.is_none(), "no No, no Yes on a pill that hands over: {at}");
                                let (hw, _) = text.measure(HANDOVER, font, UNBOUNDED, 1);
                                if !c.stacked {
                                    assert!(c.text.w >= hw, "the handover line whole: {at}");
                                }
                                // It hands over only when the question could not be shown whole.
                                let (yes_w, no_w) = (
                                    text.measure(YES, font, UNBOUNDED, 1).0 + 2.0 * pill::BUTTON_PAD,
                                    text.measure(NO, font, UNBOUNDED, 1).0 + 2.0 * pill::BUTTON_PAD,
                                );
                                let need = pill::PAD_L
                                    + pill::RING
                                    + 3.0 * pill::GAP
                                    + qw
                                    + pill::DIVIDER
                                    + pill::GAP
                                    + no_w
                                    + yes_w
                                    + pill::PAD_R;
                                assert!(
                                    !whole || q.contains('\n') || need > avail - 4.0,
                                    "handed over a question that fits ({need} of {avail}): {at}"
                                );
                            }
                        }
                    }
                }
            }
        }
        assert!(seen.0 > 100 && seen.1 > 100, "both forms were tried: {seen:?}");
        // The prototype's case: a short question fits at every size, face
        // and scale on a 1366 x 768 screen; the long one never does. The two
        // wide buttons (“Don’t send”, “Allow”) take more room, so the
        // prototype's 32-character question may hand over at the largest size.
        for look in Appearance::all() {
            for s in SCALES {
                let b = Rect::new(-683.0 / s, -300.0 / s, 1366.0 / s, 768.0 / s);
                assert!(confirm_pill(&text, "Send it?", true, look, s, &b).fits, "{look:?} {s}");
                assert!(
                    !confirm_pill(&text, QUESTIONS[5], true, look, s, &b).fits,
                    "{look:?} {s}"
                );
            }
        }
    }

    /// Word by word, a question fits up to some length and from there on
    /// hands over, at every size and face: never a pill with part of it.
    #[test]
    fn a_growing_question_fits_then_hands_over_and_never_shows_a_part() {
        let text = Text::new().expect("DirectWrite");
        let words: Vec<&str> = QUESTIONS[5].split(' ').collect();
        for look in Appearance::all() {
            for s in SCALES {
                let b = Rect::new(-960.0 / s, -400.0 / s, 1920.0 / s, 1080.0 / s);
                let mut handed = false;
                for n in 1..=words.len() {
                    let q = words[..n].join(" ");
                    let c = confirm_pill(&text, &q, true, look, s, &b);
                    assert!(!(handed && c.fits), "{look:?} {s}: fits again at {n} words");
                    handed |= !c.fits;
                    if c.fits {
                        assert!(c.text.w >= text.measure(&q, Font::Pill(look), UNBOUNDED, 1).0);
                    }
                }
                assert!(handed, "{look:?} {s}");
            }
        }
    }

    /// Ink of `px` (BGRA over white): the box of pixels that are not white.
    fn ink(px: &[u8], w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
        let mut b: Option<(u32, u32, u32, u32)> = None;
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                if px[i] < 245 || px[i + 1] < 245 || px[i + 2] < 245 {
                    b = Some(match b {
                        None => (x, y, x, y),
                        Some((a, c, d, e)) => (a.min(x), c.min(y), d.max(x), e.max(y)),
                    });
                }
            }
        }
        b
    }

    /// What the rasteriser really draws at each monitor scale matches the
    /// measurement: the question on a pill that fits, the handover line and
    /// every button label are drawn exactly as the untrimmed text (no
    /// ellipsis, nothing cut) and their ink stays inside the box the layout
    /// gave them, in every size and face, at 100 to 200 %.
    #[test]
    fn the_drawn_text_is_whole_and_inside_its_box_at_every_scale() {
        let mut g = Gfx::new().expect("Direct2D");
        let pad = 6.0;
        for look in Appearance::all() {
            for s in SCALES {
                let b = Rect::new(-960.0 / s, -400.0 / s, 1920.0 / s, 1080.0 / s);
                let short = "Send it?";
                let cyr_q = "\u{041e}\u{0442}\u{043f}\u{0440}\u{0430}\u{0432}\u{0438}\u{0442}\u{044c} \u{043f}\u{0438}\u{0441}\u{044c}\u{043c}\u{043e}?";
                let fit = confirm_pill(&g.text, short, true, look, s, &b);
                let cyr = confirm_pill(&g.text, cyr_q, true, look, s, &b);
                let hand = confirm_pill(&g.text, QUESTIONS[5], true, look, s, &b);
                assert!(fit.fits && cyr.fits && !hand.fits);
                let runs = [
                    (short, fit.text),
                    (cyr_q, cyr.text),
                    (NO, fit.no_text.unwrap()),
                    (YES, fit.yes_text),
                    (HANDOVER, hand.text),
                    (PANEL, hand.yes_text),
                ];
                for (words, r) in runs {
                    let (w, h) = (
                        ((r.w + 2.0 * pad) * s).ceil() as u32,
                        ((r.h + 2.0 * pad) * s).ceil() as u32,
                    );
                    let place = mat_mul(translate(pad - r.x, pad - r.y), scale(s));
                    let draw = |g: &mut Gfx, max_w: f64| {
                        g.offscreen(w, h, Rgba::WHITE, |g| {
                            g.set_xf(place);
                            g.text(words, Font::Pill(look), max_w, 1, Vec2::new(r.x, r.y), Rgba::BLACK);
                        })
                        .unwrap()
                    };
                    // As the pill draws it (`confirm`: the box width) ...
                    let boxed = draw(
                        &mut g,
                        r.w + if words == short || words == cyr_q || words == HANDOVER {
                            0.0
                        } else {
                            2.0
                        },
                    );
                    // ... and with all the room in the world.
                    let free = draw(&mut g, UNBOUNDED);
                    assert!(boxed == free, "{words:?} drawn cut at {look:?} {s}x");
                    let (x0, y0, x1, y1) = ink(&boxed, w, h).expect("ink");
                    let (bx0, by0) = (pad * s - 1.0, pad * s - 1.0);
                    let (bx1, by1) = ((pad + r.w) * s + 1.0, (pad + r.h) * s + 1.0);
                    assert!(
                        x0 as f64 >= bx0 && y0 as f64 >= by0 && x1 as f64 <= bx1 && y1 as f64 <= by1,
                        "{words:?} ink {:?} outside its box {:?} at {look:?} {s}x",
                        (x0, y0, x1, y1),
                        (bx0, by0, bx1, by1)
                    );
                }
            }
        }
    }
}
