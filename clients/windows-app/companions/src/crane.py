import math
from paper import render, placed
from heffy import svg_doc


def crane_mesh(wing=0.55, wing_back=0.15, wing_l=None, wing_r=None):
    wl = wing if wing_l is None else wing_l
    wr = wing if wing_r is None else wing_r
    F, B, D = (0.30, 0, 0.0), (-0.30, 0, 0.0), (0.0, 0, -0.20)
    Lb, Rb = (0.0, -0.13, 0.03), (0.0, 0.13, 0.03)
    f = []
    f += [
        dict(pts=[F, Lb, D], top="mint", hint=(0.2, -1, -0.2), folds=[0, 1, 1], fill_idx=1),
        dict(pts=[Lb, B, D], top="mint", hint=(-0.2, -1, -0.2), folds=[0, 1, 1], fill_idx=2),
        dict(pts=[F, D, Rb], top="mint", hint=(0.2, 1, -0.2), folds=[1, 1, 0], fill_idx=2),
        dict(pts=[Rb, D, B], top="mint", hint=(-0.2, 1, -0.2), folds=[1, 1, 0], fill_idx=2),
    ]
    WL = (-0.05 - wing_back, -0.62, wl)
    WR = (-0.30 - wing_back, 0.42, wr + 0.05)
    f += [
        dict(
            pts=[(0.20, -0.02, 0.02), (-0.24, -0.02, 0.02), WL],
            top="mint",
            under="paper",
            hint=(0, -0.3, 1),
            folds=[1, 0, 0],
            fill_idx=0,
        ),
        dict(
            pts=[(0.20, 0.02, 0.02), WR, (-0.24, 0.02, 0.02)],
            top="mint",
            under="paper",
            hint=(0, 0.3, 1),
            folds=[0, 0, 1],
            fill_idx=1,
        ),
    ]
    NB1, NB2 = (0.14, -0.035, -0.12), (0.30, 0.0, 0.0)
    NT = (0.56, 0.0, 0.50)
    f += [
        dict(pts=[NB1, NB2, NT], top="mint", under="mint", hint=(0, -1, 0), fill_idx=1),
        dict(pts=[(0.14, 0.035, -0.12), NT, NB2], top="mint", hint=(0, 1, 0), fill_idx=2),
    ]
    # chunky head: a folded diamond, the beak tip H is the hotspot
    H = (0.92, 0.0, 0.70)
    Hb = (0.60, 0.0, 0.74)  # back of head (top)
    Hl, Hr = (0.68, -0.09, 0.56), (0.68, 0.09, 0.56)
    f += [
        dict(pts=[NT, Hl, Hb], top="paper", hint=(0, -1, 0.4), fill_idx=1, folds=[0, 0, 0]),
        dict(pts=[Hl, H, Hb], top="paper", hint=(0, -1, 0.4), fill_idx=0, folds=[0, 0, 1]),
        dict(pts=[NT, Hb, Hr], top="paper", hint=(0, 1, 0.4), fill_idx=2),
        dict(pts=[Hr, Hb, H], top="paper", hint=(0, 1, 0.4), fill_idx=2),
    ]
    TB1, TB2 = (-0.16, -0.035, -0.12), (-0.30, 0.0, 0.0)
    TT = (-0.62, 0.0, 0.40)
    f += [
        dict(pts=[TB1, TB2, TT], top="mint", under="mint", hint=(0, -1, 0), fill_idx=1, cap=False),
        dict(pts=[(-0.16, 0.035, -0.12), TT, TB2], top="mint", under="mint", hint=(0, 1, 0), fill_idx=2, cap=False),
    ]
    return f, H


HERO = dict(yaw=math.pi + 0.45, pitch=0.55)
EYES = (0.70, 0.0, 0.64)


def crane_svg(expr="calm", view=HERO, uid="c", scale=230, **kw):
    mesh, H = crane_mesh(**{k: v for k, v in kw.items() if k in ("wing", "wing_back", "wing_l", "wing_r")})
    rk = {k: v for k, v in kw.items() if k in ("small", "keyline")}
    return render(
        mesh,
        view,
        scale,
        H,
        cap_axis=(-0.8, 0, -0.35),
        cap_len=0.07,
        eyes=EYES,
        expr=expr,
        uid=uid,
        eye_r=0.068,
        eye_gap=0.95,
        **rk,
    )


if __name__ == "__main__":
    inner = []
    views = [
        dict(yaw=math.pi + 0.45, pitch=0.55),
        dict(yaw=math.pi + 0.35, pitch=0.7),
        dict(yaw=math.pi + 0.6, pitch=0.7),
        dict(yaw=math.pi + 0.25, pitch=0.45),
    ]
    for i, v in enumerate(views):
        s = crane_svg(["calm", "perk", "done", "error"][i], v, uid=f"c{i}")
        inner.append(placed(s, (40 + i * 300, 120), spin=[12, 12, 12, 12][i]))
    open("svg/crane-t.svg", "w").write(svg_doc("\n".join(inner), 1200, 400, bg="#F2F0EA"))
