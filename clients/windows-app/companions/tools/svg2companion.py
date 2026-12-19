"""Turn a companion's art folder into the asset the app loads.

    python svg2companion.py ../art/paper-plane ../paper-plane.json
    python svg2companion.py --mark ../art/mark ../mark.json

An art folder holds `companion.json` (name, size, motion: see ../README.md)
and one SVG per state in `full/` (drawn at 64 px and larger: the picker,
contact sheets) and `small/` (the optical cursor-size drawing the overlay uses
below `small_below` pixels). Each SVG is a 352 x 256 canvas whose top-level
`<g id="...">` groups are the layers: `keyline` (drawn only where the app
asks for a light rim, on dark surroundings), `body`, `eyes`, `mouth`,
`prop-1`, `prop-2`, ... Inside a layer anything plain goes: path, rect,
circle, ellipse, line, polyline, polygon, nested groups, translate / rotate /
uniform scale / matrix transforms, fill / stroke / stroke-width / linecap /
linejoin / opacity, and clip paths made of one ellipse, circle or rect. No
text, images, gradients, filters, masks or CSS: flat paper only.

The output is plain JSON: every shape becomes one absolute path (M L C Q A Z)
in canvas units with its fill and stroke, so the Direct2D overlay, the
settings page and the icon rasteriser draw the same thing. Only the standard
library; the output is deterministic (sorted keys, two decimals).

`--set MANIFEST KEY OUT` takes one character of an art set in the site's
manifest.json layout instead (characters with tip, centre, body_width and
per-state `svg`, `svg_dark`, `svg_small`, `svg_small_dark`). Those drawings
may be traced: any viewBox, no layers (the whole drawing becomes `body`).
`--set-mark MANIFEST KEY OUT` makes the app mark from that character.

`--no-violet OTHER_SET` (with `--set`): Heffy has no violet anywhere. A
state whose drawing has violet or lavender in it is taken from another art
set with the same folder layout, when that set has the same drawing in the
same place (the cobalt set draws thinking with violet, the teal set the same
drawing in sky blue). Thinking without such a drawing keeps the idle
drawing; any other state without one is refused.

`--set-poses MANIFEST KEY OUT POSE...` writes the character's poses (the
set's `actions`, a 600 x 400 canvas: wave-hello, celebrate, ...) for the
pages, one drawing each with its bounds. Only the poses named are written.
"""

import json
import math
import os
import re
import sys
import xml.etree.ElementTree as ET

NS = "{http://www.w3.org/2000/svg}"
STATES = ["idle", "listening", "thinking", "acting", "asking", "done", "error", "stopped"]
OPTIONAL_STATES = ["idle_wake"]
LAYER_RE = re.compile(r"^(keyline|body|eyes|mouth|prop-[1-9])$")
CHANNELS = {"x", "y", "fwd", "rot", "scale", "sx", "sy", "opacity"}
FORMAT = 1


class ArtError(Exception):
    pass


# ---------------------------------------------------------------- matrices


def mul(a, b):
    """a then b; (a, b, c, d, e, f) like SVG matrix()."""
    return (
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    )


IDENT = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)


def apply(m, x, y):
    return (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])


def parse_transform(s):
    m = IDENT
    for name, args in re.findall(r"(\w+)\s*\(([^)]*)\)", s or ""):
        v = [float(x) for x in re.split(r"[\s,]+", args.strip()) if x]
        if name == "translate":
            t = (1, 0, 0, 1, v[0], v[1] if len(v) > 1 else 0.0)
        elif name == "scale":
            t = (v[0], 0, 0, v[1] if len(v) > 1 else v[0], 0, 0)
        elif name == "rotate":
            a = math.radians(v[0])
            c, s_ = math.cos(a), math.sin(a)
            t = (c, s_, -s_, c, 0, 0)
            if len(v) == 3:
                t = mul(mul((1, 0, 0, 1, -v[1], -v[2]), t), (1, 0, 0, 1, v[1], v[2]))
        elif name == "matrix":
            t = tuple(v)
        else:
            raise ArtError(f"transform {name}() is not supported")
        # SVG lists transforms outermost first: the last one applies first.
        m = mul(t, m)
    return m


def similarity(m):
    """(scale, rotation degrees, mirrored) of m, or None if it shears or
    scales unevenly."""
    sx = math.hypot(m[0], m[1])
    sy = math.hypot(m[2], m[3])
    det = m[0] * m[3] - m[1] * m[2]
    if sx == 0 or abs(sx - sy) > 1e-6 * max(sx, sy) or abs(m[0] * m[2] + m[1] * m[3]) > 1e-6 * sx * sy:
        return None
    return sx, math.degrees(math.atan2(m[1], m[0])), det < 0


# ---------------------------------------------------------------- path data


def tokens(d):
    for t in re.findall(r"[MmLlHhVvCcSsQqTtAaZz]|[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?", d):
        yield t


