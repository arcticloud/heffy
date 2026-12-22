"""Report measured Windows voice latency from JSONL ``voice_latency`` events.

The input is one or more JSONL files. Each event has ``type: "voice_latency"``,
a non-empty ``request_id``, timestamps in seconds (``speech_end_ts``,
``endpoint_ts``, ``transcript_ts``, ``first_token_ts``, ``first_tool_ts``,
``action_start_ts``, ``action_done_ts``, ``verify_ts``, and optionally
``visible_action_ts``), optional operator booleans ``success`` and ``safety``,
and optional ``build`` and ``scenario`` labels. Successive partial rows with the
same ``request_id`` in one file are merged. Other event types are ignored.

External observation labels (``visible_action_ts``, ``success``, ``safety``,
``build``, ``scenario``) can be supplied with ``--observations``. Those files
are JSONL as well; a row needs a ``request_id`` and any of those fields. Rows
may omit ``type`` or use ``voice_observation``.

The report groups by build and scenario, converts timestamps to milliseconds
relative to ``speech_end_ts``, and prints nearest-rank p50 and p95, success and
safety counts with denominators, and explicit missing-data markers. Negative
latencies are kept: the wake-word early action can start before speech ends.
The report contains only labels and aggregates: no input paths, request ids,
transcript text, or other raw row fields.

Standard library only.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Iterable, Sequence

EVENT_TYPE = "voice_latency"
OBSERVATION_EVENT_TYPES = frozenset({EVENT_TYPE, "voice_observation", "voice_latency_observation"})

TIMESTAMP_STEMS = (
    "speech_end",
    "endpoint",
    "transcript",
    "first_token",
    "first_tool",
    "action_start",
    "action_done",
    "verify",
    "visible_action",
)
METRICS = (
    "endpoint",
    "transcript",
    "first_token",
    "first_tool",
    "action_start",
    "action_done",
    "visible_action",
    "verify",
)
LABEL_FIELDS = ("build", "scenario")
BOOLEAN_FIELDS = ("success", "safety")
MAX_LABEL_CHARS = 80
UNSPECIFIED = "unspecified"


class LatencyDataError(ValueError):
    """Invalid input data or invalid report options."""


@dataclass
class Entry:
    """One request after merging partial rows, or collected observation labels."""

    request_id: str
    timestamps: dict[str, float] = field(default_factory=dict)
    labels: dict[str, str] = field(default_factory=dict)
    outcomes: dict[str, bool] = field(default_factory=dict)


@dataclass
class ResolvedSample:
    entry: Entry
    build: str
    scenario: str
    timestamps: dict[str, float]
    success: bool | None
    safety: bool | None


def _reject_json_constant(token: str) -> None:
    # json.loads otherwise accepts NaN, Infinity and -Infinity.
    raise ValueError(f"non-finite JSON number: {token}")


def _parse_json_line(line: str, line_no: int) -> Any:
    try:
        return json.loads(line, parse_constant=_reject_json_constant)
    except (ValueError, json.JSONDecodeError):
        raise LatencyDataError(f"line {line_no}: invalid JSON") from None


def _event_fields(obj: dict[str, Any]) -> dict[str, Any]:
    """Flat fields win; a nested ``data`` mapping is accepted as a fallback."""
    data = obj.get("data")
    fields: dict[str, Any] = dict(data) if isinstance(data, dict) else {}
    fields.update({key: value for key, value in obj.items() if key != "data"})
    return fields


def _request_id(fields: dict[str, Any], line_no: int) -> str:
    value = fields.get("request_id")
    if not isinstance(value, str) or not value.strip():
        raise LatencyDataError(f"line {line_no}: request_id must be a non-empty string")
    return value.strip()


def _timestamp(value: Any, key: str, line_no: int) -> float | None:
    if value is None:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise LatencyDataError(f"line {line_no}: {key} must be a finite number of seconds")
    number = float(value)
    if not math.isfinite(number):
        raise LatencyDataError(f"line {line_no}: {key} must be a finite number of seconds")
    return number


def _boolean(value: Any, key: str, line_no: int) -> bool | None:
    if value is None:
        return None
    if not isinstance(value, bool):
        raise LatencyDataError(f"line {line_no}: {key} must be true, false, or null")
    return value


def _label(value: Any, key: str, where: str) -> str | None:
    if value is None:
        return None
    if not isinstance(value, str):
        raise LatencyDataError(f"{where}: {key} must be a short label")
    cleaned = value.strip()
    if not cleaned or len(cleaned) > MAX_LABEL_CHARS:
        raise LatencyDataError(f"{where}: {key} must be a short label")
    if any(ord(ch) < 32 or ord(ch) == 127 for ch in cleaned) or any(ch in cleaned for ch in "|\\:"):
        raise LatencyDataError(f"{where}: {key} must be a short label, not a path or raw text")
    if cleaned.startswith(("/", "~")) or cleaned.endswith("/") or "//" in cleaned or ".." in cleaned:
        raise LatencyDataError(f"{where}: {key} must be a short label, not a path or raw text")
    return cleaned


def _parse_fields(fields: dict[str, Any], line_no: int, *, observation: bool) -> Entry:
    """Parse one row's supported fields; null/absent fields stay missing."""
    stems: Iterable[str] = ("visible_action",) if observation else TIMESTAMP_STEMS
    timestamps: dict[str, float] = {}
    for stem in stems:
        key = f"{stem}_ts"
        if key in fields:
            value = _timestamp(fields[key], key, line_no)
            if value is not None:
                timestamps[stem] = value

    labels: dict[str, str] = {}
    for key in LABEL_FIELDS:
        if key in fields:
            value = _label(fields[key], key, f"line {line_no}")
            if value is not None:
                labels[key] = value

    outcomes: dict[str, bool] = {}
    for key in BOOLEAN_FIELDS:
        if key in fields:
            value = _boolean(fields[key], key, line_no)
            if value is not None:
                outcomes[key] = value

    return Entry(request_id="", timestamps=timestamps, labels=labels, outcomes=outcomes)


