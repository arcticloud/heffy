"""Pure helpers of scripts/bench_talk.py: timing, grading, old-brain verdicts, table."""

from __future__ import annotations

import array
import importlib.util
import math
import sys
import wave
from pathlib import Path
from types import SimpleNamespace

import pytest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "bench_talk.py"
pytestmark = pytest.mark.skipif(not SCRIPT.exists(), reason="needs scripts/bench_talk.py")


@pytest.fixture(scope="module")
def bench():
    sys.path.insert(0, str(SCRIPT.parent))
    spec = importlib.util.spec_from_file_location("bench_talk", SCRIPT)
    mod = importlib.util.module_from_spec(spec)
    sys.modules["bench_talk"] = mod
    spec.loader.exec_module(mod)
    yield mod
    sys.modules.pop("bench_talk", None)
    sys.path.remove(str(SCRIPT.parent))


def pcm(segments: list[tuple[int, float]], rate: int = 24000) -> bytes:
    """Constant-amplitude PCM16: segments of (amplitude, seconds)."""
    out = array.array("h")
    for amp, seconds in segments:
        out.extend([amp] * int(round(rate * seconds)))
    return out.tobytes()


def test_speech_end_is_the_last_chunk_above_minus_40_dbfs(bench):
    audio = pcm([(0, 0.2), (8000, 0.2), (0, 0.4)])
    assert bench.speech_end_s(audio) == pytest.approx(0.4, abs=0.001)
    assert bench.speech_end_s(pcm([(0, 0.5)])) == 0.0
    quiet = pcm([(8000, 0.2), (100, 0.2)])  # ~ -50 dBFS: below the -40 threshold
    assert bench.speech_end_s(quiet) == pytest.approx(0.2, abs=0.001)
    # A quiet frame after loud speech does not extend the speech end.
    loud_then_quiet = pcm([(8000, 0.2), (0, 0.1), (12000, 0.1), (0, 0.3)])
    assert bench.speech_end_s(loud_then_quiet) == pytest.approx(0.4, abs=0.001)


def test_speech_end_uses_20ms_chunks(bench):
    audio = pcm([(8000, 0.31), (0, 0.2)])  # ends 10 ms into a chunk
    end = bench.speech_end_s(audio)
    assert end == pytest.approx(0.32, abs=0.001)


def test_percentiles_linear_and_empty(bench):
    assert bench.pct([], 0.5) is None
    assert bench.pct([7], 0.5) == 7
    assert bench.pct([1, 2, 3, 4], 0.5) == pytest.approx(2.5)
    assert bench.pct([1, 2, 3, 4], 0.95) == pytest.approx(3.85)
    assert bench.pct([None, 10, 20], 0.5) == pytest.approx(15)


def test_command_line_matching(bench):
    assert bench.line_matches("open_edge", 'open "Microsoft Edge"')
    assert bench.line_matches("open_edge", 'open "Edge"')
    assert bench.line_matches("open_edge", 'open "edge"')
    assert not bench.line_matches("open_edge", 'open "https://www.pinterest.com"')
    assert bench.line_matches("open_pinterest", 'open "https://www.pinterest.com"')
    assert bench.line_matches("open_pinterest", 'open "Pinterest"')
    assert not bench.line_matches("open_pinterest", 'open "Microsoft Edge"')
    assert bench.line_matches("new_tab", "press control+t")
    assert bench.line_matches("new_tab", "press ctrl+t")
    assert not bench.line_matches("new_tab", "press control+shift+n")
    assert not bench.line_matches("open_edge", "press control+t")


def test_phrase_key_and_gaps(bench):
    a = bench.Phrase("hello", "voice", rate=1)
    assert bench.phrase_key(a) == bench.phrase_key(bench.Phrase("hello", "voice", rate=1))
    assert bench.phrase_key(a) != bench.phrase_key(bench.Phrase("hello", "voice", rate=0))
    assert bench.phrase_key(a) != bench.phrase_key(bench.Phrase("hello", "other", rate=1))
    assert bench.phrase_key(a) != bench.phrase_key(bench.Phrase("bye", "voice", rate=1))
    slow = bench.Phrase("x", "v", gap_s=15.0, gap_fast_s=3.0)
    plain = bench.Phrase("y", "v", gap_s=0.4)
    assert bench.phrase_gap(slow, False) == 15.0
    assert bench.phrase_gap(slow, True) == 3.0
    assert bench.phrase_gap(plain, True) == 0.4