def parse_path(d):
    """Absolute segments: ('M', x, y) ('L', x, y) ('C', x1, y1, x2, y2, x, y)
    ('Q', x1, y1, x, y) ('A', rx, ry, rot, large, sweep, x, y) ('Z',)."""
    toks = list(tokens(d))
    out = []
    i = 0
    cmd = None
    cx = cy = sx = sy = 0.0
    last_c = last_q = None

    def num():
        nonlocal i
        v = float(toks[i])
        i += 1
        return v

    while i < len(toks):
        if re.match(r"[A-Za-z]", toks[i]):
            cmd = toks[i]
            i += 1
            if cmd in "Zz":
                out.append(("Z",))
                cx, cy = sx, sy
                last_c = last_q = None
                continue
        elif cmd is None:
            raise ArtError("path data must start with a command")
        rel = cmd.islower()
        c = cmd.upper()
        ox, oy = (cx, cy) if rel else (0.0, 0.0)
        if c == "M":
            cx, cy = num() + ox, num() + oy
            sx, sy = cx, cy
            out.append(("M", cx, cy))
            cmd = "l" if rel else "L"
            last_c = last_q = None
        elif c == "L":
            cx, cy = num() + ox, num() + oy
            out.append(("L", cx, cy))
            last_c = last_q = None
        elif c == "H":
            cx = num() + (ox if rel else 0.0)
            out.append(("L", cx, cy))
            last_c = last_q = None
        elif c == "V":
            cy = num() + (oy if rel else 0.0)
            out.append(("L", cx, cy))
            last_c = last_q = None
        elif c == "C":
            x1, y1, x2, y2, x, y = num() + ox, num() + oy, num() + ox, num() + oy, num() + ox, num() + oy
            out.append(("C", x1, y1, x2, y2, x, y))
            last_c, last_q = (x2, y2), None
            cx, cy = x, y
        elif c == "S":
            x1, y1 = (2 * cx - last_c[0], 2 * cy - last_c[1]) if last_c else (cx, cy)
            x2, y2, x, y = num() + ox, num() + oy, num() + ox, num() + oy
            out.append(("C", x1, y1, x2, y2, x, y))
            last_c, last_q = (x2, y2), None
            cx, cy = x, y
        elif c == "Q":
            x1, y1, x, y = num() + ox, num() + oy, num() + ox, num() + oy
            out.append(("Q", x1, y1, x, y))
            last_q, last_c = (x1, y1), None
            cx, cy = x, y
        elif c == "T":
            x1, y1 = (2 * cx - last_q[0], 2 * cy - last_q[1]) if last_q else (cx, cy)
            x, y = num() + ox, num() + oy
            out.append(("Q", x1, y1, x, y))
            last_q, last_c = (x1, y1), None
            cx, cy = x, y
        elif c == "A":
            rx, ry, rot, large, sweep = abs(num()), abs(num()), num(), num(), num()
            x, y = num() + ox, num() + oy
            out.append(("A", rx, ry, rot, int(large != 0), int(sweep != 0), x, y))
            cx, cy = x, y
            last_c = last_q = None
        else:
            raise ArtError(f"path command {cmd} is not supported")
    return out


def transform_segs(segs, m):
    sim = similarity(m)
    out = []
    for s in segs:
        if s[0] in "ML":
            out.append((s[0],) + apply(m, s[1], s[2]))
        elif s[0] == "C":
            out.append(("C",) + apply(m, s[1], s[2]) + apply(m, s[3], s[4]) + apply(m, s[5], s[6]))
        elif s[0] == "Q":
            out.append(("Q",) + apply(m, s[1], s[2]) + apply(m, s[3], s[4]))
        elif s[0] == "A":
            if sim is None:
                raise ArtError("an arc under a shearing or uneven scale: draw it with curves instead")
            k, rot, mirrored = sim
            sweep = 1 - s[5] if mirrored else s[5]
            out.append(("A", s[1] * k, s[2] * k, (s[3] + rot) % 360.0, s[4], sweep) + apply(m, s[6], s[7]))
        else:
            out.append(s)
    return out


# Decimals in path data. A traced set is written with one: 0.1 canvas unit is
# under a pixel at every size the app draws, and lighter files are lighter
# messages to the pages and a smaller heffy.exe.
DIGITS = 2


def fmt(v):
    r = round(v, DIGITS)
    if r == 0:
        r = 0.0
    t = f"{r:.{DIGITS}f}".rstrip("0").rstrip(".")
    return t if t not in ("-0", "") else "0"


def path_d(segs):
    parts = []
    for s in segs:
        if s[0] == "A":
            parts.append("A" + " ".join([fmt(s[1]), fmt(s[2]), fmt(s[3]), str(s[4]), str(s[5]), fmt(s[6]), fmt(s[7])]))
        elif s[0] == "Z":
            parts.append("Z")
        else:
            parts.append(s[0] + " ".join(fmt(v) for v in s[1:]))
    return "".join(parts)


# ---------------------------------------------------------------- flattening (clips, bounds)


def arc_center(x1, y1, rx, ry, phi, fa, fs, x2, y2):
    """SVG arc endpoint -> centre parameterisation (F.6.5)."""
    if rx == 0 or ry == 0:
        return None
    c, s = math.cos(math.radians(phi)), math.sin(math.radians(phi))
    dx, dy = (x1 - x2) / 2, (y1 - y2) / 2
    x1p, y1p = c * dx + s * dy, -s * dx + c * dy
    lam = x1p**2 / rx**2 + y1p**2 / ry**2
    if lam > 1:
        rx, ry = rx * math.sqrt(lam), ry * math.sqrt(lam)
    num = rx**2 * ry**2 - rx**2 * y1p**2 - ry**2 * x1p**2
    den = rx**2 * y1p**2 + ry**2 * x1p**2
    k = math.sqrt(max(0.0, num / den)) if den else 0.0
    if fa == fs:
        k = -k
    cxp, cyp = k * rx * y1p / ry, -k * ry * x1p / rx
    cx = c * cxp - s * cyp + (x1 + x2) / 2
    cy = s * cxp + c * cyp + (y1 + y2) / 2

    def ang(ux, uy, vx, vy):
        a = math.atan2(ux * vy - uy * vx, ux * vx + uy * vy)
        return a

    t1 = ang(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry)
    dt = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry)
    if not fs and dt > 0:
        dt -= 2 * math.pi
    elif fs and dt < 0:
        dt += 2 * math.pi
    return cx, cy, rx, ry, c, s, t1, dt


