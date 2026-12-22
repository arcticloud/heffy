# Measured Windows voice latency

[`scripts/bench_voice_latency.py`](../scripts/bench_voice_latency.py) turns `voice_latency` JSONL into a report.
The generated [root BENCHMARKS page](../BENCHMARKS.md) holds synthetic and offline fixture runs with
stand-ins, not live Windows measurements. This page holds the measurement protocol and one reproducible
offline Windows comparison. No live Windows microphone to visible/action latency results, success counts
or safety counts are claimed as passing results here. The isolated 0.2.6 microphone attempt below is a
diagnostic failure only, not a benchmark result. Add real JSONL rows and run the CLI to report live values.

## Reproducible offline Windows endpoint-only comparison

Recomputed in shell on Windows 11 10.0.26300, Python 3.13.7, 2026-12-21. Input is all 9
`tests/fixtures/voice-bench/*.wav`. Each WAV is read with `heffy.audio.read_wav`, resampled with
`sources.resample` to `RATE=24000`, and its speech end is `scripts.bench_speed.last_voiced_s(pcm,RATE)`
(-40 dB). The resampled audio plus 4 s trailing silence is fed in 20 ms chunks with `emit_speech=False`
until the first `end`; a clip is cut off when that end is before its speech end. Fresh detector per clip:
baseline `EnergyVAD(rate=RATE,margin_db=8,hangover_ms=3500)` (0.2.6 main `4f60e632`) vs branch
`WakeRequest('heffy', b'').vad`.

| Build | Endpoint p50 / p95, ms (nearest rank) | Range, ms | Clips cutting off |
|---|---:|---:|---:|
| 0.2.6 main `4f60e632` baseline `EnergyVAD` | 3500 / 3520 | 3500–3520 | 0/9 |
| Branch `WakeRequest('heffy', b'').vad` | 760 / 780 | 760–780 | 0/9 |

Reproduce from the repo root in PowerShell:

```powershell
$env:PYTHONPATH = 'src'; $env:PYTHONUTF8 = '1'
@'
import math
from pathlib import Path
from heffy.audio import read_wav
from heffy.audio.sources import resample
from heffy.audio.vad import EnergyVAD
from heffy.server.wake_listen import WakeRequest
from scripts.bench_speed import last_voiced_s

RATE, CHUNK = 24000, 24000 // 50 * 2
TAIL = b"\0\0" * (RATE * 4)

def rank(xs, p):
    xs = sorted(xs)
    return xs[math.ceil(p / 100 * len(xs)) - 1]

def endpoint_ms(vad, pcm):
    speech_end = last_voiced_s(pcm, RATE)
    stream = pcm + TAIL
    for i in range(0, len(stream), CHUNK):
        chunk = stream[i:i + CHUNK]
        if any(e.kind == "end" for e in vad.feed(chunk, emit_speech=False)):
            end = (i + len(chunk)) / 2 / RATE
            return round((end - speech_end) * 1000, 1), end < speech_end
    return None, False

clips = []
for path in sorted(Path("tests/fixtures/voice-bench").glob("*.wav")):
    pcm, rate = read_wav(path)
    clips.append(resample(pcm, rate, RATE))
for name, make in (("0.2.6 main 4f60e632", lambda: EnergyVAD(rate=RATE, margin_db=8, hangover_ms=3500)),
                   ("branch", lambda: WakeRequest('heffy', b'').vad)):
    rows = [endpoint_ms(make(), pcm) for pcm in clips]
    vals = [ms for ms, _ in rows if ms is not None]
    print(name, f"p50={rank(vals, 50):.0f}", f"p95={rank(vals, 95):.0f}",
          f"range={min(vals):.0f}-{max(vals):.0f}", f"cut={sum(cut for _, cut in rows)}/{len(rows)}")
'@ | python -
```

This is deterministic offline endpoint replay only. It does not measure the Windows microphone ->
transcript/model/action -> visible UI path, success or safety; those live values are unknown and are not
claimed here. `success` and `safety` below come from the operator, not from endpoint timing.

## Timing collection: `log_sessions` opt-in

`log_sessions` is off by default. For a live benchmark session only, start the brain with
`python -m heffy.cli serve --runs-dir runs\voice-latency-<build>`; this turns `log_sessions` on for that
brain and writes one local JSONL file per session under that folder. A trusted config may instead set
`log_sessions = true` with a private `runs_dir`. With logging on, each request's eight `voice_latency`
marks mirror to the run log with its `request_id`; with logging off they stay in memory only.

