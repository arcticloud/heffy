"""S17: a request heard after the wake word is not a request the person made
with a key. It carries origin "wake" to the planner, the gate and History;
it starts at once, whether or not this computer was playing sound, unless the
request itself names something dangerous (then it is shown as "Heard: ..."
and only a real "yes" starts it); it never takes the instant path and always
runs with confirmations on. "Heffy, stop" always stops, and says so.

No microphone, no model, no OS input: a scripted detector, scripted
speech-to-text and a recording socket (test_wake.py), or the real server
over a local socket with a fake planner.
"""

import asyncio
import json
from types import SimpleNamespace

import pytest

from heffy.safety.gate import SafetyGate, Verdict
from heffy.commands import parse_line
from heffy.server import session as session_mod
from heffy.server import wake_listen
from heffy.server.session import history_hint
from test_wake import END, QUIET, SPEECH, ScriptedDetector, mic, new_session, settle
from test_server import ack, client, until
from test_background_recovery import planner
from brain_host import as_brain_host


def say_after_name(monkeypatch, said, sound, *, answer=None, recorded=None, planned=None, capabilities=None):
    """The name, a request, then the client's wake.sound (None: an older
    client that sends none). `answer`: the confirm.reply to a question.
    `planned`: a list; the real start runs and each planner turn appends
    (request, gate origin) to it instead of calling a model.
    Returns (events, started [(text, kwargs)], stops)."""
    started, stops = [], []
    monkeypatch.setattr(wake_listen, "WAKE_SOUND_WAIT_S", 0.2)
    monkeypatch.setattr(wake_listen, "WAKE_ASK_S", 0.3)

    async def transcribe(pcm, rate):
        return said

    async def run():
        s, ws = await new_session(monkeypatch, **({"capabilities": capabilities} if capabilities else {}))
        if capabilities:
            s.mode = "dry-run"
        monkeypatch.setattr(session_mod, "make_stt", lambda *_: SimpleNamespace(transcribe=transcribe))

        async def start(text, **kw):
            started.append((text, kw))

        async def stop(notify=True):
            stops.append(notify)

        if planned is None:
            monkeypatch.setattr(s, "start", start)
        else:

            async def plan(b, task, routine=None):
                planned.append((b.gate.request, b.gate.origin))

            def no_instant(*_a, **_k):
                raise AssertionError("a wake request took the instant path")

            monkeypatch.setattr(s, "plan", plan)
            monkeypatch.setattr(s, "start_instant", no_instant)
        monkeypatch.setattr(s, "stop", stop)
        await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
        await s.receive(mic(ScriptedDetector.NAME))
        for c in [SPEECH] * 20 + [QUIET] * END:
            await s.receive(mic(c))
        await settle()
        if sound is not None:
            await s.receive(json.dumps({"type": "wake.sound", "data": {"sound": sound}}))
        if s.transcription:
            await s.transcription
        await settle()
        if answer is not None:
            asks = [e["data"] for e in ws.events if e["type"] == "confirm.request"]
            assert asks, "no question was asked"
            await s.receive(
                json.dumps(
                    {"type": "confirm.reply", "data": {"confirm_id": asks[-1]["confirm_id"], "approved": answer}}
                )
            )
        if s.wake_question is not None:
            await asyncio.wait_for(s.wake_question, 2)
        if planned is not None and s.job is not None:
            await asyncio.wait_for(s.job, 2)
        await settle()
        if recorded is not None:
            recorded.append(s)
        return ws.events

    events = asyncio.run(run())
    return events, started, stops


def asked(events):
    return [e["data"] for e in events if e["type"] == "confirm.request"]


def test_long_heard_question_keeps_the_end_and_the_full_text(monkeypatch):
    request = "delete " + "the blue button " * 40 + "and the last line"
    events, started, _ = say_after_name(monkeypatch, request, "playing", answer=False)
    (question,) = asked(events)
    assert not started
    assert question["summary"].endswith("and the last line")
    assert question["detail"] == request
    assert question["voice"] is False, "a question with whole text for reading needs a click"


def test_wake_recording_is_separate_from_the_talk_key(monkeypatch):
    async def run():
        s, _ = await new_session(monkeypatch)
        await s.wake_start({"words": ["Heffy"]})
        await s.receive(mic(ScriptedDetector.NAME))
        await s.receive(mic(SPEECH))
        assert s.wake_request.heard == len(SPEECH)
        assert not s.audio and s.transcription is None
        await s.wake_stop()
        await s.receive(mic(QUIET))
        assert bytes(s.audio) == QUIET

    asyncio.run(run())