def flatten(segs, step=24):
    """Polylines (one per subpath) approximating the segments."""
    polys = []
    cur = []
    px = py = 0.0
    for sg in segs:
        if sg[0] == "M":
            if len(cur) > 1:
                polys.append(cur)
            cur = [(sg[1], sg[2])]
            px, py = sg[1], sg[2]
        elif sg[0] == "L":
            cur.append((sg[1], sg[2]))
            px, py = sg[1], sg[2]
        elif sg[0] == "C":
            for i in range(1, step + 1):
                t = i / step
                u = 1 - t
                cur.append(
                    (
                        u**3 * px + 3 * u * u * t * sg[1] + 3 * u * t * t * sg[3] + t**3 * sg[5],
                        u**3 * py + 3 * u * u * t * sg[2] + 3 * u * t * t * sg[4] + t**3 * sg[6],
                    )
                )
            px, py = sg[5], sg[6]
        elif sg[0] == "Q":
            for i in range(1, step + 1):
                t = i / step
                u = 1 - t
                cur.append(
                    (u * u * px + 2 * u * t * sg[1] + t * t * sg[3], u * u * py + 2 * u * t * sg[2] + t * t * sg[4])
                )
            px, py = sg[3], sg[4]
        elif sg[0] == "A":
            p = arc_center(px, py, sg[1], sg[2], sg[3], sg[4], sg[5], sg[6], sg[7])
            if p is None:
                cur.append((sg[6], sg[7]))
            else:
                cx, cy, rx, ry, c, s, t1, dt = p
                n = max(4, int(abs(dt) / (2 * math.pi) * 64))
                for i in range(1, n + 1):
                    t = t1 + dt * i / n
                    x, y = rx * math.cos(t), ry * math.sin(t)
                    cur.append((cx + c * x - s * y, cy + s * x + c * y))
            px, py = sg[6], sg[7]
        elif sg[0] == "Z":
            if cur:
                cur.append(cur[0])
                px, py = cur[0]
    if len(cur) > 1:
        polys.append(cur)
    return polys


def clip_poly(subject, clip):
    """Sutherland-Hodgman: `subject` polygon clipped by convex `clip` (either winding)."""
    area = sum(
        clip[i][0] * clip[(i + 1) % len(clip)][1] - clip[(i + 1) % len(clip)][0] * clip[i][1] for i in range(len(clip))
    )
    sign = 1 if area > 0 else -1

    def inside(p, a, b):
        return sign * ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) >= 0

    def cut(p, q, a, b):
        x1, y1, x2, y2 = p[0], p[1], q[0], q[1]
        x3, y3, x4, y4 = a[0], a[1], b[0], b[1]
        den = (x1 - x2) * (y3 - y4) - (y1 - y2) * (x3 - x4)
        if den == 0:
            return q
        t = ((x1 - x3) * (y3 - y4) - (y1 - y3) * (x3 - x4)) / den
        return (x1 + t * (x2 - x1), y1 + t * (y2 - y1))

    out = list(subject)
    for i in range(len(clip)):
        a, b = clip[i], clip[(i + 1) % len(clip)]
        inp, out = out, []
        if not inp:
            break
        prev = inp[-1]
        for p in inp:
            if inside(p, a, b):
                if not inside(prev, a, b):
                    out.append(cut(prev, p, a, b))
                out.append(p)
            elif inside(prev, a, b):
                out.append(cut(prev, p, a, b))
            prev = p
    return out


def clip_segment(p, q, clip):
    """The part of segment p-q inside convex `clip`, or None (Cyrus-Beck)."""
    area = sum(
        clip[i][0] * clip[(i + 1) % len(clip)][1] - clip[(i + 1) % len(clip)][0] * clip[i][1] for i in range(len(clip))
    )
    sign = 1 if area > 0 else -1
    t0, t1 = 0.0, 1.0
    dx, dy = q[0] - p[0], q[1] - p[1]
    for i in range(len(clip)):
        a, b = clip[i], clip[(i + 1) % len(clip)]
        nx, ny = -(b[1] - a[1]) * sign, (b[0] - a[0]) * sign
        num = nx * (p[0] - a[0]) + ny * (p[1] - a[1])
        den = nx * dx + ny * dy
        if den == 0:
            if num < 0:
                return None
            continue
        t = -num / den
        if den > 0:
            t0 = max(t0, t)
        else:
            t1 = min(t1, t)
        if t0 > t1:
            return None
    return (p[0] + t0 * dx, p[1] + t0 * dy), (p[0] + t1 * dx, p[1] + t1 * dy)


def inside_convex(pt, clip):
    area = sum(
        clip[i][0] * clip[(i + 1) % len(clip)][1] - clip[(i + 1) % len(clip)][0] * clip[i][1] for i in range(len(clip))
    )
    sign = 1 if area > 0 else -1
    for i in range(len(clip)):
        a, b = clip[i], clip[(i + 1) % len(clip)]
        if sign * ((b[0] - a[0]) * (pt[1] - a[1]) - (b[1] - a[1]) * (pt[0] - a[0])) < -1e-6:
            return False
    return True


# ---------------------------------------------------------------- SVG elements


def num_attr(el, name, default=0.0):
    v = el.get(name)
    return float(v) if v not in (None, "") else default


def element_segs(el):
    tag = el.tag.replace(NS, "")
    if tag == "path":
        return parse_path(el.get("d", ""))
    if tag in ("circle", "ellipse"):
        cx, cy = num_attr(el, "cx"), num_attr(el, "cy")
        rx = num_attr(el, "r") if tag == "circle" else num_attr(el, "rx")
        ry = num_attr(el, "r") if tag == "circle" else num_attr(el, "ry")
        return [
            ("M", cx - rx, cy),
            ("A", rx, ry, 0.0, 0, 1, cx + rx, cy),
            ("A", rx, ry, 0.0, 0, 1, cx - rx, cy),
            ("Z",),
        ]
    if tag == "rect":
        x, y, w, h = num_attr(el, "x"), num_attr(el, "y"), num_attr(el, "width"), num_attr(el, "height")
        rx = el.get("rx")
        ry = el.get("ry")
        rx = float(rx) if rx else (float(ry) if ry else 0.0)
        ry = float(ry) if ry else rx
        rx, ry = min(rx, w / 2), min(ry, h / 2)
        if rx <= 0 or ry <= 0:
            return [("M", x, y), ("L", x + w, y), ("L", x + w, y + h), ("L", x, y + h), ("Z",)]
        return [
            ("M", x + rx, y),
            ("L", x + w - rx, y),
            ("A", rx, ry, 0.0, 0, 1, x + w, y + ry),
            ("L", x + w, y + h - ry),
            ("A", rx, ry, 0.0, 0, 1, x + w - rx, y + h),
            ("L", x + rx, y + h),
            ("A", rx, ry, 0.0, 0, 1, x, y + h - ry),
            ("L", x, y + ry),
            ("A", rx, ry, 0.0, 0, 1, x + rx, y),
            ("Z",),
        ]
    if tag == "line":
        return [("M", num_attr(el, "x1"), num_attr(el, "y1")), ("L", num_attr(el, "x2"), num_attr(el, "y2"))]
    if tag in ("polyline", "polygon"):
        v = [float(t) for t in re.split(r"[\s,]+", (el.get("points") or "").strip()) if t]
        pts = list(zip(v[0::2], v[1::2]))
        segs = [("M",) + pts[0]] + [("L",) + p for p in pts[1:]]
        return segs + ([("Z",)] if tag == "polygon" else [])
    raise ArtError(f"<{tag}> is not supported in companion art")


