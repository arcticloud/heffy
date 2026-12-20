"""Heffy paper plane: state poses, props, action poses. Writes SVGs."""

import math
import os
from heffy import plane_svg, svg_doc, INK

COL = dict(
    ink=INK,
    paper="#FFFDF8",
    cobalt="#3457FF",
    cobalt_l="#7B93FF",
    cobalt_d="#2337C8",
    pollen="#FFCE3A",
    pollen_d="#E8B21F",
    mint="#22C993",
    berry="#FF4A6B",
    slate="#8C92A8",
    lilac="#A99BFF",
)

BOX = (352, 256)  # state canvas
TIP = (34.0, 34.0)  # the hotspot: fixed in every state
SCALE = 236


def placed(
    pose=None,
    view=None,
    expr="calm",
    spin=0.0,
    scale=SCALE,
    tip=TIP,
    small=False,
    uid="a",
    line=None,
    keyline=None,
    eyes="both",
):
    """Plane with its nose exactly on `tip`, rotated by `spin` degrees around the nose.
    Big spins counter-rotate the face so the eyes stay upright."""
    if abs(spin) > 20:
        pose = dict(pose or {})
        pose.setdefault("eye_spin", -spin * 0.85)
    g, t, polys = plane_svg(
        pose=pose,
        view=view,
        expr=expr,
        scale=scale,
        ox=0,
        oy=0,
        uid=uid,
        small=small,
        line=line,
        keyline=keyline,
        eyes=eyes,
    )
    dx, dy = tip[0] - t[0], tip[1] - t[1]
    return f'<g transform="rotate({spin:.2f} {tip[0]:.2f} {tip[1]:.2f}) translate({dx:.2f} {dy:.2f})">{g}</g>'


# ---------- props (always to the right of the body) ----------
def lw(s=1.0):
    return 5.2 * s


def badge(cx, cy, r, fill, glyph, s=1.0):
    w = lw(s)
    out = [f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="{fill}" stroke="{INK}" stroke-width="{w}"/>']
    if glyph == "check":
        out.append(
            f'<path d="M{cx - r * 0.45},{cy + r * 0.02} L{cx - r * 0.1},{cy + r * 0.36} L{cx + r * 0.48},{cy - r * 0.34}" fill="none" stroke="{INK}" stroke-width="{w * 1.15}" stroke-linecap="round" stroke-linejoin="round"/>'
        )
    elif glyph == "bang":
        out.append(
            f'<path d="M{cx},{cy - r * 0.5} L{cx},{cy + r * 0.1}" stroke="{INK}" stroke-width="{w * 1.25}" stroke-linecap="round"/>'
        )
        out.append(f'<circle cx="{cx}" cy="{cy + r * 0.42}" r="{w * 0.72}" fill="{INK}"/>')
    elif glyph == "pause":
        for k in (-1, 1):
            out.append(
                f'<rect x="{cx + k * r * 0.26 - w * 0.6}" y="{cy - r * 0.42}" width="{w * 1.2}" height="{r * 0.84}" rx="{w * 0.5}" fill="{INK}"/>'
            )
    return "\n".join(out)


def bubble(x, y, w, h, fill, s=1.0, text="?", glyph=None):
    glyph = glyph or INK
    """speech bubble with a short tail toward the body (lower-left); tail and body merge into one outline"""
    lwid = lw(s)
    r = h / 2
    tail = f"M{x + r * 0.55},{y + h - 6} L{x - 8},{y + h + 12} L{x + r * 1.45},{y + h - 1} Z"
    body = f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}"'
    out = [
        f'<path d="{tail}" fill="{INK}" stroke="{INK}" stroke-width="{lwid * 2}" stroke-linejoin="round"/>',
        body + f' fill="{INK}" stroke="{INK}" stroke-width="{lwid * 2}"/>',
        f'<path d="{tail}" fill="{fill}"/>',
        body + f' fill="{fill}"/>',
    ]
    if text == "?":
        cx, cy = x + w / 2, y + h / 2
        out.append(
            f'<path d="M{cx - 6.5},{cy - 6} Q{cx - 6},{cy - 13} {cx},{cy - 13} Q{cx + 7},{cy - 13} {cx + 7},{cy - 6.5} Q{cx + 7},{cy - 1.5} {cx},{cy + 1} L{cx},{cy + 4}" fill="none" stroke="{glyph}" stroke-width="{lwid * 1.05}" stroke-linecap="round" stroke-linejoin="round"/>'
        )
        out.append(f'<circle cx="{cx}" cy="{cy + 10.5}" r="{lwid * 0.68}" fill="{glyph}"/>')
    return "\n".join(out)