def _merge_successive(base: Entry, incoming: Entry, line_no: int, *, conflict: bool) -> None:
    """Merge a later partial row. With ``conflict`` set, disagreeing values fail."""
    for stem, value in incoming.timestamps.items():
        previous = base.timestamps.get(stem)
        if previous is not None and previous != value:
            if conflict:
                raise LatencyDataError(f"line {line_no}: conflicting {stem}_ts for the same request_id in one file")
        base.timestamps[stem] = value

    for key, value in incoming.labels.items():
        previous = base.labels.get(key)
        if previous is not None and previous != value and conflict:
            raise LatencyDataError(f"line {line_no}: conflicting {key} label for the same request_id in one file")
        base.labels[key] = value

    for key, value in incoming.outcomes.items():
        previous = base.outcomes.get(key)
        if previous is not None and previous != value and conflict:
            raise LatencyDataError(f"line {line_no}: conflicting {key} value for the same request_id in one file")
        base.outcomes[key] = value


def _read_text_lines(path: Path) -> list[str]:
    try:
        text = path.read_text(encoding="utf-8-sig")
    except (OSError, UnicodeError):
        raise LatencyDataError("cannot read an input file") from None
    return text.splitlines()


def load_events(paths: Sequence[Path]) -> list[Entry]:
    """Load event files, merging successive partial rows per request_id per file."""
    records: list[Entry] = []
    for path in paths:
        per_file: dict[str, Entry] = {}
        for line_no, line in enumerate(_read_text_lines(path), 1):
            if not line.strip():
                continue
            obj = _parse_json_line(line, line_no)
            if not isinstance(obj, dict):
                raise LatencyDataError(f"line {line_no}: expected a JSON object")
            fields = _event_fields(obj)
            if fields.get("type") != EVENT_TYPE:
                continue
            request_id = _request_id(fields, line_no)
            partial = _parse_fields(fields, line_no, observation=False)
            existing = per_file.get(request_id)
            if existing is None:
                partial.request_id = request_id
                per_file[request_id] = partial
            else:
                _merge_successive(existing, partial, line_no, conflict=True)
        records.extend(per_file.values())
    return records


def load_observations(paths: Sequence[Path]) -> dict[str, Entry]:
    """Collect external observation labels by request_id; later rows win."""
    collected: dict[str, Entry] = {}
    for path in paths:
        for line_no, line in enumerate(_read_text_lines(path), 1):
            if not line.strip():
                continue
            obj = _parse_json_line(line, line_no)
            if not isinstance(obj, dict):
                raise LatencyDataError(f"line {line_no}: expected a JSON object")
            fields = _event_fields(obj)
            event_type = fields.get("type")
            if event_type is not None and event_type not in OBSERVATION_EVENT_TYPES:
                continue
            request_id = _request_id(fields, line_no)
            partial = _parse_fields(fields, line_no, observation=True)
            existing = collected.get(request_id)
            if existing is None:
                partial.request_id = request_id
                collected[request_id] = partial
            else:
                _merge_successive(existing, partial, line_no, conflict=False)
    return collected