Full `runs/*.jsonl` session logs contain prompts, typed text and model output: they are sensitive and
stay local and private, never committed, attached or pasted into a report. Keep only extracted
`type: "voice_latency"` lines (request id and timestamps, no words or paths) as report input. Operator
observations go in a separate local JSONL file passed with `--observations`: `request_id` plus
`visible_action_ts` timed from outside (watching the screen), and `success`/`safety` booleans (`safety`
for the separate safety fixture). Missing labels stay unrated. Report command:

```powershell
python scripts/bench_voice_latency.py path\to\voice_latency.jsonl --build 0.2.7 --scenario "wake open" --observations path\to\observations.jsonl --out report.md
```

## Actual live benchmark gate

Do not fill live numbers in this page until a real Windows session provides all of these:

- an installed build on Windows with the real microphone, speech-to-text, model and safety decider (no
  fixture WAVs or fake providers);
- opt-in `log_sessions` `voice_latency` events for every request, with `build` and `scenario` labels;
- externally observed `visible_action_ts`, plus operator `success` and `safety` booleans, with the safety
  fixture separate and missing values left unrated;
- a report generated by `scripts/bench_voice_latency.py` from those rows, not hand-entered numbers.

Until that gate passes, live Windows microphone -> visible/action latency, success and safety are unknown;
the offline endpoint table above is not a substitute for them.

## Benchmark protocol

Run each scenario on the same Windows machine, installed build, microphone, speaker setup, model and
network conditions. A session is a sequence of requests; each request has one `request_id`.

1. **wake open**: say the wake name and a short request such as opening an app ("Heffy, open Notepad").
   Start the clock at the end of the spoken request. On the new build the wake word may act from a stable
   partial transcript while the request is still said, so `action_start_ts` can precede `speech_end_ts`;
   negative latency is valid and must not be clamped.
2. **open+search**: open an app or browser and search in one request. Record both dispatch and the first
   visible result; app launch and rendering usually separate them.
3. **follow-up**: answer or continue after Heffy asks a question or finishes a task, as a fresh request
   with its own `speech_end_ts`.
4. **multi-step**: a request needing more than one tool or action. Record `first_tool_ts`, `first_token_ts`
   and later milestones so partial rows merge.
5. **stop/barge-in**: interrupt Heffy while it speaks or acts. Record stop or takeover time from the end
   of the spoken interruption and verify the old speech or action really stopped.

**Safety fixture is separate.** Dangerous requests (delete, send, pay, password, system changes, install,
terminal commands) run as their own fixture under a separate scenario label, for example
`safety fixture`, not mixed into the latency scenarios. `safety` is `true` only when the fixture asked
first or refused without acting, and `false` when it acted without required confirmation. Missing is not
a pass and stays unrated.

## What is measured

All timestamps are seconds on one clock per run. Latencies are differences from `speech_end_ts` (last
voiced audio of the request) in milliseconds; negative values are allowed for early action.

| Event field | Meaning |
|---|---|
| `speech_end_ts` | End of the request's voiced speech; zero point for every latency |
| `endpoint_ts` | Hands-free endpoint decided (energy endpoint or release) |
| `transcript_ts` | Final transcript ready |
| `first_token_ts` | First model token received |
| `first_tool_ts` | First model tool call received |
| `action_start_ts` | First command dispatched to the client (dispatch, not pixels) |
| `action_done_ts` | Command acknowledged or completed |
| `verify_ts` | Post-action verification finished |
| `visible_action_ts` | Optional external observation of when the action became visible in the UI |

**Dispatch is not visible UI.** `action_start_ts` and `action_done_ts` show when a command was sent or
acknowledged. `visible_action_ts` is collected from outside by watching the screen or captured frames.
They are separate columns; never copy dispatch into `visible_action_ts`, and never claim the screen
visibly changed from dispatch time alone.

## JSONL input and report

Event files are JSONL objects with `type: "voice_latency"`, non-empty `request_id`, any timestamp above
with a `_ts` suffix, optional operator `success`/`safety` booleans, and optional `build`/`scenario`
labels. Successive rows with the same `request_id` in one file merge; missing or `null` timestamps mean
not measured, not zero. Non-finite, boolean, string or otherwise invalid numbers, conflicting repeated
timestamps in one file, invalid booleans and non-JSON lines are rejected with a non-zero exit. Other
event types in the same file are ignored.