def arcs(cx, cy, color, n=3, s=1.0, start=-38, end=38, gap=13, r0=12):
    out = []
    for k in range(n):
        r = r0 + k * gap
        a0, a1 = math.radians(start), math.radians(end)
        x0, y0 = cx + r * math.cos(a0), cy + r * math.sin(a0)
        x1, y1 = cx + r * math.cos(a1), cy + r * math.sin(a1)
        out.append(
            f'<path d="M{x0:.1f},{y0:.1f} A{r},{r} 0 0 1 {x1:.1f},{y1:.1f}" fill="none" stroke="{color}" stroke-width="{lw(s) * 1.05}" stroke-linecap="round"/>'
        )
    return "\n".join(out)


def dots(x, y, color, s=1.0):
    out = []
    for k, rr in enumerate((5.5, 7, 8.5)):
        out.append(
            f'<circle cx="{x + k * 21}" cy="{y - k * 9}" r="{rr}" fill="{color}" stroke="{INK}" stroke-width="{lw(s) * 0.75}"/>'
        )
    return "\n".join(out)


def rays(cx, cy, color, n=3, r0=10, r1=24, a0=-70, a1=-10, s=1.0):
    out = []
    for k in range(n):
        a = math.radians(a0 + (a1 - a0) * k / max(1, n - 1))
        out.append(
            f'<path d="M{cx + r0 * math.cos(a):.1f},{cy + r0 * math.sin(a):.1f} L{cx + r1 * math.cos(a):.1f},{cy + r1 * math.sin(a):.1f}" stroke="{color}" stroke-width="{lw(s) * 1.1}" stroke-linecap="round"/>'
        )
    return "\n".join(out)


def strips(x, y, color, n=3, length=46, angle=36, s=1.0):
    """speed trail of paper strips behind the plane (lower right)"""
    out = []
    a = math.radians(angle)
    ux, uy = math.cos(a), math.sin(a)
    px, py = -uy, ux
    for k in range(n):
        off = (k - (n - 1) / 2) * 14
        L = length * (1 - 0.22 * abs(k - (n - 1) / 2))
        sx, sy = x + px * off, y + py * off
        out.append(
            f'<path d="M{sx:.1f},{sy:.1f} L{sx + ux * L:.1f},{sy + uy * L:.1f}" stroke="{color}" stroke-width="{lw(s) * 1.1}" stroke-linecap="round"/>'
        )
    return "\n".join(out)


def sparkle(cx, cy, r, color, s=1.0):
    d = f"M{cx},{cy - r} Q{cx + r * 0.18},{cy - r * 0.18} {cx + r},{cy} Q{cx + r * 0.18},{cy + r * 0.18} {cx},{cy + r} Q{cx - r * 0.18},{cy + r * 0.18} {cx - r},{cy} Q{cx - r * 0.18},{cy - r * 0.18} {cx},{cy - r} Z"
    return f'<path d="{d}" fill="{color}" stroke="{INK}" stroke-width="{lw(s) * 0.55}" stroke-linejoin="round"/>'


# ---------- states ----------
STATES = [
    ("idle", "Idle"),
    ("wake", "Heard its name"),
    ("listening", "Listening"),
    ("thinking", "Thinking"),
    ("working", "Working"),
    ("waiting", "Waiting for you"),
    ("done", "Done"),
    ("error", "Error"),
    ("stopped", "Stopped"),
]


