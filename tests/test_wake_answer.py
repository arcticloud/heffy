"""B2: a spoken yes or no for a confirmation.

Heffy asks by voice and in the panel. A spoken answer counts only for a
question the brain allowed (`voice: true`), only after the client says it is
ready and the real output level is silent, only within a few seconds after
the question, and never for the most dangerous confirmations (send, delete,
pay, password), which stay click-only.
"""

import asyncio
import json
from types import SimpleNamespace

import pytest

from heffy.commands import parse_line
from heffy.safety.gate import Verdict
from heffy.server import session as session_mod
from heffy.server import wake_listen
from heffy.server.dispatch import WireGate
from heffy.server.wake_listen import SOUNDS, voice_answer
from test_wake import QUIET, SPEECH, mic, new_session, settle


def answers(text, want):
    assert voice_answer(text) == want


@pytest.mark.parametrize(
    ("text", "want"),
    [
        ("да", "yes"),
        ("Да!", "yes"),
        ("давай", "yes"),
        ("Давай, открой.", "yes"),
        ("yes", "yes"),
        ("Yes, open it", "yes"),
        ("нет", "no"),
        ("Нет.", "no"),
        ("отмена", "no"),
        ("Отмена!", "no"),
        ("no", "no"),
        ("maybe", None),
        ("", None),
        ("yes no", None),
    ],
)
def test_short_spoken_answers_in_russian_and_english(text, want):
    answers(text, want)


def confirm_voices(events):
    return [e["data"] for e in events if e["type"] == "confirm.voice"]


def done(events):
    return [e["data"] for e in events if e["type"] == "confirm.done"]


def asks(events):
    return [e["data"] for e in events if e["type"] == "confirm.request"]


async def start_wake(s):
    await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
    await settle()
    assert s.wake is not None


async def say(ws, s, *data, cover=(0.0, 1.0)):
    d = dict(data[0])
    assert d["sound"] in SOUNDS
    if cover is not None:
        d.setdefault("sound_from", cover[0])
        d.setdefault("sound_to", cover[1])
    env = {"type": "confirm.voice", "data": d}
    await s.receive(json.dumps(env))
    await settle()


def stub_stt(monkeypatch, heard):
    seen = []

    async def transcribe(pcm, rate):
        seen.append((len(pcm), rate))
        return heard

    monkeypatch.setattr(session_mod, "make_stt", lambda *_: SimpleNamespace(transcribe=transcribe))
    return seen


async def answer_audio(s, chunks=None, ts=0.5):
    # enough speech to open the VAD and enough silence for its 700 ms hangover
    for payload in chunks if chunks is not None else [SPEECH] * 10 + [QUIET] * 45:
        await s.receive(mic(payload, ts))
    await settle()


def test_a_spoken_yes_answers_an_allowed_question_and_closes_the_panel(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)
        await start_wake(s)
        stub_stt(monkeypatch, "да")
        started = []

        async def start(text, **kw):
            started.append((text, kw))

        monkeypatch.setattr(s, "start", start)
        task = asyncio.create_task(s.wake_ask("open the browser", "playing"))
        await settle()
        (q,) = asks(ws.events)
        assert q["wake"] is True and q["voice"] is True
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"})
        await answer_audio(s)
        await asyncio.wait_for(task, 2)
        assert started == [("open the browser", {"origin": "wake"})]
        assert done(ws.events) == [{"confirm_id": q["confirm_id"], "approved": True}]
        assert not any(e["type"] == "confirm.reply" for e in ws.events)

    asyncio.run(run())


def test_a_spoken_no_drops_it_and_a_wrong_word_is_not_an_answer(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)
        await start_wake(s)
        stub_stt(monkeypatch, "нет")
        started = []

        async def start(text, **kw):
            started.append((text, kw))

        monkeypatch.setattr(s, "start", start)
        task = asyncio.create_task(s.wake_ask("open the browser", "playing"))
        await settle()
        (q,) = asks(ws.events)
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"})
        # A word that is neither yes nor no keeps the window open.
        stub_stt(monkeypatch, "может быть")
        await answer_audio(s)
        await asyncio.sleep(0.05)
        assert not done(ws.events) and not started
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"})
        stub_stt(monkeypatch, "отмена")
        await answer_audio(s)
        await asyncio.wait_for(task, 2)
        assert started == []
        assert done(ws.events) == [{"confirm_id": q["confirm_id"], "approved": False}]

    asyncio.run(run())