STYLE_KEYS = (
    "fill",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "opacity",
    "fill-opacity",
    "stroke-opacity",
)


def style_of(el, parent):
    st = dict(parent)
    if el.get("style"):
        raise ArtError("use attributes, not style=")
    for k in STYLE_KEYS:
        if el.get(k) is not None:
            if k == "opacity":
                st["opacity"] = st.get("opacity", 1.0) * float(el.get(k))
            else:
                st[k] = el.get(k)
    return st


def colour(v, alpha):
    if v is None or v == "none":
        return None
    v = v.strip()
    if not re.fullmatch(r"#[0-9A-Fa-f]{6}", v):
        if re.fullmatch(r"#[0-9A-Fa-f]{3}", v):
            v = "#" + "".join(ch * 2 for ch in v[1:])
        else:
            raise ArtError(f"colour {v!r}: write #RRGGBB")
    v = v.upper()
    if alpha < 0.999:
        v += f"{max(0, min(255, round(alpha * 255))):02X}"
    return v


def shape_of(segs, st, scale):
    alpha = float(st.get("opacity", 1.0))
    fill = colour(st.get("fill", "#000000"), alpha * float(st.get("fill-opacity", 1.0)))
    stroke = colour(st.get("stroke"), alpha * float(st.get("stroke-opacity", 1.0)))
    out = {"d": path_d(segs)}
    if fill:
        out["fill"] = fill
    if stroke:
        w = float(st.get("stroke-width", 1.0)) * scale
        if w > 0:
            out["stroke"] = stroke
            out["width"] = round(w, 2)
            out["cap"] = st.get("stroke-linecap", "butt")
            out["join"] = st.get("stroke-linejoin", "miter")
            if out["cap"] not in ("butt", "round", "square") or out["join"] not in ("miter", "round", "bevel"):
                raise ArtError("linecap butt/round/square and linejoin miter/round/bevel only")
    if "fill" not in out and "stroke" not in out:
        return None
    return out


class Reader:
    def __init__(self, path):
        self.path = path
        self.root = ET.parse(path).getroot()
        self.base = self.viewbox()
        self.clips = {}
        for cp in self.root.iter(NS + "clipPath"):
            kids = [k for k in cp if k.tag.replace(NS, "") in ("ellipse", "circle", "rect", "path")]
            if len(kids) != 1:
                raise ArtError(f"{path}: clip path {cp.get('id')} must hold one shape")
            self.clips[cp.get("id")] = kids[0]

    def viewbox(self):
        """The matrix from the viewBox onto the canvas the width and height
        name (a tracer writes viewBox="0 0 1056 768" width="352")."""
        vb = self.root.get("viewBox")
        if not vb:
            return IDENT
        x, y, w, h = (float(v) for v in re.split(r"[\s,]+", vb.strip()))

        def size(name, default):
            v = re.fullmatch(r"\s*([0-9.]+)\s*(px)?\s*", self.root.get(name) or "")
            return float(v.group(1)) if v else default

        kx, ky = size("width", w) / w, size("height", h) / h
        if abs(kx - ky) > 1e-6 * max(kx, ky):
            raise ArtError(f"{self.path}: the viewBox and the width and height have different proportions")
        return mul((1, 0, 0, 1, -x, -y), (kx, 0, 0, kx, 0, 0))

    def clip_polygon(self, cid, m):
        el = self.clips.get(cid)
        if el is None:
            raise ArtError(f"{self.path}: no clip path {cid}")
        segs = transform_segs(element_segs(el), mul(parse_transform(el.get("transform")), m))
        polys = flatten(segs, 32)
        if len(polys) != 1:
            raise ArtError("a clip path must be one closed shape")
        poly = polys[0][:-1] if polys[0][0] == polys[0][-1] else polys[0]
        return poly

    def layers(self, loose=False):
        """[(id, [shape...])] in document order. `loose`: a drawing whose top
        level is not all layers (a traced one) becomes one `body` layer."""
        out = []
        top = [
            el for el in self.root if el.tag.replace(NS, "") not in ("clipPath", "defs", "title", "desc", "metadata")
        ]
        if loose and not all(el.tag == NS + "g" and LAYER_RE.match(el.get("id") or "") for el in top):
            shapes = []
            for el in top:
                self.walk(el, self.base, {}, None, shapes)
            return [("body", shapes)] if shapes else []
        for g in top:
            tag = g.tag.replace(NS, "")
            if tag == "clipPath" or tag in ("defs", "title", "desc"):
                continue
            lid = g.get("id")
            if tag != "g" or not lid or not LAYER_RE.match(lid):
                raise ArtError(
                    f"{self.path}: top level holds only <g id=...> layers (keyline, body, eyes, mouth, prop-N); found <{tag} id={lid!r}>"
                )
            shapes = []
            self.walk(g, self.base, {}, None, shapes)
            if shapes:
                out.append((lid, shapes))
        return out

    def walk(self, el, m, st, clip, shapes):
        tag = el.tag.replace(NS, "")
        if tag in ("clipPath", "defs", "title", "desc", "metadata"):
            return
        m = mul(parse_transform(el.get("transform")), m)
        st = style_of(el, st)
        if el.get("clip-path"):
            cid = re.fullmatch(r"url\(#([^)]+)\)", el.get("clip-path").strip())
            if not cid:
                raise ArtError("clip-path must be url(#id)")
            if clip is not None:
                raise ArtError("nested clip paths are not supported")
            clip = self.clip_polygon(cid.group(1), m)
        if tag == "g":
            for k in el:
                self.walk(k, m, st, clip, shapes)
            return
        if tag in ("text", "image", "use", "linearGradient", "radialGradient", "filter", "mask", "pattern"):
            raise ArtError(f"<{tag}> is not allowed in companion art: flat shapes only")
        if tag in ("line", "polyline"):
            st = dict(st, fill="none")
        segs = transform_segs(element_segs(el), m)
        sim = similarity(m)
        scale = sim[0] if sim else math.sqrt(abs(m[0] * m[3] - m[1] * m[2]))
        if clip is None:
            s = shape_of(segs, st, scale)
            if s:
                shapes.append(s)
            return
        polys = flatten(segs, 24)
        if all(inside_convex(p, clip) for poly in polys for p in poly):
            s = shape_of(segs, st, scale)
            if s:
                shapes.append(s)
            return
        filled = st.get("fill", "#000000") not in (None, "none")
        if filled:
            for poly in polys:
                cut = clip_poly(poly[:-1] if poly[0] == poly[-1] else poly, clip)
                if len(cut) >= 3:
                    cs = [("M",) + cut[0]] + [("L",) + p for p in cut[1:]] + [("Z",)]
                    s = shape_of(cs, dict(st, stroke="none"), scale)
                    if s:
                        shapes.append(s)
        if st.get("stroke") not in (None, "none"):
            for poly in polys:
                for a, b in zip(poly, poly[1:]):
                    seg = clip_segment(a, b, clip)
                    if seg:
                        s = shape_of([("M",) + seg[0], ("L",) + seg[1]], dict(st, fill="none"), scale)
                        if s:
                            shapes.append(s)


