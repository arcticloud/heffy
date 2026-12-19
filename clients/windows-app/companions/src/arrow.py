from paper import render, placed
from heffy import svg_doc

K = 0.38


def zl(y):
    return K * abs(y)


def arrow_mesh(k=K, flap=True):
    def P(x, y):
        return (x, y, k * abs(y))

    tip, endc = (0, 0, 0), (1.0, 0, 0)
    L = [tip, P(0.60, -0.40), P(0.50, -0.13), P(1.0, -0.13), endc]
    R = [tip, endc, P(1.0, 0.13), P(0.50, 0.13), P(0.60, 0.40)]
    f = [
        dict(pts=L, top="lilac", under="paper", hint=(0, 0.35, 1), folds=[0, 0, 0, 0, 1]),
        dict(pts=R, top="lilac", under="paper", hint=(0, -0.35, 1), folds=[1, 0, 0, 0, 0]),
    ]
    if flap:
        f.append(
            dict(
                pts=[P(0.84, -0.13), P(1.0, -0.0), P(1.0, -0.13)],
                top="paper",
                under="paper",
                hint=(0, 0.35, 1),
                zbias=0.5,
                cap=False,
            )
        )
    return f


if __name__ == "__main__":
    inner = []
    views = [
        dict(yaw=-0.85, pitch=0.75),
        dict(yaw=-1.1, pitch=0.9),
        dict(yaw=-0.6, pitch=0.6),
        dict(yaw=-0.85, pitch=0.75, bank=-0.3),
    ]
    exprs = ["calm", "perk", "done", "error"]
    for i, v in enumerate(views):
        s = render(
            arrow_mesh(),
            v,
            230,
            (0, 0, 0),
            cap_axis=(1, 0, 0),
            cap_len=0.13,
            eyes=(0.40, 0, 0.02),
            expr=exprs[i],
            uid=f"a{i}",
            eye_r=0.085,
        )
        inner.append(placed(s, (40 + i * 300, 40)))
    open("svg/arrow-t.svg", "w").write(svg_doc("\n".join(inner), 1200, 320, bg="#F2F0EA"))
