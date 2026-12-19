"""Compose Heffy (paper plane) SVGs: body + eyes + mouth + props."""

import math
from plane import build, eye_anchor, poly_d, mv, INK, PAL

HERO_VIEW = dict(yaw=-0.85, pitch=0.75, spin=0.0)
CREASE = {"cobalt": "#1B2AA0", "paper": "#C9C0AE", "pollen": "#C9920F"}


def ell(cx, cy, rx, ry, rot=0):
    return f'<ellipse cx="{cx:.2f}" cy="{cy:.2f}" rx="{rx:.2f}" ry="{ry:.2f}" transform="rotate({rot:.1f} {cx:.2f} {cy:.2f})"/>'


EXPR = {
    # look: pupil offset in units of eye radius; top: lid cover 0..1; tilt: lid slant (deg, + = inner side down = determined)
    # brow: brow tilt (deg, + = inner side up = worried / asking), drawn only when the key is present
    "calm": dict(look=(-0.30, -0.22), top=0.0, mouth="smile_s"),
    "perk": dict(look=(0.05, -0.12), top=0.0, wide=1.12, mouth="o", brow=-6, brow_up=0.55),
    "listen": dict(look=(0.40, -0.02), top=0.0, wide=1.08, mouth="smile_s"),
    "think": dict(look=(0.30, -0.55), top=0.0, mouth="hm", brow=-10, brow_up=0.30, brow_one=True),
    "work": dict(look=(-0.38, -0.28), top=0.30, tilt=14, mouth="flat"),
    "ask": dict(look=(0.10, -0.05), top=0.0, wide=1.06, mouth="o_s", brow=16, brow_up=0.45),
    "done": dict(closed="happy", mouth="smile"),
    "error": dict(look=(0.0, 0.22), top=0.0, wide=1.0, mouth="wobble", brow=22, brow_up=0.30),
    "stopped": dict(look=(0.0, 0.05), top=0.30, tilt=0, mouth="flat"),
    "sleep": dict(closed="sleep", mouth="sleep"),
    "wink": dict(closed_r="happy", look=(0.15, -0.1), top=0.1, mouth="smile"),
    "focus": dict(look=(-0.38, -0.30), top=0.26, tilt=12, mouth="flat"),
}


def eyes_svg(e, centers, r, body_fill, uid, line):
    """centers: [(x,y),(x,y)] left eye first (screen left). r: eye half-height."""
    out = []
    wide = e.get("wide", 1.0) * e.get("shrink", 1.0)
    for i, (cx, cy) in enumerate(centers):
        rx, ry = 0.74 * r * wide, r * wide
        closed = e.get("closed") or (e.get("closed_r") if i == 1 else None)
        if closed:
            w = rx * 1.05
            if closed == "happy":  # ^ arcs
                d = f"M{cx - w:.2f},{cy + 0.25 * r:.2f} Q{cx:.2f},{cy - 0.95 * r:.2f} {cx + w:.2f},{cy + 0.25 * r:.2f}"
            else:  # closed, relaxed: gentle downward arc
                d = f"M{cx - w:.2f},{cy:.2f} Q{cx:.2f},{cy + 0.55 * r:.2f} {cx + w:.2f},{cy:.2f}"
            out.append(
                f'<path d="{d}" fill="none" stroke="{INK}" stroke-width="{line * 1.25:.2f}" stroke-linecap="round"/>'
            )
            continue
        cid = f"e{uid}{i}"
        out.append(f'<clipPath id="{cid}">{ell(cx, cy, rx, ry)}</clipPath>')
        face = ell(cx, cy, rx, ry).replace("/>", ' fill="#FFFDF8"/>')
        out.append(f"<g>{face}")
        lx, ly = e.get("look", (0.15, 0))
        pr = 0.60 * rx
        px, py = cx + lx * rx * 0.55, cy + ly * ry * 0.55
        out.append(f'<g clip-path="url(#{cid})">')
        out.append(f'<circle cx="{px:.2f}" cy="{py:.2f}" r="{pr:.2f}" fill="{INK}"/>')
        out.append(f'<circle cx="{px - pr * 0.35:.2f}" cy="{py - pr * 0.38:.2f}" r="{pr * 0.30:.2f}" fill="#FFFDF8"/>')
        top = e.get("top_r", e.get("top", 0)) if i == 1 else e.get("top", 0)
        if top > 0:
            tilt = e.get("tilt", 0) * (-1 if i == 0 else 1) * -1
            # lid: big rect whose lower edge sits at cy - ry + 2*ry*top, rotated by tilt
            edge = cy - ry + 2 * ry * top
            out.append(
                f'<g transform="rotate({tilt:.1f} {cx:.2f} {edge:.2f})">'
                f'<rect x="{cx - 3 * rx:.2f}" y="{edge - 4 * ry:.2f}" width="{6 * rx:.2f}" height="{4 * ry:.2f}" fill="{body_fill}"/>'
                f'<line x1="{cx - 3 * rx:.2f}" y1="{edge:.2f}" x2="{cx + 3 * rx:.2f}" y2="{edge:.2f}" stroke="{INK}" stroke-width="{line:.2f}"/></g>'
            )
        out.append("</g>")
        out.append(ell(cx, cy, rx, ry).replace("/>", f' fill="none" stroke="{INK}" stroke-width="{line:.2f}"/>'))
        out.append("</g>")
        if "brow" in e and not (e.get("brow_one") and i == 0):
            bt = e["brow"] * (-1 if i == 0 else 1)
            by = cy - ry - r * e.get("brow_up", 0.35)
            w = rx * 0.78
            out.append(
                f'<path d="M{cx - w:.2f},{by:.2f} Q{cx:.2f},{by - r * 0.16:.2f} {cx + w:.2f},{by:.2f}" transform="rotate({bt:.1f} {cx:.2f} {by:.2f})" '
                f'fill="none" stroke="{INK}" stroke-width="{line * 1.15:.2f}" stroke-linecap="round"/>'
            )
    return "\n".join(out)


