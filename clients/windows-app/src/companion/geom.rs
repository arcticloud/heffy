// Path data of companion art, pure Rust with no dependencies: included by
// `companion/mod.rs` (the overlay and the pages) and by build.rs (the exe's
// icon), so both read the same shapes.
//
// The asset tool (`companions/tools/svg2companion.py`) writes every path as
// absolute M, L, C, Q, A and Z commands; this reads exactly that.

/// One path command, absolute coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f64, f64),
    Line(f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Quad(f64, f64, f64, f64),
    /// rx, ry, x-axis rotation (degrees), large arc, sweep (clockwise on
    /// screen), end point.
    Arc(f64, f64, f64, bool, bool, f64, f64),
    Close,
}

/// The longest path data a shape may have, in bytes.
pub const MAX_PATH_BYTES: usize = 16 * 1024;

/// Reads `d`. Errors name what is wrong; nothing is guessed.
pub fn parse_d(d: &str) -> Result<Vec<Seg>, String> {
    if d.len() > MAX_PATH_BYTES {
        return Err("path data is too long".into());
    }
    let b = d.as_bytes();
    let mut i = 0usize;
    let mut out = Vec::new();
    let mut cmd: Option<u8> = None;
    let mut have_start = false;
    let skip = |i: &mut usize| {
        while *i < b.len() && (b[*i] == b' ' || b[*i] == b',' || b[*i] == b'\n' || b[*i] == b'\t' || b[*i] == b'\r') {
            *i += 1;
        }
    };
    let num = |i: &mut usize| -> Result<f64, String> {
        skip(i);
        let start = *i;
        if *i < b.len() && (b[*i] == b'-' || b[*i] == b'+') {
            *i += 1;
        }
        while *i < b.len() && (b[*i].is_ascii_digit() || b[*i] == b'.') {
            *i += 1;
        }
        if *i < b.len() && (b[*i] == b'e' || b[*i] == b'E') {
            *i += 1;
            if *i < b.len() && (b[*i] == b'-' || b[*i] == b'+') {
                *i += 1;
            }
            while *i < b.len() && b[*i].is_ascii_digit() {
                *i += 1;
            }
        }
        let s = std::str::from_utf8(&b[start..*i]).map_err(|_| "bad number".to_string())?;
        let v: f64 = s.parse().map_err(|_| format!("bad number {s:?}"))?;
        if !v.is_finite() || v.abs() > 1.0e5 {
            return Err(format!("number out of range: {s}"));
        }
        Ok(v)
    };
    let flag = |i: &mut usize| -> Result<bool, String> {
        skip(i);
        match b.get(*i) {
            Some(b'0') => {
                *i += 1;
                Ok(false)
            }
            Some(b'1') => {
                *i += 1;
                Ok(true)
            }
            _ => Err("arc flag must be 0 or 1".into()),
        }
    };
    loop {
        skip(&mut i);
        if i >= b.len() {
            break;
        }
        if b[i].is_ascii_alphabetic() {
            cmd = Some(b[i]);
            i += 1;
            if b[i - 1] == b'Z' {
                if !have_start {
                    return Err("Z before M".into());
                }
                out.push(Seg::Close);
                continue;
            }
        }
        let c = cmd.ok_or("path data must start with M")?;
        if c != b'M' && !have_start {
            return Err("path data must start with M".into());
        }
        let seg = match c {
            b'M' => {
                have_start = true;
                let s = Seg::Move(num(&mut i)?, num(&mut i)?);
                cmd = Some(b'L');
                s
            }
            b'L' => Seg::Line(num(&mut i)?, num(&mut i)?),
            b'C' => Seg::Cubic(num(&mut i)?, num(&mut i)?, num(&mut i)?, num(&mut i)?, num(&mut i)?, num(&mut i)?),
            b'Q' => Seg::Quad(num(&mut i)?, num(&mut i)?, num(&mut i)?, num(&mut i)?),
            b'A' => {
                let rx = num(&mut i)?;
                let ry = num(&mut i)?;
                let rot = num(&mut i)?;
                let large = flag(&mut i)?;
                let sweep = flag(&mut i)?;
                Seg::Arc(rx.abs(), ry.abs(), rot, large, sweep, num(&mut i)?, num(&mut i)?)
            }
            other => return Err(format!("path command {} is not used in companion art", other as char)),
        };
        out.push(seg);
        if out.len() > 4096 {
            return Err("path has too many segments".into());
        }
    }
    if out.is_empty() {
        return Err("empty path".into());
    }
    Ok(out)
}

/// An arc segment of an SVG path: rx, ry, rotation, large arc, sweep, end point.
pub type ArcSeg = (f64, f64, f64, bool, bool, f64, f64);

/// An arc's centre form: centre, radii, cos and sin of the rotation, start angle and sweep.
pub type ArcCenter = (f64, f64, f64, f64, f64, f64, f64, f64);