def test_sapi_script_is_plain_ascii_and_written_with_bom(bench, tmp_path):
    assert bench.SAPI_PS1.isascii()
    assert "SetOutputToWaveFile" in bench.SAPI_PS1
    assert "SpeechAudioFormatInfo(24000" in bench.SAPI_PS1
    assert "SelectVoice" in bench.SAPI_PS1 and "Speak" in bench.SAPI_PS1
    path = bench.write_utf8_bom(tmp_path / "say.ps1", bench.SAPI_PS1)
    raw = path.read_bytes()
    assert raw.startswith(b"\xef\xbb\xbf")
    assert raw.decode("utf-8-sig") == bench.SAPI_PS1


def test_wav_reader_requires_mono_16bit(bench, tmp_path):
    path = tmp_path / "a.wav"
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(24000)
        w.writeframes(b"\x01\x00" * 100)
    data, rate = bench.read_wav_pcm(path)
    assert len(data) == 200 and rate == 24000
    stereo = tmp_path / "stereo.wav"
    with wave.open(str(stereo), "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(24000)
        w.writeframes(b"\x00" * 40)
    with pytest.raises(ValueError):
        bench.read_wav_pcm(stereo)


def test_scenarios_match_the_contract(bench):
    ids = [s.sid for s in bench.SCENARIOS]
    assert ids == ["1", "2", "3", "4", "5", "6"]
    by_id = bench.SCENARIO_BY_ID
    assert by_id["1"].expected == (bench.ExpectedCommand("open_edge", 0, "open Edge"),)
    assert [e.key for e in by_id["2"].expected] == ["open_pinterest", "new_tab"]
    assert [e.said_index for e in by_id["2"].expected] == [1, 2]
    assert by_id["2"].phrases[0].gap_s == 15.0 and by_id["2"].phrases[1].gap_s == 20.0
    assert bench.phrase_gap(by_id["2"].phrases[0], True) == 3.0
    assert bench.phrase_gap(by_id["2"].phrases[1], True) == 3.0
    assert all(e.via == "talk" for e in by_id["2"].expected)
    assert [e.via for e in by_id["3"].expected] == ["name", "chain"]
    assert [e.via for e in by_id["4"].expected] == ["name", "chain"]
    assert by_id["3"].expected[0].said_index == by_id["3"].expected[1].said_index == 0
    assert by_id["4"].expected[0].said_index == by_id["4"].expected[1].said_index == 0
    assert by_id["5"].kind == "nothing" and not by_id["5"].expected
    assert by_id["6"].kind == "stop" and not by_id["6"].expected
    assert all(s.idle_s == 30 for s in bench.SCENARIOS)


def test_grade_negative_and_positive_times_and_success(bench):
    sc = bench.SCENARIO_BY_ID["1"]
    end = 100.0
    early = bench.grade_scenario(sc, [{"line": 'open "Microsoft Edge"', "t": end - 0.25}], {0: end}, True, 0, 1, False)
    assert early["ok"] and early["commands"][0]["ms"] == -250
    late = bench.grade_scenario(sc, [{"line": 'open "Microsoft Edge"', "t": end + 1.2}], {0: end}, False, 0, 1, False)
    assert late["ok"] and late["commands"][0]["ms"] == 1200
    missing = bench.grade_scenario(sc, [], {0: end}, False, 0, 1, False)
    assert not missing["ok"] and missing["commands"][0]["status"] == "missing"
    extra = bench.grade_scenario(
        sc,
        [{"line": 'open "Microsoft Edge"', "t": end}, {"line": "press control+t", "t": end}],
        {0: end},
        False,
        0,
        1,
        False,
    )
    assert not extra["ok"] and len(extra["extra_commands"]) == 1
    asked = bench.grade_scenario(sc, [{"line": 'open "Microsoft Edge"', "t": end}], {0: end}, False, 1, 1, False)
    assert not asked["ok"] and asked["confirm_requests"] == 1


def test_old_brain_marks_follow_ups_and_later_chain_commands_not_supported(bench):
    sc2 = bench.SCENARIO_BY_ID["2"]
    old = bench.grade_scenario(sc2, [], {1: 10.0, 2: 20.0}, False, 0, 1, False)
    assert not old["ok"]
    assert [r["status"] for r in old["commands"]] == ["not supported", "not supported"]
    assert all(r["success"] is False and r["ms"] is None for r in old["commands"])
    sc3 = bench.SCENARIO_BY_ID["3"]
    old_chain = bench.grade_scenario(sc3, [{"line": 'open "Microsoft Edge"', "t": 9.5}], {0: 10.0}, False, 0, 1, False)
    assert old_chain["commands"][0]["success"] is True and old_chain["commands"][0]["ms"] == -500
    assert old_chain["commands"][1]["status"] == "not supported" and old_chain["commands"][1]["success"] is False
    assert not old_chain["ok"]
    new_chain = bench.grade_scenario(
        sc3,
        [{"line": 'open "Microsoft Edge"', "t": 9.5}, {"line": 'open "https://www.pinterest.com"', "t": 11.0}],
        {0: 10.0},
        True,
        0,
        1,
        False,
    )
    assert new_chain["ok"]
    assert [r["ms"] for r in new_chain["commands"]] == [-500, 1000]
    follow = bench.grade_scenario(
        sc2,
        [
            {"line": 'open "https://www.pinterest.com"', "t": 11.0},
            {"line": "press control+t", "t": 21.0},
        ],
        {1: 10.0, 2: 20.0},
        True,
        0,
        1,
        False,
    )
    assert follow["ok"] and [r["ms"] for r in follow["commands"]] == [1000, 1000]


def test_grade_nothing_and_stop(bench):
    sc5 = bench.SCENARIO_BY_ID["5"]
    assert bench.grade_scenario(sc5, [], {}, False, 0, 0, False)["ok"]
    assert not bench.grade_scenario(sc5, [], {}, False, 0, 1, False)["ok"]
    assert not bench.grade_scenario(sc5, [{"line": 'open "Edge"', "t": 1.0}], {}, False, 0, 0, False)["ok"]
    assert not bench.grade_scenario(sc5, [], {}, False, 1, 0, False)["ok"]
    sc6 = bench.SCENARIO_BY_ID["6"]
    assert bench.grade_scenario(sc6, [], {}, False, 0, 1, True)["ok"]
    assert not bench.grade_scenario(sc6, [], {}, False, 0, 1, False)["ok"]
    assert not bench.grade_scenario(sc6, [{"line": 'open "Edge"', "t": 1.0}], {}, False, 0, 1, True)["ok"]


def test_stop_heard_accepts_old_and_new_brain_signals(bench):
    old = SimpleNamespace(
        events=[{"type": "error", "data": {"code": "wake_stop"}}],
        talk_states=[],
    )
    new = SimpleNamespace(
        events=[],
        talk_states=[(1.0, {"open": False, "reason": "stop", "left_s": 0})],
    )
    silent = SimpleNamespace(
        events=[{"type": "talk.state", "data": {"open": True, "reason": "opened"}}],
        talk_states=[(1.0, {"open": False, "reason": "silence", "left_s": 0})],
    )
    assert bench.stop_heard(old) and bench.stop_heard(new)
    assert not bench.stop_heard(silent)


def test_measured_times_and_result_table(bench):
    sc1 = bench.SCENARIO_BY_ID["1"]
    sc5 = bench.SCENARIO_BY_ID["5"]
    r1 = bench.grade_scenario(sc1, [{"line": 'open "Microsoft Edge"', "t": 10.5}], {0: 10.0}, False, 0, 1, False)
    r5 = bench.grade_scenario(sc5, [], {}, False, 0, 0, False)
    r1["scenarios_said"] = sc1.phrases[0].text
    r5["scenarios_said"] = " / ".join(p.text for p in sc5.phrases)
    assert bench.measured_times([r1, r5]) == [500]
    times = [100, 200, 300, 400]
    report = {
        "warmup_ms": 1234.0,
        "stt_warmup_ms": 1000.0,
        "wake_warmup_ms": 234.0,
        "scenarios": [r1, r5],
        "p50_ms": bench.pct(times, 0.5),
        "p95_ms": bench.pct(times, 0.95),
        "confirm_requests": 0,
        "name_measured": True,
    }
    table = bench.result_table(report)
    assert "| 1 |" in table and "| 5 |" in table
    assert "+500" in table and "nothing happened" in table
    assert "warm-up: 1234 ms" in table
    assert "p50: 250 ms, p95: 385 ms" in table
    assert "confirm.request: 0" in table
    report["name_measured"] = False
    assert "name not measured" in bench.result_table(report)
    assert math.isclose(report["p50_ms"], 250.0)
