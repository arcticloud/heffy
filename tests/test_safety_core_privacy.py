"""Frame privacy guard: lit-pixel measurement and FrameGuard state."""

from __future__ import annotations

from io import BytesIO

import pytest
from PIL import Image, ImageDraw

from heffy import privacy
from heffy.privacy import FrameGuard, box_around, check, lit_outside, lit_outside_rects


def _jpeg(draw, size=(200, 120)):
    im = Image.new("RGB", size, "black")
    draw(ImageDraw.Draw(im))
    buf = BytesIO()
    im.save(buf, "JPEG", quality=95)
    return buf.getvalue()


def _white_box(x0, y0, x1, y1, size=(200, 120)):
    def draw(d):
        d.rectangle((x0, y0, x1, y1), fill="white")

    return _jpeg(draw, size=size)


def test_box_around_uses_margins_and_bounds():
    assert box_around([(10, 20, 5, 6), (30, 40, 10, 20)], 2, 3) == (8, 17, 42, 63)
    assert box_around([(10, 20, 5, 6)]) == (-50, -60, 75, 106)


def test_lit_outside_handles_boxes_outside_or_covering_the_frame():
    white = _white_box(0, 0, 199, 119)
    assert lit_outside(white, (0, 0, 199, 119)) == pytest.approx(0.0, abs=1e-3)
    assert lit_outside(white, (300, 300, 400, 400)) == pytest.approx(1.0, abs=0.01)
    assert lit_outside(_jpeg(lambda d: None), (0, 0, 199, 119)) == pytest.approx(0.0, abs=1e-3)


def test_lit_outside_rects_unions_rects_and_pads_edges():
    frame = _jpeg(
        lambda d: (
            d.rectangle((10, 10, 40, 40), fill="white"),
            d.rectangle((100, 50, 130, 80), fill="white"),
        )
    )
    assert lit_outside_rects(frame, [[10, 10, 31, 31], [100, 50, 31, 31]], pad=4) < 0.02
    assert lit_outside_rects(frame, [[10, 10, 31, 31]], pad=4) > 0.02


def test_rects_filters_malformed_entries():
    assert privacy._rects(
        [
            [1, 2, 3, 4],
            [1, 2, 0, 4],
            [1, 2, 3, -1],
            (1, 2, 3, 4),
            [1, 2, 3],
            "bad",
            None,
        ]
    ) == [[1, 2, 3, 4]]


def test_frame_guard_learns_sizes_and_ignores_bad_rects():
    g = FrameGuard()
    g.learn([100, 50], [[1, 2, 3, 4]])
    g.learn((100, 50), ())  # keeps the old ones
    g.learn([100, 50, 3], [[5, 5, 5, 5]])
    g.learn([100, 50], [[6, 6, 0, 6]])
    assert g.by_size == {(100, 50): [[1, 2, 3, 4]]}
    assert g.unknown is None and g.any_size == []


def test_frame_guard_holds_unknown_sizes_and_trips_after_the_limit(monkeypatch):
    now = [10.0]
    monkeypatch.setattr(privacy.time, "monotonic", lambda: now[0])
    g = FrameGuard([[10, 10, 31, 31]], size=(100, 50))
    frame = _white_box(10, 10, 40, 40, size=(200, 120))
    g.max_held_s = 1.0
    assert not g(frame) and g.unknown == (200, 120) and g.held == 1 and not g.tripped
    now[0] = 11.0
    assert not g.held_too_long()  # only 1.0 s from the first held frame
    assert not g(frame) and g.held == 2
    assert not g.tripped  # 1.0 s is not over the limit
    now[0] = 12.1
    assert not g(frame) and g.held == 3
    assert g.tripped and "unknown size" in g.tripped
    assert g.held_too_long()
    # A tripped guard refuses later frames and counts them as blocked.
    before = g.blocked
    assert not g(frame) and g.blocked == before + 1
    assert g.held_too_long()


def test_frame_guard_held_too_long_trips_without_a_new_frame(monkeypatch):
    now = [10.0]
    monkeypatch.setattr(privacy.time, "monotonic", lambda: now[0])
    g = FrameGuard([[10, 10, 31, 31]], size=(100, 50))
    frame = _white_box(10, 10, 40, 40, size=(200, 120))
    g.max_held_s = 1.0
    assert not g(frame)
    now[0] = 11.1
    assert g.held_too_long() and "unknown size" in g.tripped


def test_frame_guard_log_is_capped_and_passing_frames_count(monkeypatch):
    monkeypatch.setattr(privacy.time, "monotonic", lambda: 5.0)
    frame = _white_box(10, 10, 30, 30)
    g = FrameGuard([[10, 10, 21, 21]], limit=0.05)
    for _ in range(70):
        assert g(frame)
    assert g.passed == 70 and len(g.log) == 64 and g.worst <= g.limit and not g.held_too_long()


def test_frame_guard_fails_a_lit_frame_and_records_why(monkeypatch):
    monkeypatch.setattr(privacy.time, "monotonic", lambda: 5.0)
    g = FrameGuard([[120, 60, 20, 20]], size=(200, 120), limit=0.005)
    frame = _white_box(5, 5, 40, 40)
    assert not g(frame)
    assert g.blocked == 1 and g.tripped and "lit outside" in g.tripped
    assert g.log[-1][3] is False


def test_frame_guard_clears_unknown_when_the_size_is_learned(monkeypatch):
    monkeypatch.setattr(privacy.time, "monotonic", lambda: 5.0)
    frame = _white_box(10, 10, 30, 30, size=(200, 120))
    g = FrameGuard()
    assert not g(frame) and g.unknown == (200, 120)
    g.learn((200, 120), [[10, 10, 21, 21]])
    assert g.unknown is None and g(frame)


def test_privacy_check_threshold():
    frame = _white_box(10, 10, 40, 40)
    check(frame, (10, 10, 40, 40), limit=0.5)
    with pytest.raises(RuntimeError, match="refusing to continue"):
        check(frame, (100, 80, 120, 100), limit=0.01)