/// An arc's centre form (SVG implementation notes F.6.5): centre, radii
/// (scaled up when too small), cos and sin of the rotation, start angle and
/// sweep, radians.
pub fn arc_center(from: (f64, f64), seg: ArcSeg) -> Option<ArcCenter> {
    let (rx, ry, rot, large, sweep, x2, y2) = seg;
    let (x1, y1) = from;
    if rx == 0.0 || ry == 0.0 || (x1 == x2 && y1 == y2) {
        return None;
    }
    let (s, c) = rot.to_radians().sin_cos();
    let (dx, dy) = ((x1 - x2) / 2.0, (y1 - y2) / 2.0);
    let (x1p, y1p) = (c * dx + s * dy, -s * dx + c * dy);
    let (mut rx, mut ry) = (rx, ry);
    let lam = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry);
    if lam > 1.0 {
        rx *= lam.sqrt();
        ry *= lam.sqrt();
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut k = if den > 0.0 { (num / den).max(0.0).sqrt() } else { 0.0 };
    if large == sweep {
        k = -k;
    }
    let (cxp, cyp) = (k * rx * y1p / ry, -k * ry * x1p / rx);
    let cx = c * cxp - s * cyp + (x1 + x2) / 2.0;
    let cy = s * cxp + c * cyp + (y1 + y2) / 2.0;
    let ang = |ux: f64, uy: f64, vx: f64, vy: f64| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    let t1 = ang(1.0, 0.0, (x1p - cxp) / rx, (y1p - cyp) / ry);
    let mut dt = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry);
    if !sweep && dt > 0.0 {
        dt -= std::f64::consts::TAU;
    } else if sweep && dt < 0.0 {
        dt += std::f64::consts::TAU;
    }
    Some((cx, cy, rx, ry, c, s, t1, dt))
}

/// Polylines (one per subpath, closed ones end at their start) through
/// the segments, `tol` units apart at most along curves.
pub fn flatten(segs: &[Seg], tol: f64) -> Vec<(Vec<(f64, f64)>, bool)> {
    let tol = tol.max(0.05);
    let mut out = Vec::new();
    let mut cur: Vec<(f64, f64)> = Vec::new();
    let (mut px, mut py) = (0.0, 0.0);
    let steps = |len: f64| ((len / tol).ceil() as usize).clamp(2, 256);
    for s in segs {
        match *s {
            Seg::Move(x, y) => {
                if cur.len() > 1 {
                    out.push((std::mem::take(&mut cur), false));
                }
                cur.clear();
                cur.push((x, y));
                (px, py) = (x, y);
            }
            Seg::Line(x, y) => {
                cur.push((x, y));
                (px, py) = (x, y);
            }
            Seg::Cubic(x1, y1, x2, y2, x, y) => {
                let len = (x1 - px).hypot(y1 - py) + (x2 - x1).hypot(y2 - y1) + (x - x2).hypot(y - y2);
                let n = steps(len);
                for k in 1..=n {
                    let t = k as f64 / n as f64;
                    let u = 1.0 - t;
                    cur.push((
                        u * u * u * px + 3.0 * u * u * t * x1 + 3.0 * u * t * t * x2 + t * t * t * x,
                        u * u * u * py + 3.0 * u * u * t * y1 + 3.0 * u * t * t * y2 + t * t * t * y,
                    ));
                }
                (px, py) = (x, y);
            }
            Seg::Quad(x1, y1, x, y) => {
                let n = steps((x1 - px).hypot(y1 - py) + (x - x1).hypot(y - y1));
                for k in 1..=n {
                    let t = k as f64 / n as f64;
                    let u = 1.0 - t;
                    cur.push((u * u * px + 2.0 * u * t * x1 + t * t * x, u * u * py + 2.0 * u * t * y1 + t * t * y));
                }
                (px, py) = (x, y);
            }
            Seg::Arc(rx, ry, rot, large, sweep, x, y) => {
                match arc_center((px, py), (rx, ry, rot, large, sweep, x, y)) {
                    Some((cx, cy, rx, ry, c, s, t1, dt)) => {
                        let n = steps(dt.abs() * rx.max(ry));
                        for k in 1..=n {
                            let t = t1 + dt * k as f64 / n as f64;
                            let (ex, ey) = (rx * t.cos(), ry * t.sin());
                            cur.push((cx + c * ex - s * ey, cy + s * ex + c * ey));
                        }
                    }
                    None => cur.push((x, y)),
                }
                (px, py) = (x, y);
            }
            Seg::Close => {
                if let Some(&first) = cur.first() {
                    cur.push(first);
                    out.push((std::mem::take(&mut cur), true));
                    cur.push(first);
                    (px, py) = first;
                }
            }
        }
    }
    if cur.len() > 1 {
        out.push((cur, false));
    }
    out
}

/// `#RRGGBB` or `#RRGGBBAA` as straight RGBA bytes.
pub fn parse_colour(s: &str) -> Result<[u8; 4], String> {
    let h = s.strip_prefix('#').ok_or_else(|| format!("colour {s:?}: write #RRGGBB"))?;
    if !(h.len() == 6 || h.len() == 8) || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("colour {s:?}: write #RRGGBB"));
    }
    let byte = |k: usize| u8::from_str_radix(&h[k..k + 2], 16).unwrap_or(0);
    Ok([byte(0), byte(2), byte(4), if h.len() == 8 { byte(6) } else { 255 }])
}

/// Bounds (min x, min y, max x, max y) of shapes with `pad` added for strokes.
pub fn bounds_of<'a>(shapes: impl Iterator<Item = (&'a [Seg], f64)>) -> Option<(f64, f64, f64, f64)> {
    let mut b: Option<(f64, f64, f64, f64)> = None;
    for (segs, pad) in shapes {
        for (poly, _) in flatten(segs, 2.0) {
            for (x, y) in poly {
                let e = b.get_or_insert((x, y, x, y));
                e.0 = e.0.min(x - pad);
                e.1 = e.1.min(y - pad);
                e.2 = e.2.max(x + pad);
                e.3 = e.3.max(y + pad);
            }
        }
    }
    b
}