def bounds(shapes):
    xs, ys = [], []
    for s in shapes:
        pad = s.get("width", 0) / 2 if s.get("stroke") else 0
        for poly in flatten(parse_path(s["d"]), 8):
            for x, y in poly:
                xs += [x - pad, x + pad]
                ys += [y - pad, y + pad]
    if not xs:
        return None
    return min(xs), min(ys), max(xs), max(ys)


# ---------------------------------------------------------------- motion


def check_motion(tracks, where):
    if not isinstance(tracks, list):
        raise ArtError(f"{where}: motion is a list of tracks")
    for t in tracks:
        if t.get("ch") not in CHANNELS:
            raise ArtError(f"{where}: channel {t.get('ch')!r} (one of {sorted(CHANNELS)})")
        kinds = [k for k in ("wave", "keys", "mic") if k in t]
        if len(kinds) != 1:
            raise ArtError(f"{where}: a track has one of wave, keys or mic")
        if "wave" in t and (len(t["wave"]) != 3 or t["wave"][1] <= 0):
            raise ArtError(f"{where}: wave is [amplitude, period s, phase 0..1]")
        if "keys" in t:
            ks = t["keys"]
            if (
                len(ks) < 2
                or any(len(k) != 2 for k in ks)
                or any(ks[i][0] >= ks[i + 1][0] for i in range(len(ks) - 1))
                or ks[0][0] != 0
            ):
                raise ArtError(f"{where}: keys are [[0, v], [t, v], ...] with rising times")
            if t.get("ease", "smooth") not in ("smooth", "linear", "out", "in"):
                raise ArtError(f"{where}: ease is smooth, linear, out or in")
            if "delay" in t and not 0 <= t["delay"] < 60:
                raise ArtError(f"{where}: delay is seconds, 0 to 60")
            if "every" in t and (len(t["every"]) != 2 or not 0 < t["every"][0] <= t["every"][1]):
                raise ArtError(f"{where}: every is [shortest s, longest s]")
        if "mic" in t and len(t["mic"]) != 2:
            raise ArtError(f"{where}: mic is [base, gain]")
    return tracks


def make_layers(path, spec, where, loose=False, eps=0.1):
    """(layers, bounds of the body layer) of one drawing: each layer with its
    pivot and the motion `spec` gives it. A loose (traced) drawing's curves
    become polylines within `eps` canvas units."""
    layers = []
    body = None
    for lid, shapes in Reader(path).layers(loose):
        if loose:
            shapes = simplify(shapes, eps)
        b = bounds(shapes)
        layer = {"id": lid, "shapes": shapes, "pivot": [round((b[0] + b[2]) / 2, 2), round((b[1] + b[3]) / 2, 2)]}
        if lid == "keyline":
            layer["keyline"] = True
        lm = spec.get("layers", {}).get(lid)
        if lm:
            layer["motion"] = check_motion(lm, f"{where}.{lid}")
        layers.append(layer)
        if lid == "body":
            body = b
    if body is None:
        raise ArtError(f"{path} has no body layer")
    return layers, body


def build_states(folder, manifest):
    states = {}
    idle_body = None
    for key in STATES + OPTIONAL_STATES:
        spec = manifest.get("states", {}).get(key, {})
        variants = {}
        for variant in ("full", "small"):
            p = os.path.join(folder, variant, key + ".svg")
            if not os.path.exists(p):
                if key in OPTIONAL_STATES:
                    break
                raise ArtError(f"missing {variant}/{key}.svg")
            variants[variant], body = make_layers(p, spec, key)
            if key == "idle" and variant == "full":
                idle_body = body
        else:
            # A layer may be drawn in one variant only (fewer sound arcs at
            # cursor size), but motion for a layer neither has is a typo.
            have = {lay["id"] for v in variants.values() for lay in v}
            for lid in spec.get("layers", {}):
                if lid not in have:
                    raise ArtError(f"{key}: motion for layer {lid}, which neither full/ nor small/{key}.svg has")
            st = {"full": variants["full"], "small": variants["small"]}
            if spec.get("motion"):
                st["motion"] = check_motion(spec["motion"], key)
            states[key] = st
    for key in manifest.get("states", {}):
        if key not in states:
            raise ArtError(f"motion for state {key}, which has no drawing")
    return states, idle_body