def state_svg(sid, uid=None, with_props=True, **kw):
    uid = uid or sid
    sm = kw.get("small", False)
    if sid == "idle":
        body = placed(dict(), expr="calm", uid=uid, **kw)
        prop = ""
    elif sid == "wake":
        body = placed(dict(lift=0.20, span=0.37), expr="perk", spin=-5, uid=uid, **kw)
        prop = rays(266, 92, COL["cobalt"], n=3, r0=22, r1=44, a0=-80, a1=-10) + (
            "" if sm else sparkle(318, 112, 11, COL["lilac"])
        )
    elif sid == "listening":
        body = placed(
            dict(lift_r=0.26, lift_l=0.08),
            view=dict(yaw=-0.85, pitch=0.75, bank=-0.18),
            expr="listen",
            spin=3,
            uid=uid,
            **kw,
        )
        prop = arcs(
            262,
            96,
            COL["cobalt"],
            n=2 if sm else 3,
            start=-46,
            end=46,
            gap=18 if sm else 15,
            r0=18 if sm else 16,
            s=1.4 if sm else 1.0,
        )
    elif sid == "thinking":
        body = placed(dict(lift=0.12), expr="think", spin=-9, uid=uid, **kw)
        prop = dots(278, 72, COL["lilac"])
    elif sid == "working":
        body = placed(
            dict(span=0.31, lift=0.06), view=dict(yaw=-0.85, pitch=0.75, bank=0.12), expr="work", spin=2, uid=uid, **kw
        )
        prop = strips(236, 196, COL["cobalt_l"], n=2 if sm else 3, length=56, angle=34, s=1.4 if sm else 1.0)
    elif sid == "waiting":
        body = placed(dict(lift=0.12), view=dict(yaw=-0.85, pitch=0.75, bank=-0.12), expr="ask", spin=-3, uid=uid, **kw)
        prop = bubble(278, 40, 60, 46, COL["paper"], glyph=COL["cobalt"])
    elif sid == "done":
        body = placed(
            dict(lift=0.16, span=0.36, bend_l=0.16, bend_r=0.16, bend_at=(0.7, 0.5)),
            expr="done",
            spin=-6,
            uid=uid,
            **kw,
        )
        prop = badge(306, 84, 24, COL["mint"], "check") + (
            "" if sm else sparkle(296, 34, 13, COL["mint"]) + sparkle(340, 126, 10, COL["mint"])
        )
    elif sid == "error":
        body = placed(
            dict(lift_l=0.02, lift_r=0.10, bend_l=-0.22, bend_at=(0.55, 0.35)),
            view=dict(yaw=-0.85, pitch=0.75, bank=0.10),
            expr="error",
            spin=6,
            uid=uid,
            **kw,
        )
        prop = badge(306, 84, 24, COL["berry"], "bang")
    elif sid == "stopped":
        body = placed(dict(lift=0.0, span=0.33, flap=0.0), expr="stopped", spin=0, uid=uid, **kw)
        prop = badge(306, 84, 28, COL["slate"], "pause")
    else:
        raise KeyError(sid)
    return body + ("\n" + prop if with_props else "")


if __name__ == "__main__":
    os.makedirs("svg/states", exist_ok=True)
    for sid, _ in STATES:
        open(f"svg/states/{sid}.svg", "w", encoding="utf-8").write(svg_doc(state_svg(sid), *BOX))
    # contact sheet
    W, H = BOX
    inner = []
    for i, (sid, label) in enumerate(STATES):
        x, y = (i % 3) * W, (i // 3) * (H + 30)
        inner.append(f'<g transform="translate({x},{y + 30})">{state_svg(sid, uid=sid + "c")}</g>')
        inner.append(
            f'<text x="{x + 16}" y="{y + 22}" font-size="16" font-family="sans-serif" fill="#171A33">{label}</text>'
        )
    open("svg/t3.svg", "w", encoding="utf-8").write(svg_doc("\n".join(inner), 3 * W, 3 * (H + 30), bg="#F2F0EA"))
