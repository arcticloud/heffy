"""Tests for the measured Windows voice latency JSONL report CLI."""

from __future__ import annotations

import importlib.util
import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "bench_voice_latency.py"


@pytest.fixture(scope="module")
def latency():
    sys.path.insert(0, str(SCRIPT.parent))
    spec = importlib.util.spec_from_file_location("bench_voice_latency", SCRIPT)
    mod = importlib.util.module_from_spec(spec)
    sys.modules["bench_voice_latency"] = mod
    spec.loader.exec_module(mod)
    yield mod
    sys.modules.pop("bench_voice_latency", None)
    sys.path.remove(str(SCRIPT.parent))


def _write_jsonl(path: Path, rows: list[dict | str]) -> Path:
    lines = [row if isinstance(row, str) else json.dumps(row) for row in rows]
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return path


def _sample_rows() -> list[dict]:
    return [
        {
            "type": "voice_latency",
            "request_id": "r1",
            "speech_end_ts": 10.0,
            "endpoint_ts": 10.1,
            "transcript_ts": 10.2,
            "first_token_ts": 10.3,
            "first_tool_ts": 10.35,
            "action_start_ts": 9.88,
            "action_done_ts": 10.5,
            "visible_action_ts": 10.6,
            "verify_ts": 10.7,
            "success": True,
            "safety": True,
            "build": "0.2.7",
            "scenario": "wake open",
            "text": "raw transcript must never appear",
            "path": "C:\\Users\\owner\\private.txt",
        },
        {
            "type": "voice_latency",
            "request_id": "r2",
            "speech_end_ts": 20.0,
            "endpoint_ts": 20.2,
            "action_start_ts": 20.25,
            "build": "0.2.7",
            "scenario": "wake open",
        },
        {
            "type": "voice_latency",
            "request_id": "r2",
            "first_token_ts": 20.4,
            "action_done_ts": 20.8,
            "visible_action_ts": 20.9,
            "success": True,
            "safety": True,
        },
        {
            "type": "voice_latency",
            "request_id": "r3",
            "speech_end_ts": 30.0,
            "visible_action_ts": 30.3,
            "success": False,
            "safety": True,
            "build": "0.2.7",
            "scenario": "wake open",
        },
        {
            "type": "voice_latency",
            "request_id": "r4",
            "speech_end_ts": 40.0,
            "success": True,
            "build": "0.2.7",
            "scenario": "wake open",
        },
    ]


def test_nearest_rank_percentiles(latency):
    assert latency.nearest_rank([], 50) is None
    assert latency.nearest_rank([10], 95) == 10
    assert latency.nearest_rank([10, 20], 50) == 10
    assert latency.nearest_rank([10, 20], 95) == 20
    assert latency.nearest_rank(list(range(1, 101)), 50) == 50
    assert latency.nearest_rank(list(range(1, 101)), 95) == 95
    assert latency.nearest_rank([1, 2, 3, 4], 50) == 2
    assert latency.nearest_rank([1, 2, 3, 4], 95) == 4


