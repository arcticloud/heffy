"""The companion tool takes an art set in the site's manifest.json layout.

A set is a folder with manifest.json (characters, their tip, centre and
per-state SVG files) and traced SVGs that have no layers and their own
viewBox. `svg2companion.py --set` turns one character of it into the asset
the Windows app embeds, keeping the app's own motion for that character.
"""

import importlib.util
import json
from pathlib import Path

import pytest

TOOL = Path(__file__).resolve().parents[1] / "clients" / "windows-app" / "companions" / "tools" / "svg2companion.py"
SET_STATES = ["idle", "wake", "listening", "thinking", "working", "waiting", "done", "error", "stopped"]


def load_tool():
    spec = importlib.util.spec_from_file_location("svg2companion", TOOL)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def traced(fill, x0):
    # What VTracer writes: an XML prolog, a comment, a 3x viewBox, flat paths
    # with a translate and no layer groups.
    return (
        '<?xml version="1.0" encoding="UTF-8"?>\n<!-- Generator: visioncortex VTracer 0.6.12 -->\n'
        '<svg version="1.1" xmlns="http://www.w3.org/2000/svg" width="352" height="256" viewBox="0 0 1056 768">\n'
        f'<path d="M0 0 C30 0 60 0 90 0 L90 60 L0 60 Z" fill="{fill}" transform="translate({x0},102)"/>\n'
        '<path d="M0 0 L300 0 L300 150 Z" fill="#3457FF" transform="translate(102,102)"/>\n'
        "</svg>\n"
    )