def test_a_spoken_answer_needs_ready_and_a_silent_real_output_level(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)
        await start_wake(s)
        stub_stt(monkeypatch, "да")
        started = []

        async def start(text, **kw):
            started.append((text, kw))

        monkeypatch.setattr(s, "start", start)
        task = asyncio.create_task(s.wake_ask("open the browser", "playing"))
        await settle()
        (q,) = asks(ws.events)
        # Before confirm.voice ready: audio is the wake stream, not an answer.
        await answer_audio(s)
        assert not done(ws.events) and not started
        # Ready, but speakers are playing: the answer is ignored.
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "playing"})
        await answer_audio(s)
        await asyncio.sleep(0.05)
        assert not done(ws.events) and not started
        # Sound starts halfway through the answer: that one is ignored too.
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"})
        await answer_audio(s, [SPEECH] * 10)
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "playing"})
        await answer_audio(s, [QUIET] * 45)
        assert not done(ws.events) and not started
        # Silent again: now the spoken yes counts.
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"})
        await answer_audio(s)
        await asyncio.wait_for(task, 2)
        assert started == [("open the browser", {"origin": "wake"})]
        assert done(ws.events) == [{"confirm_id": q["confirm_id"], "approved": True}]

    asyncio.run(run())


def test_a_spoken_answer_counts_only_within_a_few_seconds_after_the_question(monkeypatch):
    monkeypatch.setattr(wake_listen, "WAKE_ANSWER_S", 0.12)

    async def run():
        s, ws = await new_session(monkeypatch)
        await start_wake(s)
        stub_stt(monkeypatch, "да")
        started = []

        async def start(text, **kw):
            started.append((text, kw))

        monkeypatch.setattr(s, "start", start)
        task = asyncio.create_task(s.wake_ask("open the browser", "playing"))
        await settle()
        (q,) = asks(ws.events)
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"})
        await asyncio.sleep(0.15)
        await answer_audio(s)
        await asyncio.sleep(0.05)
        assert not done(ws.events) and not started
        # The panel still answers a click after the spoken window ended.
        assert not task.done()
        await s.receive(
            json.dumps({"type": "confirm.reply", "data": {"confirm_id": q["confirm_id"], "approved": True}})
        )
        await asyncio.wait_for(task, 2)
        assert started == [("open the browser", {"origin": "wake"})]
        assert not done(ws.events)

    asyncio.run(run())


@pytest.mark.parametrize("text", ["open the browser", "open Notepad"])
def test_an_ordinary_question_allows_a_spoken_answer(monkeypatch, text):
    async def run():
        s, ws = await new_session(monkeypatch)
        task = asyncio.create_task(s.wake_ask(text, "playing"))
        await settle()
        (q,) = asks(ws.events)
        assert q["voice"] is True
        await s.receive(
            json.dumps({"type": "confirm.reply", "data": {"confirm_id": q["confirm_id"], "approved": False}})
        )
        await asyncio.wait_for(task, 2)

    asyncio.run(run())


def test_a_command_confirmation_is_voice_only_for_an_explicit_safe_question(monkeypatch):
    async def asked(raw, verdict):
        s, ws = await new_session(monkeypatch)
        s.cmd_id = "c1"
        got = []

        async def ask(key, kind, timeout, **data):
            got.append(data)
            return False

        monkeypatch.setattr(s, "request", ask)
        gate = WireGate(s, None)
        await gate.ask(parse_line(raw), verdict)
        (data,) = got
        return data

    async def run():
        # 0.2.5: a spoken yes may answer a question about a step, whatever its
        # score or rule (deleting, sending, paying, a terminal Return): the step
        # asks only when it is dangerous, and the person's own voice is enough.
        for raw, verdict in [
            ("click 10 10", Verdict("confirm", "risk 0.9 >= 0.6", 0.9)),
            ("click 10 10", Verdict("confirm", "risk 0.9 >= 0.6")),
            ("press cmd+delete", Verdict("confirm", "deletes: cmd+delete")),
            ("press return", Verdict("confirm", "sends: return")),
            ("press return", Verdict("confirm", "runs: x", risk=0.9, runs="runs: x")),
            ("click 10 10", Verdict("confirm", "ordinary step", risk=0.2)),
        ]:
            d = await asked(raw, verdict)
            assert d["voice"] is True, (raw, verdict, d)
        # Typing into a password field stays a physical click.
        d = await asked("click 10 10", Verdict("confirm", "ordinary step", risk=0.9, secret=True))
        assert d["voice"] is False
        # A question with whole text for reading (detail) is click-only.
        long_text = "word " * 160
        d = await asked(f'type "{long_text}"', Verdict("confirm", "ordinary step", risk=0.2))
        assert "detail" in d and d["voice"] is False

    asyncio.run(run())