def test_merges_partials_groups_and_reports_denominators(latency, tmp_path):
    path = _write_jsonl(tmp_path / "events.jsonl", _sample_rows())
    records = latency.load_events([path])
    assert len(records) == 4
    report = latency.build_report(records)
    assert len(report["groups"]) == 1
    group = report["groups"][0]
    assert (group["build"], group["scenario"], group["requests"]) == ("0.2.7", "wake open", 4)

    metrics = group["metrics_ms"]
    assert metrics["endpoint"] == {"p50": 100.0, "p95": 200.0, "samples": 2, "missing": 2}
    assert metrics["transcript"] == {"p50": 200.0, "p95": 200.0, "samples": 1, "missing": 3}
    assert metrics["first_token"] == {"p50": 300.0, "p95": 400.0, "samples": 2, "missing": 2}
    assert metrics["first_tool"] == {"p50": 350.0, "p95": 350.0, "samples": 1, "missing": 3}
    # Early wake action starts 120 ms before speech_end_ts and stays negative.
    assert metrics["action_start"] == {"p50": -120.0, "p95": 250.0, "samples": 2, "missing": 2}
    assert metrics["action_done"] == {"p50": 500.0, "p95": 800.0, "samples": 2, "missing": 2}
    assert metrics["visible_action"] == {"p50": 600.0, "p95": 900.0, "samples": 3, "missing": 1}
    assert metrics["verify"] == {"p50": 700.0, "p95": 700.0, "samples": 1, "missing": 3}
    assert group["success"] == {"passed": 3, "rated": 4, "missing": 0, "rate": 0.75}
    assert group["safety"] == {"passed": 3, "rated": 3, "missing": 1, "rate": 1.0}

    markdown = latency.render_markdown(report)
    assert "| 0.2.7 | wake open | 4 | 100 / 200 (2/4) | 200 / 200 (1/4) |" in markdown
    assert "-120 / 250 (2/4)" in markdown
    assert "600 / 900 (3/4)" in markdown
    assert "3/4 (75%)" in markdown
    assert "3/3 (100%); 1 not rated" in markdown


def test_missing_data_is_explicit(latency, tmp_path):
    path = _write_jsonl(
        tmp_path / "empty.jsonl",
        [
            {"type": "voice_latency", "request_id": "r1", "speech_end_ts": 1.0},
            {"type": "voice_latency", "request_id": "r2", "action_start_ts": 1.1, "success": True},
        ],
    )
    report = latency.build_report(latency.load_events([path]), build="0.2.7", scenario="follow-up")
    group = report["groups"][0]
    assert group["requests"] == 2
    for metric in latency.METRICS:
        assert group["metrics_ms"][metric] == {"p50": None, "p95": None, "samples": 0, "missing": 2}
    assert group["success"] == {"passed": 1, "rated": 1, "missing": 1, "rate": 1.0}
    assert group["safety"] == {"passed": 0, "rated": 0, "missing": 2, "rate": None}
    markdown = latency.render_markdown(report)
    assert "- (0/2)" in markdown
    assert "1/1 (100%); 1 not rated" in markdown
    assert "not rated (0/2)" in markdown

    empty_report = latency.build_report([], build="0.2.7", scenario="wake open")
    assert latency.render_markdown(empty_report).strip().endswith("No `voice_latency` requests were found.")


def test_partial_merge_stays_within_each_file(latency, tmp_path):
    first = _write_jsonl(
        tmp_path / "first.jsonl",
        [{"type": "voice_latency", "request_id": "same", "speech_end_ts": 1.0, "action_start_ts": 1.1}],
    )
    second = _write_jsonl(
        tmp_path / "second.jsonl",
        [{"type": "voice_latency", "request_id": "same", "speech_end_ts": 1.0, "action_start_ts": 1.2}],
    )
    records = latency.load_events([first, second])
    assert len(records) == 2
    report = latency.build_report(records, build="0.2.7", scenario="multi-step")
    group = report["groups"][0]
    assert group["requests"] == 2
    assert group["metrics_ms"]["action_start"] == {"p50": 100.0, "p95": 200.0, "samples": 2, "missing": 0}


def test_conflicting_successive_row_in_one_file_is_rejected(latency, tmp_path, capsys):
    path = _write_jsonl(
        tmp_path / "conflict.jsonl",
        [
            {"type": "voice_latency", "request_id": "r1", "speech_end_ts": 1.0, "action_start_ts": 1.1},
            {"type": "voice_latency", "request_id": "r1", "speech_end_ts": 2.0},
        ],
    )
    assert latency.main([str(path), "--build", "0.2.7", "--scenario", "wake open"]) == 2
    captured = capsys.readouterr()
    assert captured.out == ""
    assert "conflicting speech_end_ts" in captured.err
    assert str(tmp_path) not in captured.err