def mouth_svg(kind, cx, cy, r, line):
    if not kind:
        return ""
    s = f'fill="none" stroke="{INK}" stroke-width="{line * 1.1:.2f}" stroke-linecap="round" stroke-linejoin="round"'
    if kind == "o":
        return f'<ellipse cx="{cx:.2f}" cy="{cy:.2f}" rx="{r * 0.22:.2f}" ry="{r * 0.28:.2f}" fill="{INK}"/>'
    if kind == "smile_s":
        return f'<path d="M{cx - r * 0.20:.2f},{cy - r * 0.02:.2f} Q{cx:.2f},{cy + r * 0.20:.2f} {cx + r * 0.20:.2f},{cy - r * 0.02:.2f}" {s}/>'
    if kind == "o_s":
        return f'<ellipse cx="{cx:.2f}" cy="{cy:.2f}" rx="{r * 0.14:.2f}" ry="{r * 0.18:.2f}" fill="{INK}"/>'
    if kind == "smile":
        return f'<path d="M{cx - r * 0.42:.2f},{cy - r * 0.08:.2f} Q{cx:.2f},{cy + r * 0.42:.2f} {cx + r * 0.42:.2f},{cy - r * 0.08:.2f}" {s}/>'
    if kind == "flat":
        return f'<path d="M{cx - r * 0.22:.2f},{cy:.2f} L{cx + r * 0.22:.2f},{cy:.2f}" {s}/>'
    if kind == "hm":
        return f'<path d="M{cx - r * 0.2:.2f},{cy + r * 0.04:.2f} Q{cx + r * 0.05:.2f},{cy - r * 0.08:.2f} {cx + r * 0.25:.2f},{cy - r * 0.02:.2f}" {s}/>'
    if kind == "wobble":
        w = r * 0.34
        return f'<path d="M{cx - w:.2f},{cy:.2f} q{w / 3:.2f},{-r * 0.16:.2f} {w * 2 / 3:.2f},0 t{w * 2 / 3:.2f},0 t{w * 2 / 3:.2f},0" {s}/>'
    if kind == "sleep":
        return f'<ellipse cx="{cx:.2f}" cy="{cy:.2f}" rx="{r * 0.14:.2f}" ry="{r * 0.10:.2f}" fill="{INK}"/>'
    return ""