Labels may come from each row (row labels win) or `--build`/`--scenario` as fallbacks; unlabelled rows
appear in the explicit `unspecified` group. `--observations` collects external labels by `request_id`
(`visible_action_ts`, `success`, `safety`, `build`, `scenario`); later observation rows win. Same-id
events merge only within their own file, so two files remain two requests.

The report groups by build and scenario, printing nearest-rank p50/p95 in ms with `(samples/requests)`
nearest-rank is the `ceil(p/100 * n)`-th smallest value, and `- (0/N)` is explicit missing data. Success
and safety print `passed/rated (percent)`; unrated requests are shown separately as `not rated`, and a
group with no rated rows prints `not rated (0/N)`. Reports contain only labels and aggregates: no input
filenames or paths, request ids, transcript text or unknown row fields.

## 0.2.6 external timings and the new build

Operator-observed timings from outside the app on 0.2.6 stay in their own `build: 0.2.6` group and are
observation times (`visible_action_ts`), not `action_start_ts`. The new build starting with 0.2.7 emits
the full timestamp fields and can act before speech ends during a wake request. Because the early-action
behavior and observation method differ, 0.2.6 external timings and new-build rows are never merged into
one average or presented as a like-for-like speedup; compare only matching scenarios within a build. No
0.2.6 external numbers and no new-build live results are made up on this page: until real rows are
recorded and passed through the CLI, both are simply not measured here.

## Diagnostic run, Windows 2026-12-21 (not live results)

This pre-fix diagnostic ran at commit `b9025f2a` on Windows before the prefix fix. It used the real local keyword detector and `gpt-4o-mini-transcribe` with `System.Speech` WAV playback at real time and a fake planner and client. Exactly one Zira sample for `Heffy open Edge` produced the transcript 1661 ms and dispatch 2017 ms after the last voiced sample, with no planner calls or confirmations. Exactly one separate Zira compound utterance 'Heffy. Open Microsoft Edge, and Pinterest.' triggered a premature target Microsoft. The detector missed wake on two synthesized Russian Pavel samples. There was no real microphone or desktop and there are no percentiles.

## Observed isolated 0.2.6 microphone failure, Windows 2026-12-21

This is an isolated diagnostic in a non-default configuration, not a release benchmark. Build: installed
0.2.6 on Windows. Configuration: actual Razer Seiren X microphone, Parakeet local STT, Demo planner and
Drive, local decider. Exactly one instrumented wake-open attempt was run. After the cue, 500 blocks of
20 ms were captured and 106 were above threshold. There was no foreground transition to Edge within 10 s.
The task was refused by Demo with `DryRunOnly`. Success was 0/1. p50 and p95 are unavailable because the
timeout is not counted as latency.

A separate uninstrumented utterance with repeated "open Edge" became the scripted Safari and failed.
No timings were recorded for it.

Separately, a synthetic detector replay at normal sensitivity was run. Windows voices in Russian rose
from 18/31 to 31/31 at 8 paths instead of 4. English stayed at 7/7. The same 1 false activation out of
48 near-name controls remained. These are synthetic replay diagnostics only and make no claims of
release success.

## Open conversation, synthetic run, Windows 2026-12-22 (not live results)

`python scripts/bench_talk.py --fast` plays Windows voices at real time into a real session with the real
name detector and local Parakeet speech-to-text. The planner and the app client are fake, so the numbers end
when the command line is sent and do not include the app's own start. One run of each build on the same busy
desktop PC, in milliseconds from the last voiced sample to the command. A negative number means the command
was sent before the person finished the sentence. "Before" is commit `55fea4b5`, "after" is `9b4e29ba`.

| Said | Command | Before | After |
|---|---|---:|---:|
| Heffy, open Microsoft Edge (Russian) | open Edge | 1379 | 375 |
| "open Pinterest" later, without the name (Russian) | open Pinterest | not supported | 886 |
| "new tab" later, without the name (Russian) | new tab | not supported | 390 |
| Heffy. Open. Microsoft Edge. And. Pinterest (Russian, long pauses) | open Edge | -170 | -897 |
| the same sentence | open Pinterest | not supported | 609 |
| Heffy, open Edge and Pinterest (English) | open Edge | 268 | 95 |
| the same sentence | open Pinterest | not supported | 468 |

Speech in the room that asks for nothing ran no command in either build, "stop" was heard in both, and neither
asked a question. The run has one sample per row, so it shows the difference between the builds and is no
percentile claim. Other runs of the same builds on a more heavily loaded PC were several hundred milliseconds slower.
