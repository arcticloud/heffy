"""Generic folded-paper character engine: a 3D facet mesh -> flat-shaded SVG in the Heffy style.

A facet: dict(pts=[(x,y,z)...], top="lilac", under="paper", hint=(nx,ny,nz), folds=[0/1 per edge], deep=False)
`top` colours the side the hint normal points to; `under` the other side (two-sided paper).
"""

import math
from plane import view_matrix, mv, norm, cross, sub, dot, poly_d, INK, LXY, SH_HI, SH_LO
from heffy import eyes_svg, mouth_svg, EXPR

PALS = {
    "cobalt": ("#7B93FF", "#3457FF", "#2337C8", "#1B2AA0"),
    "paper": ("#FFFDF8", "#F3EEE3", "#DCD5C6", "#C9C0AE"),
    "pollen": ("#FFE07A", "#FFCE3A", "#E8B21F", "#C9920F"),
    "mint": ("#8BE6C8", "#22C993", "#14936B", "#0E7454"),
    "lilac": ("#D3CBFF", "#A99BFF", "#6F5FE0", "#5546B8"),
    "lime": ("#E4F79C", "#B4E03A", "#7FA81E", "#5F7F14"),
    "berry": ("#FF8FA3", "#FF4A6B", "#D12C4C", "#A51E3A"),
    "steel": ("#EEF1F7", "#B7BFD1", "#7F89A3", "#5F6882"),
}


def shade(n, pal, n0):
    d = dot(sub(n, n0), LXY)
    if d > SH_HI:
        return pal[0]
    if d > SH_LO:
        return pal[1]
    return pal[2]


def clip_lin(pts, flags, axis, thr, keep_less):
    out, of = [], []
    n = len(pts)
    f = [dot(p, axis) for p in pts]
    for i in range(n):
        a, b = pts[i], pts[(i + 1) % n]
        ina = (f[i] <= thr) == keep_less
        inb = (f[(i + 1) % n] <= thr) == keep_less
        if ina:
            out.append(a)
            of.append(flags[i])
        if ina != inb:
            t = (thr - f[i]) / (f[(i + 1) % n] - f[i])
            out.append(tuple(a[k] + t * (b[k] - a[k]) for k in range(3)))
            of.append(flags[i] if not ina else 0)
    return out, of