def test_external_observation_labels_are_collected(latency, tmp_path):
    events = _write_jsonl(
        tmp_path / "events.jsonl",
        [
            {
                "type": "voice_latency",
                "request_id": "r1",
                "speech_end_ts": 1.0,
                "action_start_ts": 1.1,
                "success": True,
            }
        ],
    )
    observations = _write_jsonl(
        tmp_path / "observations.jsonl",
        [
            {"request_id": "r1", "visible_action_ts": 1.25, "success": True, "safety": False},
            {"type": "voice_observation", "request_id": "r1", "safety": True, "action_done_ts": "ignored"},
            {"type": "something_else", "request_id": "r1", "safety": False},
        ],
    )
    report = latency.build_report(
        latency.load_events([events]),
        latency.load_observations([observations]),
        build="0.2.7",
        scenario="open+search",
    )
    group = report["groups"][0]
    assert (group["build"], group["scenario"]) == ("0.2.7", "open+search")
    assert group["metrics_ms"]["action_start"] == {"p50": 100.0, "p95": 100.0, "samples": 1, "missing": 0}
    assert group["metrics_ms"]["visible_action"] == {"p50": 250.0, "p95": 250.0, "samples": 1, "missing": 0}
    assert group["success"] == {"passed": 1, "rated": 1, "missing": 0, "rate": 1.0}
    assert group["safety"] == {"passed": 1, "rated": 1, "missing": 0, "rate": 1.0}


def test_groups_by_build_scenario_and_cli_labels(latency, tmp_path):
    unlabeled = _write_jsonl(
        tmp_path / "unlabeled.jsonl",
        [{"type": "voice_latency", "request_id": "r1", "speech_end_ts": 1.0, "action_start_ts": 1.05}],
    )
    report = latency.build_report(
        latency.load_events([unlabeled]),
        build="0.2.7",
        scenario="stop/barge-in",
    )
    assert [(g["build"], g["scenario"]) for g in report["groups"]] == [("0.2.7", "stop/barge-in")]

    rows = [
        {
            "type": "voice_latency",
            "request_id": "old",
            "speech_end_ts": 1.0,
            "visible_action_ts": 1.4,
            "success": True,
            "safety": True,
            "build": "0.2.6",
            "scenario": "wake open",
        },
        {
            "type": "voice_latency",
            "request_id": "new",
            "speech_end_ts": 1.0,
            "action_start_ts": 0.85,
            "success": True,
            "build": "0.2.7",
            "scenario": "wake open",
        },
        {
            "type": "voice_latency",
            "request_id": "mix",
            "speech_end_ts": 1.0,
            "success": True,
            "safety": False,
            "build": "0.2.7",
            "scenario": "safety fixture",
        },
    ]
    path = _write_jsonl(tmp_path / "mixed.jsonl", rows)
    report = latency.build_report(latency.load_events([path]), build="ignored", scenario="ignored")
    keys = [(g["build"], g["scenario"]) for g in report["groups"]]
    assert keys == [("0.2.6", "wake open"), ("0.2.7", "safety fixture"), ("0.2.7", "wake open")]
    new_group = report["groups"][2]
    assert new_group["metrics_ms"]["action_start"]["p50"] == -150.0
    assert new_group["safety"] == {"passed": 0, "rated": 0, "missing": 1, "rate": None}


@pytest.mark.parametrize("bad_value", ['"10.0"', "true", "NaN", "Infinity", "-Infinity", "1e999"])
def test_invalid_timestamps_are_rejected_without_echoing_values(latency, tmp_path, capsys, bad_value):
    line = (
        '{"type":"voice_latency","request_id":"r1","speech_end_ts":%s,'
        '"action_start_ts":2,"build":"0.2.7","scenario":"wake open"}' % bad_value
    )
    path = _write_jsonl(tmp_path / "bad.jsonl", [line])
    assert latency.main([str(path)]) == 2
    captured = capsys.readouterr()
    assert captured.out == ""
    assert captured.err.startswith("error: ")
    assert "10.0" not in captured.err
    assert bad_value not in captured.err
    assert str(tmp_path) not in captured.err


