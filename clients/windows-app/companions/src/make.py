"""Draw the built-in companions as layered SVG, one file per state.

    python make.py            # writes ../art/<companion>/{full,small}/<state>.svg and ../art/mark/*.svg

The characters are small 3D paper models flat-shaded into SVG (plane.py,
paper.py, arrow.py, crane.py), the Heffy art direction: cobalt outside, paper
inside, a yellow tip that is the hotspot, one ink outline, creases in the deep
tone, a face of two eyes, one prop to the right. Every file is an artist
deliverable in the format `tools/svg2companion.py` reads (see ../README.md):
a 352 x 256 canvas, the hotspot at (34, 34) in every state, and top-level
groups named keyline, body, eyes, mouth and prop-1, prop-2, ...

Only the standard library. Run with PYTHONUTF8=1.
"""

import math
import re
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

from heffy import plane_svg  # noqa: E402
from paper import render  # noqa: E402
from arrow import arrow_mesh  # noqa: E402
from crane import crane_mesh, EYES as CRANE_EYES  # noqa: E402
from states import INK, COL, badge, bubble, arcs, dots, strips, sparkle  # noqa: E402

BOX = (352, 256)
TIP = (34.0, 34.0)
KEYLINE = ("#FBF8F2", 3.2)
# At cursor size one pixel is about 8 units: the rim has to be a whole pixel
# wide there or it breaks into dots on a dark desktop.
KEYLINE_SMALL = ("#FBF8F2", 9.0)
PROP_RIM = 7.0
ART = os.path.normpath(os.path.join(HERE, "..", "art"))

# The overlay's states (asset keys) and the drawing each one uses.
STATES = ["idle", "idle_wake", "listening", "thinking", "acting", "asking", "done", "error", "stopped"]


def lines(s):
    return [x for x in s.split("\n") if x.strip()]


def doc(layers):
    """layers: list of (id, svg, transform or None)."""
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {BOX[0]} {BOX[1]}" width="{BOX[0]}" height="{BOX[1]}">'
    ]
    for lid, svg, xf in layers:
        if not svg.strip():
            continue
        t = f' transform="{xf}"' if xf else ""
        out.append(f'<g id="{lid}"{t}>\n{svg}\n</g>')
    out.append("</svg>\n")
    return "\n".join(out)


def scaled(svg, anchor, k):
    """`svg` scaled by k about `anchor` (bigger props for the small drawing)."""
    if k == 1.0:
        return svg
    ax, ay = anchor
    return f'<g transform="translate({ax:.2f} {ay:.2f}) scale({k:.3f}) translate({-ax:.2f} {-ay:.2f})">\n{svg}\n</g>'


def body_layers(parts, tip_xy, spin):
    dx, dy = TIP[0] - tip_xy[0], TIP[1] - tip_xy[1]
    xf = f"rotate({spin:.2f} {TIP[0]:.2f} {TIP[1]:.2f}) translate({dx:.2f} {dy:.2f})"
    return [
        ("keyline", parts["keyline"], xf),
        ("body", parts["body"], xf),
        ("eyes", parts["eyes"], xf),
        ("mouth", parts["mouth"], xf),
    ]


def rim(svg, w):
    """A paper rim `w` units wide under every element of a prop, in the same
    layer so it moves and fades with the prop: props stay readable on a dark
    desktop, where their ink outline disappears."""
    paper = KEYLINE[0]
    out = []
    for el in re.findall(r"<(?:path|circle|rect|ellipse|line|polyline|polygon)\b[^>]*/>", svg):
        r = re.sub(r'fill="(?!none)[^"]*"', f'fill="{paper}"', el)
        m = re.search(r'stroke-width="([0-9.]+)"', r)
        if m:
            r = r.replace(m.group(0), f'stroke-width="{float(m.group(1)) + 2 * w:.2f}"')
            r = re.sub(r'stroke="[^"]*"', f'stroke="{paper}"', r)
        else:
            r = r.replace("/>", f' stroke="{paper}" stroke-width="{2 * w:.2f}"/>')
        if "stroke-linejoin" not in r:
            r = r.replace("/>", ' stroke-linejoin="round"/>')
        out.append(r)
    return "\n".join(out + [svg])


def prop_layers(items, anchor, k, small=False):
    """Props with an ink outline get a paper rim (wider at cursor size);
    plain coloured strokes (sound arcs, speed strips) have no outline to
    lose and stay as they are."""
    w = PROP_RIM / k if small else KEYLINE[1]
    return [(f"prop-{i + 1}", scaled(rim(s, w) if INK in s else s, anchor, k), None) for i, s in enumerate(items)]


# ---------------------------------------------------------------- the plane