def test_only_one_stream_can_own_the_microphone(monkeypatch):
    async def run():
        s, ws = await new_session(monkeypatch)
        s.live = object()
        await s.wake_start({"words": ["Heffy"]})
        assert s.wake is None and not s.wake_asked
        assert ws.kinds()[-1][0] == "wake.state" and ws.kinds()[-1][1]["on"] is False
        s.live = None
        await s.wake_start({"words": ["Heffy"]})
        with pytest.raises(session_mod.LiveStartError):
            await s.live_start(provider="fake")
        assert s.live is None and s.wake is not None
        ((kind, state),) = ws.kinds("live.")
        assert kind == "live.state" and state["on"] is False

    asyncio.run(run())


def test_sound_belongs_to_one_pending_transcription(monkeypatch):
    async def run():
        s, _ = await new_session(monkeypatch)
        await s.wake_start({"words": ["Heffy"]})
        wait = asyncio.Event()

        async def transcribe(*args, **kwargs):
            await wait.wait()
            return ""

        monkeypatch.setattr(session_mod, "make_stt", lambda *_: SimpleNamespace(transcribe=transcribe))
        await s.receive(mic(ScriptedDetector.NAME))
        for chunk in [SPEECH] * 20 + [QUIET] * END:
            await s.receive(mic(chunk))
        s.wake_sound_reported({"sound": "playing"})
        await s.receive(mic(ScriptedDetector.NAME))
        s.wake_sound_reported({"sound": "silent"})
        assert await s.wake_sound_report() == "playing"
        wait.set()
        await s.transcription

    asyncio.run(run())


def test_silent_starts_hands_free_with_origin_wake(monkeypatch):
    events, started, stops = say_after_name(monkeypatch, "Heffy, open the browser.", "silent")
    assert started == [("open the browser.", {"origin": "wake"})]
    assert not asked(events) and not stops


def test_a_paired_wake_launch_with_a_silent_pc_starts_hands_free(monkeypatch):
    events, started, _ = say_after_name(
        monkeypatch,
        "Открой Эдж",
        "silent",
        capabilities=["wake", "open", "open.launch", "open.launch.direct"],
    )
    assert not asked(events)
    assert started == [("Открой Эдж", {"origin": "wake"})]


def test_an_older_open_launch_client_asks_even_on_a_silent_pc(monkeypatch):
    """A client offering only `open.launch` needs a confirmed transcript;
    silence alone must not skip its question."""
    events, started, _ = say_after_name(
        monkeypatch,
        "Открой Эдж",
        "silent",
        answer=True,
        capabilities=["wake", "open", "open.launch"],
    )
    (question,) = asked(events)
    assert question["summary"] == "Heard: Открой Эдж" and question["wake"] is True
    assert started == [("Открой Эдж", {"origin": "wake"})]


@pytest.mark.parametrize("sound", ["silent", "playing", "unknown", None])
def test_a_wake_launch_starts_at_once_whatever_the_sound(monkeypatch, sound):
    """0.2.5: a normal request is not asked about, playing sound or not."""
    events, started, _ = say_after_name(
        monkeypatch,
        "open Notepad",
        sound,
        capabilities=["wake", "open", "open.launch", "open.launch.direct"],
    )
    assert not asked(events)
    assert started == [("open Notepad", {"origin": "wake"})]


@pytest.mark.parametrize("sound", ["playing", "unknown", None])
def test_a_normal_request_starts_at_once_whatever_the_sound(monkeypatch, sound):
    events, started, _ = say_after_name(monkeypatch, "Heffy, open the browser.", sound)
    assert started == [("open the browser.", {"origin": "wake"})]
    assert not asked(events)


@pytest.mark.parametrize("sound", ["silent", "playing", "unknown", None])
def test_a_request_that_names_something_dangerous_is_asked_first(monkeypatch, sound):
    events, started, _ = say_after_name(monkeypatch, "Heffy, delete the old report.", sound)
    assert started == [], "nothing starts before the person says yes"
    (q,) = asked(events)
    assert q["wake"] is True and q["summary"] == "Heard: delete the old report."
    assert q["voice"] is True, "a spoken yes may answer it"
    assert "cmd_id" not in q
    labels = [e["data"]["label"] for e in events if e["type"] == "computer.label.updated"]
    assert labels[-1] == "Listening", "no answer: the question is withdrawn"


@pytest.mark.parametrize("said", ["Heffy, open the password manager.", "Heffy, show me how to delete a file."])
def test_a_request_that_only_looks_starts_at_once_with_a_dangerous_word(monkeypatch, said):
    events, started, _ = say_after_name(monkeypatch, said, "silent")
    assert len(started) == 1 and not asked(events)