def test_a_heard_question_with_detail_is_click_only(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)
        await start_wake(s)
        stub_stt(monkeypatch, "да")
        started = []

        async def start(text, **kw):
            started.append((text, kw))

        monkeypatch.setattr(s, "start", start)
        long_text = "describe " + "the blue button " * 40 + "and the last line"
        task = asyncio.create_task(s.wake_ask(long_text, "playing"))
        await settle()
        (q,) = asks(ws.events)
        assert q["detail"] == long_text
        assert q["voice"] is False, "a question with whole text needs a click"
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"})
        await answer_audio(s)
        await asyncio.sleep(0.05)
        assert not done(ws.events) and not started
        await s.receive(
            json.dumps({"type": "confirm.reply", "data": {"confirm_id": q["confirm_id"], "approved": True}})
        )
        await asyncio.wait_for(task, 2)
        assert started == [(long_text, {"origin": "wake"})]

    asyncio.run(run())


@pytest.mark.parametrize("lost", ["playing", "unknown"])
def test_sound_lost_while_transcribing_taints_that_answer_attempt(monkeypatch, lost):
    async def run():
        s, ws = await new_session(monkeypatch)
        await start_wake(s)
        gate_stt = asyncio.Event()
        calls = []

        async def transcribe(pcm, rate):
            calls.append(len(pcm))
            await gate_stt.wait()
            return "да"

        monkeypatch.setattr(session_mod, "make_stt", lambda *_: SimpleNamespace(transcribe=transcribe))
        started = []

        async def start(text, **kw):
            started.append((text, kw))

        monkeypatch.setattr(s, "start", start)
        task = asyncio.create_task(s.wake_ask("open the browser", "playing"))
        await settle()
        (q,) = asks(ws.events)
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"})
        await answer_audio(s)
        await settle()
        assert s._voice_confirm is not None and s._voice_confirm.phase == "answering"
        assert len(calls) == 1
        # Silence is lost while the answer audio is being transcribed, then
        # restored before STT finishes: the old audio must still be dropped.
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": lost})
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"})
        gate_stt.set()
        await asyncio.sleep(0.05)
        assert not done(ws.events) and not started, "the tainted attempt must not approve"
        # A fresh silent report and a fresh silent answer start a new attempt
        # and count.
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"})
        await answer_audio(s)
        await asyncio.wait_for(task, 2)
        assert started == [("open the browser", {"origin": "wake"})]
        assert done(ws.events) == [{"confirm_id": q["confirm_id"], "approved": True}]
        assert len(calls) == 2

    asyncio.run(run())


def test_a_stale_silent_before_the_answer_audio_does_not_approve_it(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)
        await start_wake(s)
        stub_stt(monkeypatch, "да")
        started = []

        async def start(text, **kw):
            started.append((text, kw))

        monkeypatch.setattr(s, "start", start)
        task = asyncio.create_task(s.wake_ask("open the browser", "playing"))
        await settle()
        (q,) = asks(ws.events)
        # Silent was measured only up to 0.8, before the answer audio at 1.0.
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"}, cover=(0.0, 0.8))
        await answer_audio(s, ts=1.0)
        await asyncio.sleep(0.05)
        assert not done(ws.events) and not started, "a stale silent must not approve the answer"
        # A fresh report covering the answer audio confirms silence and lets
        # the yes through.
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"}, cover=(0.0, 1.2))
        await asyncio.wait_for(task, 2)
        assert started == [("open the browser", {"origin": "wake"})]
        assert done(ws.events) == [{"confirm_id": q["confirm_id"], "approved": True}]

    asyncio.run(run())