PLANE = {
    # key: (pose, view, expression, spin)
    "idle": ({}, None, "calm", 0),
    "idle_wake": ({}, None, "calm", 0),
    "listening": (dict(lift_r=0.26, lift_l=0.08), dict(yaw=-0.85, pitch=0.75, bank=-0.18), "listen", 3),
    "thinking": (dict(lift=0.12), None, "think", -9),
    "acting": (dict(span=0.31, lift=0.06), dict(yaw=-0.85, pitch=0.75, bank=0.12), "work", 2),
    "asking": (dict(lift=0.12), dict(yaw=-0.85, pitch=0.75, bank=-0.12), "ask", -3),
    "done": (dict(lift=0.16, span=0.36, bend_l=0.16, bend_r=0.16, bend_at=(0.7, 0.5)), None, "done", -6),
    "error": (
        dict(lift_l=0.02, lift_r=0.10, bend_l=-0.22, bend_at=(0.55, 0.35)),
        dict(yaw=-0.85, pitch=0.75, bank=0.10),
        "error",
        6,
    ),
    "stopped": (dict(lift=0.0, span=0.33, flap=0.0), None, "stopped", 0),
}


def props(sid, x, y, small):
    """Props for state `sid`, anchored at the body's right edge (x, y): a
    list of SVG strings, one layer each, and the point they grow from in the
    small drawing."""
    s = 1.3 if small else 1.0  # thicker lines when drawn at cursor size
    if sid == "idle_wake":
        items = lines(arcs(x - 6, y + 40, COL["cobalt_l"], n=1, start=-40, end=40, r0=16, s=s))
    elif sid == "listening":
        # Two arcs at cursor size (three blur into one), in the light cobalt
        # that reads on a dark desktop too.
        items = lines(
            arcs(
                x - 6,
                y + 40,
                COL["cobalt_l"],
                n=2 if small else 3,
                start=-46,
                end=46,
                gap=18 if small else 15,
                r0=18 if small else 16,
                s=s,
            )
        )
    elif sid == "thinking":
        items = lines(dots(x + 6, y + 18, COL["lilac"], s=s))
    elif sid == "acting":
        items = lines(strips(x - 40, y + 118, COL["cobalt_l"], n=2 if small else 3, length=56, angle=34, s=s))
    elif sid == "asking":
        items = [bubble(x + 4, y - 14, 60, 46, COL["paper"], s=s, glyph=COL["cobalt"])]
    elif sid == "done":
        items = [badge(x + 34, y + 30, 24, COL["mint"], "check", s=s)]
        if not small:
            items.append(sparkle(x + 24, y - 20, 13, COL["mint"], s=s))
    elif sid == "error":
        items = [badge(x + 34, y + 30, 24, COL["berry"], "bang", s=s)]
    elif sid == "stopped":
        items = [badge(x + 34, y + 30, 26, COL["slate"], "pause", s=s)]
    else:
        items = []
    return items, (x - 6, y + 40)


def rotated_bbox(polys, tip_xy, spin):
    dx, dy = TIP[0] - tip_xy[0], TIP[1] - tip_xy[1]
    c, s = math.cos(math.radians(spin)), math.sin(math.radians(spin))
    xs, ys = [], []
    for d in polys:
        for p in d["pts"]:
            x, y = p[0] + dx - TIP[0], p[1] + dy - TIP[1]
            xs.append(TIP[0] + c * x - s * y)
            ys.append(TIP[1] + s * x + c * y)
    return min(xs), min(ys), max(xs), max(ys)


def plane_state(sid, small):
    pose, view, expr, spin = PLANE[sid]
    parts, t, polys = plane_svg(
        pose=pose,
        view=view,
        expr=expr,
        scale=236,
        uid=f"p{sid}{int(small)}",
        small=small,
        keyline=KEYLINE_SMALL if small else KEYLINE,
        split=True,
    )
    x0, y0, x1, y1 = rotated_bbox(polys, t, spin)
    items, anchor = props(sid, min(x1 + 10, BOX[0] - 84), y0 + 8, small)
    return doc(body_layers(parts, t, spin) + prop_layers(items, anchor, 1.4 if small else 1.0, small))


# ---------------------------------------------------------------- the family


def m_arrow(expr, kw, uid, small):
    v = dict(yaw=-1.1, pitch=0.9, bank=kw.get("bank", 0.0))
    return render(
        arrow_mesh(k=kw.get("k", 0.38)),
        v,
        245,
        (0, 0, 0),
        cap_axis=(1, 0, 0),
        cap_len=0.13,
        eyes=(0.40, 0, 0.02),
        expr=expr,
        uid=uid,
        eye_r=0.085,
        small=small,
        keyline=KEYLINE_SMALL if small else KEYLINE,
        split=True,
    )