def plane_svg(
    pose=None,
    view=None,
    expr="calm",
    scale=200,
    ox=0,
    oy=0,
    line=None,
    uid="a",
    small=False,
    keyline=None,
    eyes="both",
    split=False,
):
    """Returns (svg_group_string, tip_xy, polys). line: outline width in px."""
    pose = dict(pose or {})
    view = dict(view or HERO_VIEW)
    polys, m = build(pose, view, scale, ox, oy, nose_cap=pose.get("cap", 0.20 if not small else 0.26))
    if line is None:
        line = scale * (0.030 if not small else 0.055)
    thin = line * (0.42 if not small else 0.5)
    g = []
    LAY = dict(keyline=[], body=[], eyes=[], mouth=[])
    # 0) optional keyline (for dark backgrounds at cursor sizes)
    if keyline:
        kw = line * 2 + keyline[1] * 2
        g.append(f'<g fill="{keyline[0]}" stroke="{keyline[0]}" stroke-width="{kw:.2f}" stroke-linejoin="round">')
        for d in polys:
            g.append(f'<path d="{poly_d(d["pts"])}"/>')
        g.append("</g>")
    LAY["keyline"] = g
    g = []
    # 1) silhouette outline under everything
    g.append(f'<g fill="{INK}" stroke="{INK}" stroke-width="{line * 2:.2f}" stroke-linejoin="round">')
    for d in polys:
        g.append(f'<path d="{poly_d(d["pts"])}"/>')
    g.append("</g>")
    # 2) facets, then their fold lines (painter order keeps occlusion right)
    for d in polys:
        if d["pk"] == "pollen":
            g.append(
                f'<path d="{poly_d(d["pts"])}" fill="{PAL["pollen"][1]}" stroke="{PAL["pollen"][1]}" stroke-width="0.8" stroke-linejoin="round"/>'
            )
            continue
        g.append(
            f'<path d="{poly_d(d["pts"])}" fill="{d["fill"]}" stroke="{d["fill"]}" stroke-width="0.8" stroke-linejoin="round"/>'
        )
        if small:
            continue
        crease = CREASE.get(d["pk"], INK)
        pts = d["pts"]
        for i, fl in enumerate(d["folds"]):
            if fl:
                a, b = pts[i], pts[(i + 1) % len(pts)]
                g.append(
                    f'<path d="M{a[0]:.2f},{a[1]:.2f} L{b[0]:.2f},{b[1]:.2f}" stroke="{crease}" stroke-width="{thin:.2f}" stroke-linecap="butt"/>'
                )
    # 3) face
    e = EXPR[expr] if isinstance(expr, str) else expr
    if e is not None:
        pts, vis = [], []
        for w in ("l", "r"):
            (x, y, z), facing = eye_anchor(pose, view, scale, ox, oy, w)
            pts.append((x, y))
            vis.append(facing)
        r = scale * pose.get("eye_r", 0.078 if not small else 0.122)
        mx = (pts[0][0] + pts[1][0]) / 2 + pose.get("eye_dx", 0.3) * r
        my = (pts[0][1] + pts[1][1]) / 2 + pose.get("eye_dy", -0.2) * r
        gap = 1.72 * 0.74 * r * e.get("wide", 1) * pose.get("eye_gap", 1.0)
        a = math.radians(pose.get("eye_tilt", -8))
        hx, hy = math.cos(a) * gap / 2, math.sin(a) * gap / 2
        pts = [(mx - hx, my - hy), (mx + hx, my + hy)]
        body_fill = PAL["paper"][0]
        if eyes == "one":
            pts = [pts[1]]
        es = pose.get("eye_spin", 0.0)
        ecx, ecy = sum(p[0] for p in pts) / len(pts), sum(p[1] for p in pts) / len(pts)
        LAY["body"] = g
        g = []
        if es:
            g.append(f'<g transform="rotate({es:.1f} {ecx:.2f} {ecy:.2f})">')
        g.append(eyes_svg(e, pts, r, body_fill, uid, thin * (1.0 if not small else 1.2)))
        if es:
            g.append("</g>")
        LAY["eyes"] = g
        g = []
        mcx = sum(p[0] for p in pts) / len(pts) + r * 0.45
        mcy = max(p[1] for p in pts) + r * 1.35
        if es:
            g.append(f'<g transform="rotate({es:.1f} {ecx:.2f} {ecy:.2f})">')
        g.append(mouth_svg(e.get("mouth"), mcx, mcy, r * 1.35, thin * 1.5))
        if es:
            g.append("</g>")
        LAY["mouth"] = g
        g = []
    else:
        LAY["body"] = g
        g = []
    tip = mv(m, (0, 0, 0))
    if split:
        return {k: "\n".join(v) for k, v in LAY.items()}, (ox + tip[0] * scale, oy - tip[1] * scale), polys
    return "\n".join(g), (ox + tip[0] * scale, oy - tip[1] * scale), polys


def svg_doc(inner, w, h, bg=None):
    b = f'<rect width="{w}" height="{h}" fill="{bg}"/>' if bg else ""
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">{b}{inner}</svg>'
