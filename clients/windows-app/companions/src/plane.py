"""Heffy paper plane: a tiny 3D model of a dart plane, flat-shaded into crisp SVG.

Plane coordinates: x from nose (0) to tail (1), y to the plane's right, z up.
View coordinates: X right, Y up, Z toward the viewer (orthographic). Screen y = -Y.
"""

import math

INK = "#171A33"
PAL = {
    "cobalt": ("#7B93FF", "#3457FF", "#2337C8"),
    "paper": ("#FFFDF8", "#F3EEE3", "#DCD5C6"),
    "pollen": ("#FFE07A", "#FFCE3A", "#E8B21F"),
}
LIGHT = (-0.45, 0.62, 0.64)


def norm(v):
    l = math.sqrt(sum(c * c for c in v)) or 1
    return tuple(c / l for c in v)


LIGHT = norm(LIGHT)


def sub(a, b):
    return tuple(x - y for x, y in zip(a, b))


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def rot(axis, ang):
    c, s = math.cos(ang), math.sin(ang)
    if axis == "x":
        return ((1, 0, 0), (0, c, -s), (0, s, c))
    if axis == "y":
        return ((c, 0, s), (0, 1, 0), (-s, 0, c))
    return ((c, -s, 0), (s, c, 0), (0, 0, 1))


def mm(a, b):
    return tuple(tuple(sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)) for i in range(3))


def mv(m, v):
    return tuple(sum(m[i][k] * v[k] for k in range(3)) for i in range(3))


def model(p):
    """Facets of the plane. p: pose params. Returns list of (name, pts, top_normal_hint, kind)."""
    span = p.get("span", 0.36)
    lift = p.get("lift", 0.10)  # dihedral: wingtip height
    lift_l = p.get("lift_l", lift)
    lift_r = p.get("lift_r", lift)
    tipx_l = p.get("tipx_l", 1.0)  # wingtip x (sweep); <1 = wing folded forward/curled
    tipx_r = p.get("tipx_r", 1.0)
    keel = p.get("keel", 0.17)
    crease = p.get("crease", 0.5)  # crease position on the trailing edge (fraction of span)
    flap = p.get("flap", 0.035)  # how much the inner strip sits above the outer flap
    N0 = (0.0, 0.0, 0.0)
    Tt = (1.0, 0.0, 0.0)
    Tb = (0.93, 0.0, -keel)
    f = []
    for side, s in (("l", -1), ("r", 1)):
        L = lift_l if side == "l" else lift_r
        tx = tipx_l if side == "l" else tipx_r
        W = (tx, s * span, L)
        C = (1.0 + (tx - 1.0) * crease, s * span * crease, L * crease + flap)
        f.append((f"inner_{side}", [N0, Tt, C], side, "wing", [1, 0, 1]))
        bend = p.get("bend_" + side, 0.0)
        if bend:
            fa, fb = p.get("bend_at", (0.62, 0.45))
            D = tuple(N0[k] + fa * (W[k] - N0[k]) for k in range(3))
            E = tuple(C[k] + fb * (W[k] - C[k]) for k in range(3))
            W2 = (W[0] - abs(bend) * 0.25, W[1] - s * abs(bend) * 0.35, W[2] + bend)
            f.append((f"outer_{side}", [N0, C, E, D], side, "wing", [1, 0, 1, 0]))
            f.append((f"tipflap_{side}", [D, E, W2], side, "wing", [1, 0, 0]))
        else:
            f.append((f"outer_{side}", [N0, C, W], side, "wing", [1, 0, 0]))
        # keel half, very slightly splayed
        kb = (Tb[0], s * 0.012, Tb[2])
        f.append((f"keel_{side}", [N0, Tt, kb], side, "keel", [1, 0, 0]))
    return f


def clip_x(pts, x0, keep_less, flags=None):
    """Sutherland-Hodgman against x=x0. flags[i] = edge pts[i]->pts[i+1] is a fold. Returns (pts, flags)."""
    flags = flags or [0] * len(pts)
    out, of = [], []
    n = len(pts)
    for i in range(n):
        a, b = pts[i], pts[(i + 1) % n]
        ina = (a[0] <= x0) == keep_less
        inb = (b[0] <= x0) == keep_less
        if ina:
            out.append(a)
            of.append(flags[i])
        if ina != inb:
            t = (x0 - a[0]) / (b[0] - a[0])
            out.append(tuple(a[k] + t * (b[k] - a[k]) for k in range(3)))
            of.append(flags[i] if not ina else 0)  # entering: continue edge i; leaving: cut line
    # when leaving, the point added carries the cut edge (0); when entering, it carries edge i's flag
    return out, of