def finish(manifest, states, idle, hotspot=None, center=None, length=None):
    hotspot = hotspot or manifest.get("hotspot", [34, 34])
    center = center or manifest.get("center") or [round((idle[0] + idle[2]) / 2, 2), round((idle[1] + idle[3]) / 2, 2)]
    heading = manifest.get("heading")
    if heading is None:
        heading = round(math.degrees(math.atan2(hotspot[1] - center[1], hotspot[0] - center[0])), 1)
    out = {
        "format": FORMAT,
        "id": manifest["id"],
        "name": manifest["name"],
        "blurb": manifest.get("blurb", ""),
        "box": [352, 256],
        "hotspot": hotspot,
        "center": center,
        "length": length or round(idle[2] - idle[0], 2),
        "size": manifest.get("size", 30),
        "small_below": manifest.get("small_below", 72),
        "heading": heading,
        "max_tilt": manifest.get("max_tilt", 60),
        "trail": manifest.get("trail", "#7B93FF"),
        "states": states,
    }
    if not re.fullmatch(r"[a-z][a-z0-9-]{1,31}", out["id"]):
        raise ArtError("id: 2-32 lowercase letters, digits and dashes")
    return out


def build_companion(folder):
    with open(os.path.join(folder, "companion.json"), encoding="utf-8") as f:
        manifest = json.load(f)
    states, idle = build_states(folder, manifest)
    return finish(manifest, states, idle)


# ---------------------------------------------------------------- art sets (manifest.json)

# The set's state names -> the app's.
SET_STATES = {
    "idle": "idle",
    "wake": "idle_wake",
    "listening": "listening",
    "thinking": "thinking",
    "working": "acting",
    "waiting": "asking",
    "done": "done",
    "error": "error",
    "stopped": "stopped",
}


def set_character(manifest_path, key):
    with open(manifest_path, encoding="utf-8") as f:
        m = json.load(f)
    chars = {c.get("key"): c for c in m.get("characters", [])}
    if key not in chars:
        raise ArtError(f"{manifest_path}: no character {key!r} (it has {', '.join(sorted(k for k in chars if k))})")
    c = chars[key]
    if list(c.get("canvas", [352, 256])) != [352, 256]:
        raise ArtError(f"{key}: the canvas is {c.get('canvas')}; the app's canvas is 352 x 256")
    return c, os.path.dirname(os.path.abspath(manifest_path))


def set_file(base, entry, fields, where):
    for f in fields:
        if entry.get(f):
            p = os.path.join(base, entry[f])
            if not os.path.exists(p):
                raise ArtError(f"{where}: {entry[f]} is missing")
            return p
    raise ArtError(f"{where}: no {' or '.join(fields)}")


# How far, in canvas units, a borrowed drawing may sit from the set's own
# before it counts as another drawing (the tip would move).
BORROW_SLACK = 2.0


def violet(c):
    """Violet or lavender: hue 236 to 300 degrees, coloured, neither ink nor
    paper. The cobalt blues stop at about 233; the inks (near black with a
    blue cast) and the paper whites are not colours anyone sees as violet."""
    if not (isinstance(c, str) and re.fullmatch(r"#[0-9A-Fa-f]{6}", c)):
        return False
    r, g, b = (int(c[i : i + 2], 16) / 255 for i in (1, 3, 5))
    hi, lo = max(r, g, b), min(r, g, b)
    light = (hi + lo) / 2
    if hi == lo or not 0.2 < light < 0.95:
        return False
    d = hi - lo
    sat = d / (1 - abs(2 * light - 1))
    if hi == r:
        hue = 60 * (((g - b) / d) % 6)
    elif hi == g:
        hue = 60 * ((b - r) / d + 2)
    else:
        hue = 60 * ((r - g) / d + 4)
    return sat > 0.35 and 236 <= hue <= 300


def violet_in(layers):
    return sorted(
        {c for lay in layers for sh in lay["shapes"] for c in (sh.get("fill"), sh.get("stroke")) if violet(c)}
    )


def build_from_set(manifest_path, key, art_dir=None, light=False, no_violet=None):
    """One character of a set in the manifest.json layout (the site's mascot
    folder) as the app's asset. The drawings, tip and centre come from the
    set; the name, blurb, size and motion from `art_dir`/companion.json when
    there is one. Motion for layers the set's drawings do not have (a traced
    drawing is one body) is left out; the figure's own motion stays."""
    global DIGITS
    keep, DIGITS = DIGITS, 1
    try:
        return _build_from_set(manifest_path, key, art_dir, light, no_violet)
    finally:
        DIGITS = keep