def test_a_yes_without_silence_coverage_times_out_and_stays_click_only(monkeypatch):
    monkeypatch.setattr(wake_listen, "VOICE_COVER_WAIT_S", 0.15)

    async def run():
        s, ws = await new_session(monkeypatch)
        await start_wake(s)
        stub_stt(monkeypatch, "да")
        started = []

        async def start(text, **kw):
            started.append((text, kw))

        monkeypatch.setattr(s, "start", start)
        task = asyncio.create_task(s.wake_ask("open the browser", "playing"))
        await settle()
        (q,) = asks(ws.events)
        # An older client sends no sound_from/sound_to: ready/silent alone is
        # not enough, so the spoken yes is dropped after the wait.
        await s.receive(
            json.dumps(
                {
                    "type": "confirm.voice",
                    "data": {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"},
                }
            )
        )
        await answer_audio(s, ts=1.0)
        await asyncio.sleep(0.25)
        assert not done(ws.events) and not started, "no coverage means no spoken approval"
        # The panel still answers a click.
        await s.receive(
            json.dumps({"type": "confirm.reply", "data": {"confirm_id": q["confirm_id"], "approved": True}})
        )
        await asyncio.wait_for(task, 2)
        assert started == [("open the browser", {"origin": "wake"})]
        assert not done(ws.events)

    asyncio.run(run())


def test_sound_playing_while_waiting_for_coverage_taints_the_yes(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)
        await start_wake(s)
        stub_stt(monkeypatch, "да")
        started = []

        async def start(text, **kw):
            started.append((text, kw))

        monkeypatch.setattr(s, "start", start)
        task = asyncio.create_task(s.wake_ask("open the browser", "playing"))
        await settle()
        (q,) = asks(ws.events)
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"}, cover=(0.0, 0.8))
        await answer_audio(s, ts=1.0)
        await asyncio.sleep(0.05)
        assert not done(ws.events) and not started
        # While waiting for coverage, the next report says this computer was
        # playing sound over the answer audio: the attempt is lost, even if a
        # later silent report covers it.
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "playing"}, cover=(0.0, 1.1))
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"}, cover=(0.0, 1.2))
        await asyncio.sleep(0.05)
        assert not done(ws.events) and not started
        # A click still works.
        await s.receive(
            json.dumps({"type": "confirm.reply", "data": {"confirm_id": q["confirm_id"], "approved": False}})
        )
        await asyncio.wait_for(task, 2)
        assert started == []

    asyncio.run(run())


def test_answer_audio_coverage_must_include_the_whole_captured_chunk(monkeypatch):
    monkeypatch.setattr(wake_listen, "VOICE_COVER_WAIT_S", 0.15)

    async def run():
        s, ws = await new_session(monkeypatch)
        await start_wake(s)
        stub_stt(monkeypatch, "да")
        started = []

        async def start(text, **kw):
            started.append((text, kw))

        monkeypatch.setattr(s, "start", start)
        task = asyncio.create_task(s.wake_ask("open the browser", "playing"))
        await settle()
        (q,) = asks(ws.events)
        # Media ts is the capture time of the chunk's first sample; the last
        # sample ends 8000 bytes / 2 / 24000 = 0.1667 s later. A report ending
        # at the first sample's timestamp therefore does not cover the audio.
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"}, cover=(0.0, 1.0))
        await answer_audio(s, ts=1.0)
        await asyncio.sleep(0.03)
        assert not done(ws.events) and not started, "coverage ending at the first sample is not enough"
        # A fresh report covering the end of the last sample lets it through.
        await say(ws, s, {"confirm_id": q["confirm_id"], "ready": True, "sound": "silent"}, cover=(0.0, 1.17))
        await asyncio.wait_for(task, 2)
        assert started == [("open the browser", {"origin": "wake"})]
        assert done(ws.events) == [{"confirm_id": q["confirm_id"], "approved": True}]

    asyncio.run(run())


def test_confirm_voice_fields_are_validated(monkeypatch):
    async def run():
        s, _ = await new_session(monkeypatch)
        for bad in (
            {"confirm_id": "x", "ready": True},
            {"confirm_id": "x", "ready": "yes", "sound": "silent"},
            {"confirm_id": "x", "ready": True, "sound": "loud"},
            {"confirm_id": 7, "ready": True, "sound": "silent"},
            {"confirm_id": "x", "ready": True, "sound": "silent", "extra": 1},
            {"confirm_id": "x", "ready": True, "sound": "silent", "sound_from": 1.0},
            {"confirm_id": "x", "ready": True, "sound": "silent", "sound_from": 2.0, "sound_to": 1.0},
            {"confirm_id": "x", "ready": True, "sound": "silent", "sound_from": 0.0, "sound_to": 1.0, "extra": 1},
            {"confirm_id": "x", "ready": True, "sound": "silent", "sound_from": True, "sound_to": 1.0},
            {"confirm_id": "x", "ready": True, "sound": "silent", "sound_from": 0.0, "sound_to": float("inf")},
        ):
            with pytest.raises(ValueError):
                await s.receive(json.dumps({"type": "confirm.voice", "data": bad}))
        # An unknown confirm_id is ignored, not an error.
        await s.receive(
            json.dumps({"type": "confirm.voice", "data": {"confirm_id": "missing", "ready": True, "sound": "silent"}})
        )

    asyncio.run(run())