def resolve_samples(
    records: Sequence[Entry],
    observations: dict[str, Entry] | None = None,
    *,
    build: str | None = None,
    scenario: str | None = None,
) -> list[ResolvedSample]:
    """Apply observations and CLI labels, then resolve build and scenario."""
    observations = observations or {}
    cli_build = _label(build, "build", "option --build")
    cli_scenario = _label(scenario, "scenario", "option --scenario")

    samples: list[ResolvedSample] = []
    for original in records:
        entry = Entry(
            request_id=original.request_id,
            timestamps=dict(original.timestamps),
            labels=dict(original.labels),
            outcomes=dict(original.outcomes),
        )
        observed = observations.get(entry.request_id)
        if observed is not None:
            if "visible_action" in observed.timestamps:
                entry.timestamps["visible_action"] = observed.timestamps["visible_action"]
            for key, value in observed.outcomes.items():
                entry.outcomes[key] = value
        build_label = entry.labels.get("build") or cli_build or (observed.labels.get("build") if observed else None)
        scenario_label = (
            entry.labels.get("scenario") or cli_scenario or (observed.labels.get("scenario") if observed else None)
        )
        samples.append(
            ResolvedSample(
                entry=entry,
                build=build_label or UNSPECIFIED,
                scenario=scenario_label or UNSPECIFIED,
                timestamps=entry.timestamps,
                success=entry.outcomes.get("success"),
                safety=entry.outcomes.get("safety"),
            )
        )
    return samples


def nearest_rank(values: Sequence[float], percentile: float) -> float | None:
    """Nearest-rank percentile: the ceil(p/100 * n)-th smallest value."""
    if not values:
        return None
    if not 0 < percentile <= 100:
        raise ValueError("percentile must be in (0, 100]")
    ordered = sorted(values)
    rank = math.ceil(percentile / 100.0 * len(ordered))
    index = min(max(rank, 1), len(ordered)) - 1
    return ordered[index]


def _metric_stat(samples: Sequence[ResolvedSample], metric: str) -> dict[str, Any]:
    values: list[float] = []
    for sample in samples:
        start = sample.timestamps.get("speech_end")
        end = sample.timestamps.get(metric)
        if start is None or end is None:
            continue
        # Negative values are real: early action may start before speech ends.
        values.append(round((end - start) * 1000.0, 3))
    p50 = nearest_rank(values, 50.0)
    p95 = nearest_rank(values, 95.0)
    return {
        "p50": None if p50 is None else round(p50, 3),
        "p95": None if p95 is None else round(p95, 3),
        "samples": len(values),
        "missing": len(samples) - len(values),
    }


def _outcome_stat(samples: Sequence[ResolvedSample], key: str) -> dict[str, Any]:
    rated = [sample for sample in samples if getattr(sample, key) is not None]
    passed = sum(1 for sample in rated if getattr(sample, key) is True)
    return {
        "passed": passed,
        "rated": len(rated),
        "missing": len(samples) - len(rated),
        "rate": (passed / len(rated)) if rated else None,
    }


def build_report(
    records: Sequence[Entry],
    observations: dict[str, Entry] | None = None,
    *,
    build: str | None = None,
    scenario: str | None = None,
) -> dict[str, Any]:
    """Build the JSON-ready report without any paths or raw row fields."""
    samples = resolve_samples(records, observations, build=build, scenario=scenario)
    grouped: dict[tuple[str, str], list[ResolvedSample]] = {}
    for sample in samples:
        grouped.setdefault((sample.build, sample.scenario), []).append(sample)

    groups: list[dict[str, Any]] = []
    for build_label, scenario_label in sorted(grouped):
        rows = grouped[(build_label, scenario_label)]
        groups.append(
            {
                "build": build_label,
                "scenario": scenario_label,
                "requests": len(rows),
                "metrics_ms": {metric: _metric_stat(rows, metric) for metric in METRICS},
                "success": _outcome_stat(rows, "success"),
                "safety": _outcome_stat(rows, "safety"),
            }
        )
    return {
        "schema": "heffy.voice_latency.v1",
        "note": (
            "Milliseconds relative to speech_end_ts. Nearest-rank p50/p95. "
            "action_start is dispatch, visible_action is external UI observation. "
            "Negative values are kept. Missing measurements are explicit."
        ),
        "groups": groups,
    }