def _build_from_set(manifest_path, key, art_dir, light, no_violet):
    c, base = set_character(manifest_path, key)
    desc = {}
    if art_dir and os.path.exists(os.path.join(art_dir, "companion.json")):
        with open(os.path.join(art_dir, "companion.json"), encoding="utf-8") as f:
            desc = json.load(f)
    pick = {"full": ("svg", "svg_dark"), "small": ("svg_small", "svg_small_dark")}
    # How far a traced curve may move, in canvas units, per drawing: about a
    # third of a pixel at the largest size each is drawn. The full drawing
    # is at most about 1.7 px a unit (the big preview in Settings, 296 px
    # for the 352-unit canvas, on a 200 % display); the cursor-size one
    # only below `small_below` (72 px), about 0.3 px a unit. The data that
    # changes nothing on screen is left out.
    eps = {"full": 0.2, "small": 0.4}
    states = {}
    idle = None
    dropped = []
    for skey, akey in SET_STATES.items():
        entry = c.get("states", {}).get(skey)
        src = base
        if (
            no_violet
            and entry
            and any(
                violet_in(
                    make_layers(
                        set_file(base, entry, (lit, dark) if light else (dark, lit), key),
                        {},
                        akey,
                        loose=True,
                        eps=eps[v],
                    )[0]
                )
                for v, (lit, dark) in pick.items()
            )
        ):
            entry, src = without_violet(c, base, no_violet, key, skey, pick, light, eps)
        if not entry:
            if akey in OPTIONAL_STATES:
                continue
            raise ArtError(
                f"{key}: no {skey} drawing (the app needs {', '.join(k for k, v in SET_STATES.items() if v not in OPTIONAL_STATES)})"
            )
        spec = desc.get("states", {}).get(akey, {})
        st = {}
        for variant, (lit, dark) in pick.items():
            p = set_file(src, entry, (lit, dark) if light else (dark, lit), f"{key}.{skey}.{variant}")
            st[variant], body = make_layers(p, spec, akey, loose=True, eps=eps[variant])
            if akey == "idle" and variant == "full":
                idle = body
        have = {lay["id"] for v in ("full", "small") for lay in st[v]}
        dropped += [f"{akey}.{lid}" for lid in spec.get("layers", {}) if lid not in have]
        if spec.get("motion"):
            st["motion"] = check_motion(spec["motion"], akey)
        states[akey] = st
    if dropped:
        print(
            f"{key}: the set's drawings have no layers for {', '.join(dropped)}; that motion is left out",
            file=sys.stderr,
        )
    meta = dict(desc)
    meta.setdefault("id", key)
    meta.setdefault("name", re.sub(r"\s*\([^)]*\)\s*$", "", c.get("name") or key))
    meta.pop("hotspot", None)
    meta.pop("center", None)
    return finish(
        meta,
        states,
        idle,
        hotspot=[float(v) for v in c.get("tip", [34, 34])],
        center=[float(v) for v in c["centre"]] if c.get("centre") else None,
        length=float(c["body_width"]) if c.get("body_width") else None,
    )


def without_violet(c, base, other, key, skey, pick, light, eps):
    """(manifest entry, folder) for a state whose drawing has violet: the
    same files in the `other` set when they are all there, have no violet
    and sit where the set's own do; else, for thinking, the idle drawings."""
    own = c.get("states", {}).get(skey) or {}
    why = None
    fields = [f for pair in pick.values() for f in pair if own.get(f)]
    if not all(os.path.exists(os.path.join(other, own[f])) for f in fields):
        why = f"{other} has no {skey} drawing"
    else:
        for variant, (lit, dark) in pick.items():
            order = (lit, dark) if light else (dark, lit)
            where = f"{key}.{skey}.{variant}"
            mine = make_layers(set_file(base, own, order, where), {}, skey, loose=True, eps=eps[variant])[0]
            theirs = make_layers(set_file(other, own, order, where), {}, skey, loose=True, eps=eps[variant])[0]
            off = max(
                abs(a - b)
                for a, b in zip(
                    bounds([s for lay in mine for s in lay["shapes"]]),
                    bounds([s for lay in theirs for s in lay["shapes"]]),
                )
            )
            if off > BORROW_SLACK:
                why = f"the {skey} drawing in {other} sits {off:.0f} units off the set's own ({variant})"
                break
            if violet_in(theirs):
                why = f"the {skey} drawing in {other} has violet too ({variant})"
                break
    if why is None:
        print(f"{key}: {skey} has violet; it comes from {other}, the same drawing without it", file=sys.stderr)
        return own, other
    if skey == "thinking":
        print(f"{key}: thinking has violet and {why}; it keeps its idle drawing while thinking", file=sys.stderr)
        return c.get("states", {}).get("idle") or {}, base
    raise ArtError(f"{key}: {skey} has violet and {why}")


def rdp(pts, eps):
    """Douglas-Peucker: the points of `pts` that keep it within `eps`."""
    if len(pts) < 3:
        return list(pts)
    keep = [False] * len(pts)
    keep[0] = keep[-1] = True
    stack = [(0, len(pts) - 1)]
    while stack:
        i, j = stack.pop()
        (ax, ay), (bx, by) = pts[i], pts[j]
        dx, dy = bx - ax, by - ay
        n = math.hypot(dx, dy)
        best, at = -1.0, i
        for k in range(i + 1, j):
            px, py = pts[k]
            d = abs(dy * (px - ax) - dx * (py - ay)) / n if n else math.hypot(px - ax, py - ay)
            if d > best:
                best, at = d, k
        if best > eps:
            keep[at] = True
            stack += [(i, at), (at, j)]
    return [p for p, k in zip(pts, keep) if k]


def simplify(shapes, eps=0.1):
    """A traced drawing's curves as polylines within `eps` canvas units: a
    fraction of the data, the same picture."""
    out = []
    for s in shapes:
        segs = []
        for poly in flatten(parse_path(s["d"]), 24):
            closed = len(poly) > 2 and poly[0] == poly[-1]
            p = rdp(poly, eps)
            if closed:
                p = p[:-1]
            if len(p) < 2:
                continue
            segs += [("M",) + tuple(p[0])] + [("L",) + tuple(q) for q in p[1:]] + ([("Z",)] if closed else [])
        if segs:
            out.append(dict(s, d=path_d(segs)))
    return out


def place(shapes, m):
    """`shapes` moved by the similarity `m` (strokes scale with it)."""
    k = similarity(m)[0]
    out = []
    for s in shapes:
        t = dict(s, d=path_d(transform_segs(parse_path(s["d"]), m)))
        if "width" in t:
            t["width"] = round(t["width"] * k, 2)
        out.append(t)
    return out