def test_a_request_about_money_is_asked_and_answered_by_click_only(monkeypatch):
    for said in ("Heffy, pay the invoice.", "Heffy, send my password to Anna.", "Heffy, оплати заказ"):
        events, started, _ = say_after_name(monkeypatch, said, "silent")
        (q,) = asked(events)
        assert started == [] and q["voice"] is False, said


def test_yes_starts_the_heard_request_as_wake_and_no_drops_it(monkeypatch):
    _, started, _ = say_after_name(monkeypatch, "delete the file", "playing", answer=True)
    assert started == [("delete the file", {"origin": "wake"})]
    events, started, _ = say_after_name(monkeypatch, "delete the file", "playing", answer=False)
    assert started == []
    assert [e["data"]["label"] for e in events if e["type"] == "computer.label.updated"][-1] == "Listening"


@pytest.mark.parametrize("sound", ["silent", "playing", "unknown", None])
def test_an_answer_only_request_runs_as_wake_whatever_the_sound(monkeypatch, sound):
    planned = []
    events, _, _ = say_after_name(monkeypatch, "Heffy, what does the screen say?", sound, planned=planned)
    assert planned == [("what does the screen say?", "wake")], sound
    assert not asked(events)


@pytest.mark.parametrize("sound", ["silent", "playing", None])
def test_heffy_stop_always_stops_and_the_panel_is_told(monkeypatch, sound):
    events, started, stops = say_after_name(monkeypatch, "Heffy, stop.", sound)
    assert stops == [True] and not started and not asked(events)
    (err,) = [e["data"] for e in events if e["type"] == "error" and e["data"]["code"] == "wake_stop"]
    assert "stop" in err["message"].lower() and "heard" in err["message"].lower()
    if sound == "silent":
        assert "playing" not in err["message"]
    else:
        assert "playing sound" in err["message"] or "could not tell" in err["message"]


def test_a_bad_sound_report_is_refused(monkeypatch):
    async def run():
        s, _ = await new_session(monkeypatch)
        for bad in ({"sound": "loud"}, {"sound": True}, {}, {"sound": "silent", "x": 1}):
            with pytest.raises(ValueError):
                await s.receive(json.dumps({"type": "wake.sound", "data": bad}))

    asyncio.run(run())


def test_a_request_of_the_person_withdraws_the_question(monkeypatch):
    """Typed or push to talk while "Heard: ..." waits: the question goes
    (label Listening, which the app takes as a denial) before the person's
    own request starts."""
    monkeypatch.setattr(wake_listen, "WAKE_SOUND_WAIT_S", 0.05)

    async def run():
        s, ws = await new_session(monkeypatch)
        s.wake_question = asyncio.create_task(s.wake_ask("open the browser", "playing"))
        await settle()
        assert asked(ws.events)
        await s.receive(json.dumps({"type": "input.text.append", "data": {"text": "summarize the page"}}))
        await asyncio.sleep(0.2)
        assert s.wake_question is None or s.wake_question.done()
        types = [(e["type"], e["data"].get("label")) for e in ws.events]
        withdrawn = types.index(("computer.label.updated", "Listening"))
        task = next(i for i, (t, _) in enumerate(types) if t == "task.updated")
        assert withdrawn < task
        await s.close()

    asyncio.run(run())


# ------------------------------------------------------------------ the task itself
def test_a_wake_task_never_takes_the_instant_path_and_keeps_confirmations(monkeypatch):
    seen = {}

    async def run():
        s, _ = await new_session(monkeypatch)
        s.confirmations = False  # "Ask before risky actions" off in the app

        def no_instant(*_a, **_k):
            raise AssertionError("a wake task took the instant path")

        async def plan(b, t, routine=None):
            seen.update(origin=b.gate.origin, request=b.gate.request, confirmations=b.gate.confirmations)
            seen["hints"] = list(b.hints)
            seen["brain_origin"] = getattr(b, "origin", None)

        monkeypatch.setattr(s, "start_instant", no_instant)
        monkeypatch.setattr(s, "plan", plan)
        d = await s.start("open example.com", origin="wake")
        await s.job
        assert d["origin"] == "wake"
        assert d["task_id"] not in s.user_tasks

    asyncio.run(run())
    assert seen["origin"] == "wake" and seen["brain_origin"] == "wake"
    assert seen["request"] == "open example.com"
    assert seen["confirmations"] is True, "confirmations off does not apply to a wake task"
    assert any("wake word" in h for h in seen["hints"])