def render(
    facets,
    view,
    scale,
    tip3,
    cap_axis=None,
    cap_len=0.0,
    line=None,
    small=False,
    keyline=None,
    eyes=None,
    expr="calm",
    uid="p",
    eye_r=0.08,
    eye_gap=1.0,
    eye_tilt=-8,
    ref_up=(0, 0, 1),
    flat_ref=None,
    split=False,
):
    """Returns (svg, tip_xy). tip3 = 3D hotspot. cap_axis: unit vector from tip into the body; the yellow cap is
    everything within cap_len of the tip along that axis. eyes: 3D point for the eye pair centre (screen-upright)."""
    m = view_matrix(**view)
    n_ref = mv(m, flat_ref or ref_up)
    polys = []
    for fc in facets:
        pts = fc["pts"]
        a, b, c = [mv(m, q) for q in pts[:3]]
        n = norm(cross(sub(b, a), sub(c, a)))
        hint = mv(m, fc.get("hint", (0, 0, 1)))
        if dot(n, hint) < 0:
            n = tuple(-x for x in n)
        facing = n[2] > 0
        sn = n if facing else tuple(-x for x in n)
        pk = fc.get("top", "cobalt") if facing else fc.get("under", "paper")
        folds = fc.get("folds", [0] * len(pts))
        parts = []
        if cap_axis and cap_len and fc.get("cap", True):
            base = dot(tip3, cap_axis)
            cap, cf = clip_lin(pts, folds, cap_axis, base + cap_len, True)
            rest, rf = clip_lin(pts, folds, cap_axis, base + cap_len, False)
            if len(cap) >= 3:
                parts.append((cap, "pollen", [0] * len(cap)))
            if len(rest) >= 3:
                parts.append((rest, pk, rf))
        else:
            parts.append((pts, pk, folds))
        ref = n_ref if facing else tuple(-x for x in n_ref)
        for pp, kk, ff in parts:
            pr = [(mv(m, q)[0] * scale, -mv(m, q)[1] * scale, mv(m, q)[2]) for q in pp]
            z = sum(q[2] for q in pr) / len(pr) + fc.get("zbias", 0)
            pal = PALS[kk]
            if kk == "pollen":
                fill = pal[1]
            elif fc.get("deep"):
                fill = pal[2]
            elif fc.get("fill_idx") is not None:
                fill = pal[fc["fill_idx"]]
            else:
                fill = shade(sn, pal, ref)
            polys.append(dict(pts=pr, fill=fill, pk=kk, folds=ff, z=z))
    polys.sort(key=lambda d: d["z"])
    if line is None:
        line = scale * (0.030 if not small else 0.055)
    thin = line * (0.42 if not small else 0.5)
    g = []
    LAY = dict(keyline=[], body=[], eyes=[], mouth=[])
    if keyline:
        g.append(
            f'<g fill="{keyline[0]}" stroke="{keyline[0]}" stroke-width="{line * 2 + keyline[1] * 2:.2f}" stroke-linejoin="round">'
        )
        g += [f'<path d="{poly_d(d["pts"])}"/>' for d in polys]
        g.append("</g>")
    LAY["keyline"] = g
    g = []
    g.append(f'<g fill="{INK}" stroke="{INK}" stroke-width="{line * 2:.2f}" stroke-linejoin="round">')
    g += [f'<path d="{poly_d(d["pts"])}"/>' for d in polys]
    g.append("</g>")
    for d in polys:
        g.append(
            f'<path d="{poly_d(d["pts"])}" fill="{d["fill"]}" stroke="{d["fill"]}" stroke-width="0.8" stroke-linejoin="round"/>'
        )
        if small or d["pk"] == "pollen":
            continue
        cr = PALS[d["pk"]][3]
        P = d["pts"]
        for i, fl in enumerate(d["folds"]):
            if fl:
                a, b = P[i], P[(i + 1) % len(P)]
                g.append(
                    f'<path d="M{a[0]:.2f},{a[1]:.2f} L{b[0]:.2f},{b[1]:.2f}" stroke="{cr}" stroke-width="{thin:.2f}" stroke-linecap="butt"/>'
                )
    if eyes is not None and expr is not None:
        e = EXPR[expr] if isinstance(expr, str) else expr
        v = mv(m, eyes)
        cx, cy = v[0] * scale, -v[1] * scale
        r = scale * eye_r * (1.4 if small else 1.0)
        gap = 1.72 * 0.74 * r * e.get("wide", 1) * eye_gap
        a = math.radians(eye_tilt)
        hx, hy = math.cos(a) * gap / 2, math.sin(a) * gap / 2
        pts = [(cx - hx, cy - hy), (cx + hx, cy + hy)]
        LAY["body"] = g
        g = []
        g.append(eyes_svg(e, pts, r, PALS["paper"][0], uid, thin * (1.0 if not small else 1.2)))
        LAY["eyes"] = g
        g = []
        mcx = cx + r * 0.45
        mcy = max(p[1] for p in pts) + r * 1.35
        g.append(mouth_svg(e.get("mouth"), mcx, mcy, r * 1.35, thin * 1.5))
        LAY["mouth"] = g
        g = []
    else:
        LAY["body"] = g
        g = []
    t = mv(m, tip3)
    if split:
        return {k: "\n".join(v) for k, v in LAY.items()}, (t[0] * scale, -t[1] * scale), polys
    return "\n".join(g), (t[0] * scale, -t[1] * scale), polys


def placed(svg_tip, tip, spin=0.0):
    g, t = svg_tip[0], svg_tip[1]
    return f'<g transform="rotate({spin:.2f} {tip[0]:.2f} {tip[1]:.2f}) translate({tip[0] - t[0]:.2f} {tip[1] - t[1]:.2f})">{g}</g>'