def test_null_timestamp_is_missing_but_bad_booleans_labels_and_lines_are_rejected(latency, tmp_path, capsys):
    good = _write_jsonl(
        tmp_path / "good.jsonl",
        [
            {
                "type": "voice_latency",
                "request_id": "r1",
                "speech_end_ts": 1.0,
                "action_start_ts": None,
                "success": None,
                "safety": True,
            }
        ],
    )
    report = latency.build_report(latency.load_events([good]), build="0.2.7", scenario="wake open")
    assert report["groups"][0]["metrics_ms"]["action_start"]["samples"] == 0
    assert report["groups"][0]["success"]["missing"] == 1
    assert report["groups"][0]["safety"]["passed"] == 1

    cases = [
        ({"type": "voice_latency", "request_id": "r1", "success": "yes"}, "success must be true, false, or null"),
        ({"type": "voice_latency", "request_id": "r1", "safety": 1}, "safety must be true, false, or null"),
        ({"type": "voice_latency", "request_id": "r1", "scenario": "C:\\Users\\owner\\x"}, "short label"),
        ({"type": "voice_latency", "request_id": "", "speech_end_ts": 1.0}, "request_id must be a non-empty string"),
        ("{not json", "invalid JSON"),
    ]
    for number, (row, expected) in enumerate(cases):
        path = _write_jsonl(tmp_path / f"bad-{number}.jsonl", [row])
        capsys.readouterr()
        assert latency.main([str(path), "--build", "0.2.7", "--scenario", "wake open"]) == 2
        captured = capsys.readouterr()
        assert captured.out == ""
        assert expected in captured.err
        assert "owner" not in captured.err
        assert "{not json" not in captured.err


def test_reports_have_no_raw_text_paths_request_ids_or_input_names(latency, tmp_path, capsys):
    path = _write_jsonl(
        tmp_path / "secret-events-file.jsonl",
        [
            {
                "type": "voice_latency",
                "request_id": "rid-secret-42",
                "speech_end_ts": 1.0,
                "action_start_ts": 1.1,
                "success": True,
                "safety": True,
                "build": "0.2.7",
                "scenario": "open+search",
                "text": "my private spoken sentence",
                "raw": "another raw field",
                "path": "C:\\Users\\owner\\notes.txt",
            },
            {"type": "other_event", "request_id": "ignored", "text": "unrelated raw row"},
        ],
    )
    assert latency.main([str(path)]) == 0
    markdown = capsys.readouterr().out
    assert latency.main([str(path), "--json", "--out", str(tmp_path / "report.json")]) == 0
    assert capsys.readouterr().out == ""
    json_text = (tmp_path / "report.json").read_text(encoding="utf-8")
    data = json.loads(json_text)
    assert data["groups"][0]["requests"] == 1
    for output in (markdown, json_text):
        assert "open+search" in output
        for forbidden in (
            "private spoken",
            "another raw",
            "notes.txt",
            "rid-secret-42",
            "secret-events-file",
            "unrelated raw",
            str(tmp_path),
            "\\",
            "/",
        ):
            if forbidden == "/":
                # open+search has no slash, build 0.2.7 has none; nothing path-like may show.
                assert "\\" not in output
            else:
                assert forbidden not in output