def make_set(root: Path, key="paper-plane", states=SET_STATES, tip=(34.0, 34.0), canvas=(352, 256)):
    files = {}
    for st in states:
        entry = {"label": st.title()}
        for field, sub, suffix, fill in (
            ("svg", "states", "", "#FBF5E9"),
            ("svg_dark", "states-dark", "", "#FBF8F2"),
            ("svg_small", "states-small", "", "#FBF5E9"),
            ("svg_small_dark", "states-small", "-dark", "#FBF8F2"),
        ):
            rel = f"svg/{key}/{sub}/{st}{suffix}.svg"
            p = root / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(traced(fill, 102), encoding="utf-8")
            entry[field] = rel
        files[st] = entry
    manifest = {
        "about": "test set",
        "states": list(states),
        "characters": [
            {
                "no": "01",
                "key": key,
                "name": "Paper plane (default)",
                "canvas": list(canvas),
                "tip": list(tip),
                "visual_tip": [29.5, 28.0],
                "centre": [143.2, 105.0],
                "body_width": 245.0,
                "cursor_scale": {"28": 0.11},
                "states": files,
            }
        ],
    }
    (root / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
    return root / "manifest.json"


def app_motion(root: Path):
    art = root / "art" / "paper-plane"
    art.mkdir(parents=True)
    (art / "companion.json").write_text(
        json.dumps(
            {
                "id": "paper-plane",
                "name": "Paper plane",
                "blurb": "A folded paper plane.",
                "size": 30,
                "small_below": 72,
                "max_tilt": 70,
                "trail": "#7B93FF",
                "states": {
                    "idle": {
                        "layers": {"eyes": [{"ch": "sy", "keys": [[0, 1], [0.07, 0.1], [0.15, 1]], "every": [3, 6]}]}
                    },
                    "thinking": {"motion": [{"ch": "x", "wave": [14, 1.8, 0]}]},
                    "listening": {"layers": {"prop-1": [{"ch": "opacity", "mic": [0.5, 0.5]}]}},
                },
            }
        ),
        encoding="utf-8",
    )
    return art


def test_a_set_character_becomes_an_app_asset_with_the_apps_motion(tmp_path):
    tool = load_tool()
    manifest = make_set(tmp_path / "set")
    art = app_motion(tmp_path)
    out = tool.build_from_set(str(manifest), "paper-plane", str(art))

    # The app's own states, from the set's names.
    assert set(out["states"]) == {
        "idle",
        "idle_wake",
        "listening",
        "thinking",
        "acting",
        "asking",
        "done",
        "error",
        "stopped",
    }
    # Name and motion come from the app's description, geometry from the set.
    assert out["id"] == "paper-plane" and out["name"] == "Paper plane" and out["blurb"] == "A folded paper plane."
    assert out["hotspot"] == [34.0, 34.0] and out["center"] == [143.2, 105.0] and out["length"] == 245.0
    assert out["states"]["thinking"]["motion"] == [{"ch": "x", "wave": [14, 1.8, 0]}]
    # A traced drawing has no eyes or props to move: those tracks are dropped,
    # the figure's own motion stays.
    for st in out["states"].values():
        for variant in ("full", "small"):
            assert [lay["id"] for lay in st[variant]] == ["body"]
            assert "motion" not in st[variant][0]
    # The 3x viewBox lands on the 352 x 256 canvas: the first path starts at
    # (102, 102) / 3 = (34, 34), the hotspot.
    first = out["states"]["idle"]["full"][0]["shapes"][0]
    assert first["d"].startswith("M34 34")
    # The overlay and the dark cards get the drawing with its paper keyline.
    assert first["fill"] == "#FBF8F2"


def test_the_light_drawings_can_be_chosen_instead(tmp_path):
    tool = load_tool()
    manifest = make_set(tmp_path / "set")
    out = tool.build_from_set(str(manifest), "paper-plane", str(app_motion(tmp_path)), light=True)
    assert out["states"]["idle"]["full"][0]["shapes"][0]["fill"] == "#FBF5E9"


def test_a_character_without_an_app_description_still_imports(tmp_path):
    tool = load_tool()
    manifest = make_set(tmp_path / "set", key="hedgehog")
    out = tool.build_from_set(str(manifest), "hedgehog", None)
    assert out["id"] == "hedgehog" and out["name"] == "Paper plane"  # "(default)" is the site's note, not a name
    assert out["states"]["idle"]["full"]


def test_a_set_that_does_not_fit_the_app_is_refused(tmp_path):
    tool = load_tool()
    with pytest.raises(tool.ArtError, match="canvas"):
        tool.build_from_set(str(make_set(tmp_path / "a", canvas=(400, 300))), "paper-plane", None)
    with pytest.raises(tool.ArtError, match="no character"):
        tool.build_from_set(str(make_set(tmp_path / "b")), "robot-glove", None)
    with pytest.raises(tool.ArtError, match="idle"):
        tool.build_from_set(str(make_set(tmp_path / "c", states=["done"])), "paper-plane", None)


def test_the_app_mark_can_come_from_the_set(tmp_path):
    tool = load_tool()
    manifest = make_set(tmp_path / "set")
    mark = tool.mark_from_set(str(manifest), "paper-plane")
    assert set(mark) == {"format", "box", "small", "medium", "large"} and mark["box"] == [256, 256]
    for cls in ("small", "medium", "large"):
        b = tool.bounds(mark[cls])
        # It fills the width and sits at the bottom, leaving the top-right
        # corner to the tray's listening dot.
        assert b[0] >= 0 and b[2] <= 256 and b[2] - b[0] > 200
        assert b[3] <= 256 and b[1] > 0.3 * 256


def test_traced_curves_become_lighter_polylines_that_stay_on_the_outline(tmp_path):
    tool = load_tool()
    # A circle of radius 60 traced as 72 short cubic pieces, like a tracer writes it.
    import math

    pts = [(176 + 60 * math.cos(2 * math.pi * i / 72), 128 + 60 * math.sin(2 * math.pi * i / 72)) for i in range(73)]
    d = (
        f"M{pts[0][0]:.3f} {pts[0][1]:.3f}"
        + "".join(
            f"C{a[0] + (b[0] - a[0]) / 3:.3f} {a[1] + (b[1] - a[1]) / 3:.3f} {a[0] + 2 * (b[0] - a[0]) / 3:.3f} {a[1] + 2 * (b[1] - a[1]) / 3:.3f} {b[0]:.3f} {b[1]:.3f}"
            for a, b in zip(pts, pts[1:])
        )
        + "Z"
    )
    shape = {"d": tool.path_d(tool.parse_path(d)), "fill": "#3457FF"}
    light = tool.simplify([shape])[0]
    assert len(light["d"]) < len(shape["d"]) / 2 and light["fill"] == "#3457FF"
    # The input is 72 chords of the circle (each sags 0.057 inside it). Every
    # kept point is on that outline, and no stretch between two kept points
    # strays further than the 0.1 unit tolerance from it.
    sag = 60 * (1 - math.cos(math.pi / 72))
    poly = tool.flatten(tool.parse_path(light["d"]), 1)[0]
    for x, y in poly:
        assert -sag - 0.01 < math.hypot(x - 176, y - 128) - 60 < 0.01
    for i in range(len(poly) - 1):
        (ax, ay), (bx, by) = poly[i], poly[i + 1]
        mx, my = (ax + bx) / 2, (ay + by) / 2
        assert 60 - math.hypot(mx - 176, my - 128) < sag + 0.1 + 0.01


def mood(fill, x0=102):
    # A traced drawing whose second shape is the state's mood colour.
    return traced("#FBF8F2", x0).replace('fill="#3457FF"', f'fill="{fill}"')


def paint(root: Path, key, state, fill, x0=102):
    for sub, suffix in (("states", ""), ("states-dark", ""), ("states-small", ""), ("states-small", "-dark")):
        (root / f"svg/{key}/{sub}/{state}{suffix}.svg").write_text(mood(fill, x0), encoding="utf-8")


def colours(state):
    return {sh["fill"] for v in ("full", "small") for lay in state[v] for sh in lay["shapes"]}


def test_violet_and_lavender_are_told_from_the_cobalt_blues_inks_and_paper():
    tool = load_tool()
    for c in ("#8B82F3", "#7A51FE", "#673FD9", "#8282F9", "#8F8BFD", "#B07CFF"):
        assert tool.violet(c), c
    for c in (
        "#3D5BFF",
        "#1F3AF9",
        "#2F4CFE",
        "#4C8DFF",
        "#2B79FD",
        "#7B93FF",
        "#14152B",
        "#090910",
        "#FEFEFF",
        "#FF615F",
        "#FBF8F2",
        "none",
        None,
    ):
        assert not tool.violet(c), c


def test_a_violet_state_comes_from_the_other_set_when_it_has_the_same_drawing(tmp_path):
    tool = load_tool()
    manifest = make_set(tmp_path / "cobalt")
    make_set(tmp_path / "teal")
    paint(tmp_path / "cobalt", "paper-plane", "thinking", "#8B82F3")
    paint(tmp_path / "teal", "paper-plane", "thinking", "#4C8DFF")
    paint(tmp_path / "cobalt", "paper-plane", "error", "#8282F9")
    paint(tmp_path / "teal", "paper-plane", "error", "#5AA0FF")
    # Without the rule the violet stays: nothing is recoloured by the tool.
    plain = tool.build_from_set(str(manifest), "paper-plane", None)
    assert "#8B82F3" in colours(plain["states"]["thinking"])
    out = tool.build_from_set(str(manifest), "paper-plane", None, no_violet=str(tmp_path / "teal"))
    assert "#4C8DFF" in colours(out["states"]["thinking"]) and "#5AA0FF" in colours(out["states"]["error"])
    for st in out["states"].values():
        assert not any(tool.violet(c) for c in colours(st))
    # The states without violet stay the set's own.
    assert out["states"]["idle"] == plain["states"]["idle"]


def test_violet_thinking_without_the_same_drawing_elsewhere_keeps_the_idle_one(tmp_path):
    tool = load_tool()
    manifest = make_set(tmp_path / "cobalt")
    make_set(tmp_path / "teal")
    paint(tmp_path / "cobalt", "paper-plane", "thinking", "#8B82F3")
    # Drawn smaller and further left in the other set: the tip would move.
    paint(tmp_path / "teal", "paper-plane", "thinking", "#4C8DFF", x0=30)
    out = tool.build_from_set(str(manifest), "paper-plane", None, no_violet=str(tmp_path / "teal"))
    for v in ("full", "small"):
        assert out["states"]["thinking"][v] == out["states"]["idle"][v]
    # No file at all in the other set: the same.
    manifest2 = make_set(tmp_path / "cobalt2")
    paint(tmp_path / "cobalt2", "paper-plane", "thinking", "#8B82F3")
    out = tool.build_from_set(str(manifest2), "paper-plane", None, no_violet=str(tmp_path / "empty"))
    assert out["states"]["thinking"]["full"] == out["states"]["idle"]["full"]


def test_another_violet_state_with_nothing_to_take_its_place_is_refused(tmp_path):
    tool = load_tool()
    manifest = make_set(tmp_path / "cobalt")
    paint(tmp_path / "cobalt", "paper-plane", "done", "#8B82F3")
    with pytest.raises(tool.ArtError, match="done has violet"):
        tool.build_from_set(str(manifest), "paper-plane", None, no_violet=str(tmp_path / "empty"))


def test_the_planes_poses_are_written_for_the_pages_with_their_bounds(tmp_path):
    tool = load_tool()
    root = tmp_path / "set"
    manifest = make_set(root)
    m = json.loads(manifest.read_text(encoding="utf-8"))
    actions = {}
    for name, x0 in (("wave-hello", 150), ("sleeping", 300)):
        rel = f"svg/paper-plane/actions/{name}.svg"
        (root / rel).parent.mkdir(parents=True, exist_ok=True)
        (root / rel).write_text(
            '<svg xmlns="http://www.w3.org/2000/svg" width="600" height="400" viewBox="0 0 1800 1200">'
            f'<path d="M{x0} 150 L{x0 + 600} 150 L{x0 + 600} 450 Z" fill="#3D5BFF"/></svg>',
            encoding="utf-8",
        )
        actions[name] = {"svg": rel}
    m["characters"][0]["actions"] = actions
    manifest.write_text(json.dumps(m), encoding="utf-8")
    out = tool.poses_from_set(str(manifest), "paper-plane", ["wave-hello", "sleeping"])
    assert out["box"] == [600.0, 400.0] and set(out["poses"]) == {"wave-hello", "sleeping"}
    # The 3x viewBox lands on the 600 x 400 canvas, and the bounds frame what is drawn.
    assert out["poses"]["wave-hello"]["bounds"] == [50.0, 50.0, 250.0, 150.0]
    assert out["poses"]["sleeping"]["full"][0]["shapes"][0]["fill"] == "#3D5BFF"
    with pytest.raises(tool.ArtError, match="no pose"):
        tool.poses_from_set(str(manifest), "paper-plane", ["typing"])