def view_matrix(yaw, pitch, roll=0.0, bank=0.0, nose_pitch=0.0, spin=0.0):
    """yaw: turn around world up; pitch: camera elevation; spin: rotate final image in screen plane."""
    # plane's own attitude: bank (roll around x), nose_pitch (around y)
    att = mm(rot("y", nose_pitch), rot("x", bank))
    # map plane coords (x fwd-to-tail, y right, z up) to world (X right, Y up, Z toward viewer) for a side view
    base = ((1, 0, 0), (0, 0, 1), (0, -1, 0))
    m = mm(base, att)
    m = mm(rot("y", yaw), m)
    m = mm(rot("x", pitch), m)
    m = mm(rot("z", spin), m)
    return m


LXY = (-0.6, 0.8, 0.0)
SH_HI, SH_LO = 0.05, -0.05


def shade(n, pal, n0=(0, 0, 0)):
    d = dot(sub(n, n0), LXY)
    if d > SH_HI:
        return pal[0]
    if d > SH_LO:
        return pal[1]
    return pal[2]


def project(m, pts, scale, ox, oy):
    out = []
    for q in pts:
        v = mv(m, q)
        out.append((ox + v[0] * scale, oy - v[1] * scale, v[2]))
    return out


def build(pose, view, scale=200, ox=0, oy=0, nose_cap=0.14, body="cobalt", under="paper", spine="paper"):
    m = view_matrix(**view)
    n_top = mv(m, (0, 0, 1))
    polys = []
    for name, pts, side, kind, folds in model(pose):
        a, b, c = [mv(m, q) for q in pts[:3]]
        n = norm(cross(sub(b, a), sub(c, a)))
        # outward/top side: wings top = +z plane, keel outside = away from centre
        hint = (0, 0, 1) if kind == "wing" else (0, -1 if side == "l" else 1, 0)
        hint_v = mv(m, hint)
        if dot(n, hint_v) < 0:
            n = tuple(-c for c in n)
        facing = n[2] > 0  # top/outer side faces the viewer
        sn = n if facing else tuple(-c for c in n)
        if kind == "keel":
            pal_key = body if facing else under
        elif name.startswith("inner"):
            pal_key = spine if facing else body
        else:
            pal_key = body if facing else under
        parts = []
        if nose_cap:
            cap, cf = clip_x(pts, nose_cap, True, folds)
            rest, rf = clip_x(pts, nose_cap, False, folds)
            if len(cap) >= 3:
                parts.append((cap, "pollen", [0] * len(cap)))
            if len(rest) >= 3:
                parts.append((rest, pal_key, rf))
        else:
            parts.append((pts, pal_key, folds))
        for pp, pk, ff in parts:
            pr = project(m, pp, scale, ox, oy)
            z = sum(q[2] for q in pr) / len(pr)
            ref = n_top if facing else tuple(-c for c in n_top)
            fill = PAL[pk][2] if (kind == "keel" and pk != "pollen") else shade(sn, PAL[pk], ref)
            polys.append(dict(name=name, pts=pr, fill=fill, pk=pk, folds=ff, z=z, kind=kind, side=side, facing=facing))
    polys.sort(key=lambda d: d["z"])
    return polys, m


def eye_anchor(pose, view, scale, ox, oy, which):
    """Screen position of an eye: a point on the inner wing near the nose."""
    m = view_matrix(**view)
    span = pose.get("span", 0.36)
    ex = pose.get("eye_x", 0.50)
    ey = pose.get("eye_y", 0.075)
    s = -1 if which == "l" else 1
    lift = pose.get("lift_l" if which == "l" else "lift_r", pose.get("lift", 0.10))
    q = (ex, s * ey, lift * (ey / span) * 0.9 + 0.012)
    v = mv(m, q)
    # visibility: is the top of that wing facing us?
    n = mv(m, (0, 0, 1))
    return (ox + v[0] * scale, oy - v[1] * scale, v[2]), n[2]


def poly_d(pts):
    return "M" + " L".join(f"{x:.2f},{y:.2f}" for x, y, *_ in pts) + " Z"


def bbox(polys):
    xs = [p[0] for d in polys for p in d["pts"]]
    ys = [p[1] for d in polys for p in d["pts"]]
    return min(xs), min(ys), max(xs), max(ys)


def tip_point(polys):
    """The screen point of the nose (vertex (0,0,0)) = the first point of every facet."""
    return polys[0]["pts"][0] if polys else (0, 0)