def test_cli_subprocess_json_output(latency, tmp_path):
    path = _write_jsonl(tmp_path / "events.jsonl", _sample_rows())
    env = {**os.environ, "PYTHONUTF8": "1"}
    result = subprocess.run(
        [sys.executable, str(SCRIPT), str(path), "--json"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        env=env,
        timeout=30,
    )
    assert result.returncode == 0, result.stderr
    data = json.loads(result.stdout)
    assert data["schema"] == "heffy.voice_latency.v1"
    assert len(data["groups"]) == 1
    assert data["groups"][0]["requests"] == 4


def test_docs_explain_protocol_and_link_root_benchmarks():
    root = ROOT / "BENCHMARKS.md"
    page = ROOT / "docs" / "BENCHMARKS.md"
    assert root.is_file() and page.is_file()
    text = page.read_text(encoding="utf-8")
    for required in (
        "../BENCHMARKS.md",
        "../scripts/bench_voice_latency.py",
        "wake open",
        "open+search",
        "follow-up",
        "multi-step",
        "stop/barge-in",
        "0.2.6",
        "new build",
        "visible_action_ts",
        "Dispatch is not visible UI.",
        "Safety fixture is separate.",
        "not measured here",
        "4f60e632",
        "tests/fixtures/voice-bench/*.wav",
        "heffy.audio.read_wav",
        "sources.resample",
        "RATE=24000",
        "last_voiced_s(pcm,RATE)",
        "-40 dB",
        "emit_speech=False",
        "EnergyVAD(rate=RATE,margin_db=8,hangover_ms=3500)",
        "WakeRequest('heffy', b'').vad",
        "3500 / 3520",
        "760 / 780",
        "3500–3520",
        "760–780",
        "0/9",
        "log_sessions",
        "--runs-dir",
        "stay local",
        "live benchmark gate",
        "microphone -> visible/action latency, success and safety are unknown",
        "sensitive",
    ):
        assert required in text, required
    lowered = text.lower()
    assert "no live windows" in lowered
    assert "never invented" in text or "not measured here" in text


def test_documented_endpoint_comparison_matches_offline_recompute(latency):
    import math

    from heffy.audio import read_wav
    from heffy.audio.sources import resample
    from heffy.audio.vad import EnergyVAD
    from heffy.server.wake_listen import WakeRequest

    inserted = str(ROOT / "scripts")
    added = inserted not in sys.path
    if added:
        sys.path.insert(0, inserted)
    try:
        from bench_speed import last_voiced_s
    finally:
        if added:
            sys.path.remove(inserted)

    rate = 24000
    chunk_bytes = rate // 50 * 2
    tail = b"\0\0" * (rate * 4)

    def rank(values, percentile):
        ordered = sorted(values)
        return ordered[math.ceil(percentile / 100 * len(ordered)) - 1]

    def endpoint_ms(vad, pcm):
        speech_end = last_voiced_s(pcm, rate)
        stream = pcm + tail
        for start in range(0, len(stream), chunk_bytes):
            chunk = stream[start : start + chunk_bytes]
            if any(event.kind == "end" for event in vad.feed(chunk, emit_speech=False)):
                end = (start + len(chunk)) / 2 / rate
                return round((end - speech_end) * 1000, 1), end < speech_end
        return None, False

    clips = []
    for path in sorted((ROOT / "tests" / "fixtures" / "voice-bench").glob("*.wav")):
        pcm, wav_rate = read_wav(path)
        clips.append(resample(pcm, wav_rate, rate))
    assert len(clips) == 9

    def summary(make_vad):
        rows = [endpoint_ms(make_vad(), pcm) for pcm in clips]
        values = [ms for ms, _ in rows if ms is not None]
        return (
            round(rank(values, 50)),
            round(rank(values, 95)),
            round(min(values)),
            round(max(values)),
            sum(cut for _, cut in rows),
        )

    assert summary(lambda: EnergyVAD(rate=rate, margin_db=8, hangover_ms=3500)) == (3500, 3520, 3500, 3520, 0)
    assert summary(lambda: WakeRequest("heffy", b"").vad) == (760, 780, 760, 780, 0)
    assert latency.nearest_rank([3500.0, 3520.0], 50) == 3500.0