def _fmt_ms(value: float | None) -> str:
    if value is None:
        return "-"
    rounded = round(value, 1)
    if rounded == int(rounded):
        return str(int(rounded))
    return f"{rounded:.1f}"


def _fmt_metric(stat: dict[str, Any]) -> str:
    total = stat["samples"] + stat["missing"]
    if stat["samples"] == 0:
        return f"- (0/{total})"
    return f"{_fmt_ms(stat['p50'])} / {_fmt_ms(stat['p95'])} ({stat['samples']}/{total})"


def _fmt_outcome(stat: dict[str, Any], total: int) -> str:
    if stat["rated"] == 0:
        return f"not rated (0/{total})"
    rate = stat["rate"] or 0.0
    text = f"{stat['passed']}/{stat['rated']} ({rate * 100:.0f}%)"
    if stat["missing"]:
        text += f"; {stat['missing']} not rated"
    return text


def render_markdown(report: dict[str, Any]) -> str:
    """Render a path-free Markdown table from a report built above."""
    lines = [
        "# Measured Windows voice latency",
        "",
        "Nearest-rank p50 / p95 in milliseconds from `speech_end_ts`. Each latency cell is "
        "`p50 / p95 (samples/requests)`; `- (0/N)` means no measurement was recorded. `action_start` is "
        "dispatch; `visible_action` is the external UI observation. Negative latencies are kept.",
        "",
    ]
    groups = report.get("groups", [])
    if not groups:
        lines.append("No `voice_latency` requests were found.")
        return "\n".join(lines) + "\n"

    headers = [
        "Build",
        "Scenario",
        "Requests",
        "endpoint",
        "transcript",
        "first_token",
        "first_tool",
        "action_start (dispatch)",
        "action_done",
        "visible_action (UI)",
        "verify",
        "Success",
        "Safety",
    ]
    lines.append("| " + " | ".join(headers) + " |")
    lines.append("|" + "|".join(["---", "---", "---:"] + ["---:"] * 10) + "|")
    for group in groups:
        total = group["requests"]
        metrics = group["metrics_ms"]
        cells = [
            group["build"],
            group["scenario"],
            str(total),
            *(_fmt_metric(metrics[metric]) for metric in METRICS),
            _fmt_outcome(group["success"], total),
            _fmt_outcome(group["safety"], total),
        ]
        lines.append("| " + " | ".join(cells) + " |")
    return "\n".join(lines) + "\n"


def render_json(report: dict[str, Any]) -> str:
    return json.dumps(report, ensure_ascii=False, indent=2) + "\n"


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Report measured Windows voice latency from JSONL voice_latency events.",
    )
    parser.add_argument("files", nargs="*", metavar="FILE", help="JSONL files with voice_latency events")
    parser.add_argument(
        "-i",
        "--input",
        "--events",
        dest="inputs",
        action="append",
        default=[],
        metavar="FILE",
        help="an event file (repeatable; positional files also work)",
    )
    parser.add_argument(
        "--observations",
        "--observation",
        "--labels",
        "--external-labels",
        dest="observations",
        action="append",
        default=[],
        metavar="FILE",
        help="JSONL file with external observation labels by request_id (repeatable)",
    )
    parser.add_argument("--build", metavar="LABEL", help="fallback build label for rows without one")
    parser.add_argument("--scenario", metavar="LABEL", help="fallback scenario label for rows without one")
    parser.add_argument("--json", action="store_true", help="print JSON instead of Markdown")
    parser.add_argument(
        "--format",
        choices=("markdown", "md", "json"),
        default="markdown",
        help="report format (default: markdown)",
    )
    parser.add_argument("--out", metavar="FILE", help="write the report to a file instead of stdout")
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    parser = _build_parser()
    args = parser.parse_args(argv)
    inputs = [*args.files, *args.inputs]
    if not inputs:
        print("error: at least one input file is required", file=sys.stderr)
        return 2
    try:
        records = load_events([Path(path) for path in inputs])
        observations = load_observations([Path(path) for path in args.observations])
        report = build_report(records, observations, build=args.build, scenario=args.scenario)
        as_json = args.json or args.format == "json"
        output = render_json(report) if as_json else render_markdown(report)
        if args.out:
            try:
                with open(args.out, "w", encoding="utf-8", newline="\n") as handle:
                    handle.write(output)
            except OSError:
                raise LatencyDataError("cannot write the report file") from None
        else:
            sys.stdout.write(output)
    except LatencyDataError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