def m_crane(expr, kw, uid, small):
    mesh, h = crane_mesh(wing=kw.get("wing", 0.55), wing_l=kw.get("wing_l"), wing_r=kw.get("wing_r"))
    v = dict(yaw=math.pi + 0.45, pitch=0.55, bank=kw.get("bank", 0.0))
    return render(
        mesh,
        v,
        175,
        h,
        cap_axis=(-0.8, 0, -0.35),
        cap_len=0.07,
        eyes=CRANE_EYES,
        expr=expr,
        uid=uid,
        eye_r=0.068 if not small else 0.06,
        eye_gap=0.95,
        small=small,
        keyline=KEYLINE_SMALL if small else KEYLINE,
        split=True,
    )


FAMILY = {
    "paper-arrow": dict(
        fn=m_arrow,
        spin0=0,
        poses=dict(
            done=dict(k=0.55),
            stopped=dict(k=0.15),
            error=dict(bank=0.35, k=0.3),
            listening=dict(bank=-0.25),
            acting=dict(k=0.28),
        ),
    ),
    # The crane (m_crane) is not shipped: at cursor size its head turns into a
    # dark blob and the face is lost. Add it back here when it reads at 24 px.
}
STATE_CFG = {
    "idle": ("calm", 0),
    "idle_wake": ("calm", 0),
    "listening": ("listen", 3),
    "thinking": ("think", -8),
    "acting": ("work", 2),
    "asking": ("ask", -3),
    "done": ("done", -5),
    "error": ("error", 6),
    "stopped": ("stopped", 0),
}


def member_state(key, sid, small):
    m = FAMILY[key]
    expr, dspin = STATE_CFG[sid]
    parts, t, polys = m["fn"](expr, m["poses"].get(sid, {}), f"{key}{sid}{int(small)}", small)
    spin = m["spin0"] + dspin
    x0, y0, x1, y1 = rotated_bbox(polys, t, spin)
    items, anchor = props(sid, min(x1 + 14, BOX[0] - 84), y0 + 10, small)
    return doc(body_layers(parts, t, spin) + prop_layers(items, anchor, 1.4 if small else 1.0, small))


# ---------------------------------------------------------------- the mark


def mark(size_class):
    """The app and tray mark: the plane alone, nose up-left, filling a square
    256 canvas. `size_class`: small (16-24 px: no face, no creases, heavier
    outline), medium (32-48 px: no creases) or large (64 px and up)."""
    small = size_class != "large"
    eyes = size_class == "large"
    pose = dict(span=0.38, lift=0.12)
    scale = 300
    parts, t, polys = plane_svg(
        pose=pose,
        expr="calm" if eyes else None,
        scale=scale,
        small=small,
        line=scale * (0.07 if size_class == "small" else 0.05 if size_class == "medium" else 0.034),
        uid="mark" + size_class,
        split=True,
    )
    # Fit the rotated plane into the square with an even margin.
    spin = 14.0
    c, s = math.cos(math.radians(spin)), math.sin(math.radians(spin))
    xs, ys = [], []
    for d in polys:
        for p in d["pts"]:
            x, y = p[0] - t[0], p[1] - t[1]
            xs.append(c * x - s * y)
            ys.append(s * x + c * y)
    w, h = max(xs) - min(xs), max(ys) - min(ys)
    outline = scale * (0.07 if size_class == "small" else 0.05 if size_class == "medium" else 0.034)
    k = (256 - 2 * outline - 8) / max(w, h)
    ox = (256 - w * k) / 2 - min(xs) * k
    oy = (256 - h * k) / 2 - min(ys) * k
    xf = f"translate({ox:.2f} {oy:.2f}) scale({k:.4f}) rotate({spin:.2f}) translate({-t[0]:.2f} {-t[1]:.2f})"
    out = ['<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">']
    for lid in ("body", "eyes", "mouth"):
        if parts[lid].strip():
            out.append(f'<g id="{lid}" transform="{xf}">\n{parts[lid]}\n</g>')
    out.append("</svg>\n")
    return "\n".join(out)


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)


def main():
    for sid in STATES:
        for small in (False, True):
            write(os.path.join(ART, "paper-plane", "small" if small else "full", sid + ".svg"), plane_state(sid, small))
            for key in FAMILY:
                write(os.path.join(ART, key, "small" if small else "full", sid + ".svg"), member_state(key, sid, small))
    for size_class in ("small", "medium", "large"):
        write(os.path.join(ART, "mark", size_class + ".svg"), mark(size_class))
    print("art written to", ART)


if __name__ == "__main__":
    main()