def poses_from_set(manifest_path, key, names, eps=0.2):
    """The named poses of a set character, as drawn by the pages: each a
    `full` drawing (one traced body) on the pose canvas and the bounds of
    what is drawn, so a page can frame the figure without the empty canvas."""
    global DIGITS
    keep, DIGITS = DIGITS, 1
    try:
        c, base = set_character(manifest_path, key)
        actions = c.get("actions") or {}
        out = {"format": FORMAT, "id": key, "box": None, "poses": {}}
        for name in names:
            entry = actions.get(name)
            if not entry:
                raise ArtError(f"{key}: no pose {name!r} (it has {', '.join(sorted(actions))})")
            path = set_file(base, entry, ("svg",), f"{key}.{name}")
            root = Reader(path).root
            box = [float(re.sub(r"px$", "", root.get(k) or "0")) for k in ("width", "height")]
            if out["box"] is None:
                out["box"] = [round(box[0], 2), round(box[1], 2)]
            elif [round(box[0], 2), round(box[1], 2)] != out["box"]:
                raise ArtError(f"{key}.{name}: the canvas is {box}, the other poses' {out['box']}")
            layers, _ = make_layers(path, {}, name, loose=True, eps=eps)
            b = bounds([sh for lay in layers for sh in lay["shapes"]])
            out["poses"][name] = {"full": layers, "bounds": [round(v, 1) for v in b]}
        return out
    finally:
        DIGITS = keep


def mark_from_set(manifest_path, key, margin=6.0):
    """The app and tray mark from a set character's idle drawing: the
    cursor-size one for the small and medium icons, the full one for large,
    each with its paper keyline, filling the width of a 256 box and standing
    on its bottom so the top-right corner is free for the listening dot."""
    global DIGITS
    keep, DIGITS = DIGITS, 1
    try:
        return _mark_from_set(manifest_path, key, margin)
    finally:
        DIGITS = keep


def _mark_from_set(manifest_path, key, margin):
    c, base = set_character(manifest_path, key)
    idle = c.get("states", {}).get("idle")
    if not idle:
        raise ArtError(f"{key}: no idle drawing")
    tiny = (c.get("svg_tiny_28px") or {}).get("idle") or {}
    files = {
        "small": set_file(
            base,
            {"a": tiny.get("dark"), "b": idle.get("svg_small_dark"), "c": idle.get("svg_small")},
            ("a", "b", "c"),
            f"{key}.idle.small",
        ),
        "medium": set_file(base, idle, ("svg_small_dark", "svg_small"), f"{key}.idle.medium"),
        "large": set_file(base, idle, ("svg_dark", "svg"), f"{key}.idle.large"),
    }
    out = {"format": FORMAT, "box": [256, 256]}
    for cls, p in files.items():
        shapes = simplify([s for _lid, ss in Reader(p).layers(loose=True) for s in ss])
        b = bounds(shapes)
        k = min((256 - 2 * margin) / (b[2] - b[0]), (256 - 2 * margin) / (b[3] - b[1]))
        m = mul((1, 0, 0, 1, -b[0], -b[3]), (k, 0, 0, k, margin, 256 - margin))
        out[cls] = place(shapes, m)
    return out


def build_mark(folder):
    variants = {}
    for cls in ("small", "medium", "large"):
        shapes = []
        for _lid, s in Reader(os.path.join(folder, cls + ".svg")).layers():
            shapes += s
        variants[cls] = shapes
    return {
        "format": FORMAT,
        "box": [256, 256],
        "small": variants["small"],
        "medium": variants["medium"],
        "large": variants["large"],
    }


USAGE = """usage:
  svg2companion.py ART_DIR OUT.json                 an art folder (full/, small/, companion.json)
  svg2companion.py --mark ART_DIR OUT.json          the app mark from art/mark
  svg2companion.py --set MANIFEST KEY OUT.json [--art ART_DIR] [--light] [--no-violet OTHER_SET]
                                                    one character of a manifest.json set
  svg2companion.py --set-mark MANIFEST KEY OUT.json the app mark from a set character
  svg2companion.py --set-poses MANIFEST KEY OUT.json POSE...
                                                    the named poses of a set character, for the pages"""


def main(argv):
    if argv[:1] == ["--set-poses"]:
        if len(argv) < 5:
            print(USAGE)
            return 2
        try:
            data = poses_from_set(argv[1], argv[2], argv[4:])
        except ArtError as e:
            print(f"{argv[1]}: {e}", file=sys.stderr)
            return 1
        with open(argv[3], "w", encoding="utf-8", newline="\n") as f:
            json.dump(data, f, sort_keys=True, separators=(",", ":"))
            f.write("\n")
        print(f"wrote {argv[3]} ({os.path.getsize(argv[3]) // 1024} KB)")
        return 0
    flags = {a for a in argv if a in ("--mark", "--set", "--set-mark", "--light")}
    rest = [a for a in argv if a not in flags]
    opts = {}
    for name in ("--art", "--no-violet"):
        if name in rest:
            i = rest.index(name)
            if i + 1 >= len(rest):
                print(USAGE)
                return 2
            opts[name] = rest[i + 1]
            del rest[i : i + 2]
    art = opts.get("--art")
    want = 3 if flags & {"--set", "--set-mark"} else 2
    if len(rest) != want:
        print(USAGE)
        return 2
    try:
        if "--set" in flags:
            data = build_from_set(rest[0], rest[1], art, light="--light" in flags, no_violet=opts.get("--no-violet"))
        elif "--set-mark" in flags:
            data = mark_from_set(rest[0], rest[1])
        elif "--mark" in flags:
            data = build_mark(rest[0])
        else:
            data = build_companion(rest[0])
    except ArtError as e:
        print(f"{rest[0]}: {e}", file=sys.stderr)
        return 1
    out = rest[-1]
    with open(out, "w", encoding="utf-8", newline="\n") as f:
        json.dump(data, f, sort_keys=True, separators=(",", ":"))
        f.write("\n")
    kb = os.path.getsize(out) // 1024
    print(f"wrote {out} ({kb} KB)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