def test_a_wake_task_keeps_the_name_as_heard_in_its_title(monkeypatch):
    recorded, planned = [], []
    say_after_name(
        monkeypatch,
        "\u0425\u044d\u0444\u0444\u0438 \u044d\u0442\u043e \u0442\u0443\u0442. \u041e\u0442\u043a\u0440\u043e\u0439 \u042d\u0434\u0436, \u041c\u0430\u0439\u043a\u0440\u043e\u0441\u043e\u0444\u0442.",
        "silent",
        recorded=recorded,
        planned=planned,
        capabilities=["wake", "open", "open.launch", "open.launch.direct"],
    )
    assert recorded and planned
    assert (
        recorded[0].tasks.list()[-1].title
        == "\u0425\u044d\u0444\u0444\u0438 \u044d\u0442\u043e \u0442\u0443\u0442. \u041e\u0442\u043a\u0440\u043e\u0439 \u042d\u0434\u0436, \u041c\u0430\u0439\u043a\u0440\u043e\u0441\u043e\u0444\u0442."
    )


def test_a_typed_task_has_origin_user_at_the_gate(monkeypatch):
    seen = {}

    async def run():
        s, _ = await new_session(monkeypatch)
        s.confirmations = False

        async def plan(b, t, routine=None):
            seen.update(origin=b.gate.origin, request=b.gate.request, confirmations=b.gate.confirmations)

        monkeypatch.setattr(s, "plan", plan)
        await s.start("find the weather in Oslo", user=True)
        await s.job

    asyncio.run(run())
    assert seen == {"origin": "user", "request": "find the weather in Oslo", "confirmations": False}


def test_the_gate_keeps_asking_for_a_wake_task_with_confirmations_off():
    gate = SafetyGate(confirmations=False, origin="wake", request="open mail")
    assert gate.origin == "wake" and gate.request == "open mail" and gate.confirmations is True
    cmd = parse_line("click 10 10")
    assert gate.ordered_verdict(cmd, Verdict("confirm", "risk 0.9")).action == "confirm"
    plain = SafetyGate(confirmations=False)
    assert plain.origin == "user" and plain.request == ""
    assert plain.ordered_verdict(cmd, Verdict("confirm", "risk 0.9")).action == "allow"


def test_the_origin_reaches_assess_over_the_wire(monkeypatch):
    """A wake task through the real server: the gate's assess sees origin
    "wake" and the heard request; task.updated says origin wake."""
    as_brain_host(monkeypatch, "windows")
    seen, origins = [], []
    planner(monkeypatch, [["click 10 10"], ['done "ok"']], seen)
    real = SafetyGate.assess

    async def assess(self, cmd, *a, **k):
        origins.append((self.origin, self.request, cmd.raw))
        return await real(self, cmd, *a, **k)

    monkeypatch.setattr(SafetyGate, "assess", assess)

    async def run():
        async with client("background", platform="windows") as (ws, s):
            s.cfg.provider = "openrouter:test/planner"
            await s.start("click the blue button", origin="wake")
            task = await until(ws, "task.updated", state="active")
            assert task["origin"] == "wake"
            first = (await until(ws, "computer.commands"))["cmds"][0]
            await ack(ws, first)
            last = (await until(ws, "computer.commands"))["cmds"][0]
            await ack(ws, last)
            await until(ws, "task.updated", state="done")

    asyncio.run(run())
    assert origins and all((o, r) == ("wake", "click the blue button") for o, r, _ in origins)


def test_history_says_a_wake_task_was_heard_not_asked():
    hint = history_hint([("open mail", "opened", True), ("open the bank", "opened", "wake"), ("x", "y", False)])
    assert "- User asked: 'open mail'" in hint
    assert "User asked: 'open the bank'" not in hint
    assert "Heard after the wake word" in hint


def test_closing_with_a_question_waiting_still_stops(monkeypatch):
    """The client goes away while "Heard: ..." waits: the question is
    cancelled and the session stops and closes even though the socket can
    no longer be told (found by running GLM's PoC on this batch)."""

    class Gone(Exception):
        pass

    async def run():
        s, ws = await new_session(monkeypatch)
        s.wake_question = asyncio.create_task(s.wake_ask("read me the code on my screen", "playing"))
        await settle()
        assert asked(ws.events)
        question = s.wake_question
        stopped = []
        real_cancel_all = s.drop_audio

        def drop_audio():
            stopped.append(True)
            return real_cancel_all()

        monkeypatch.setattr(s, "drop_audio", drop_audio)

        async def closed(raw):
            raise Gone("the client went away")

        monkeypatch.setattr(ws, "send", closed)
        await s.close()
        assert question.cancelled() and s.wake_question is None
        assert stopped, "stop ran to the end"

    asyncio.run(run())
