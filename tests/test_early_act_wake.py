"""The wake word acts while the person is still speaking (server/early_act.py, task 4).

"Heffy, find cat pictures on pinterest ..." starts the task from the first clear
partial transcript of the request recorded after the name; the rest of the
sentence joins that same task when the pause ends the recording. No microphone,
no model, no OS input: a scripted detector (test_wake.py), a speech-to-text that
returns more words as the recording grows, and a scripted planner brain.
"""

import asyncio
import json
from types import SimpleNamespace

from heffy.audio.partials import partial_ticker as _partial_ticker
from heffy.server import early_act as early_mod
from heffy.server import session as session_mod
from heffy.server import wake_listen
from heffy.server.early_act import EARLY_START_HINT
from test_early_act_talk import FakeBrain
from test_wake import END, QUIET, SPEECH, ScriptedDetector, mic, new_session

RATE = 24000
WORD = RATE * 2 * 3 // 10  # bytes of 300 ms: one word of the fake speaker
LAUNCH = ("open", "open.launch", "open.launch.direct")

SENTENCE = "find cat pictures on pinterest and save the best one"
OPEN_SENTENCE = "open Chrome and go to pinterest and find cat pictures"


class PartialSTT:
    """The partials: the name, then the first N words of a sentence, N growing with the recording."""

    name = "fake:words"

    def __init__(self, sentence=SENTENCE, static=None):
        self.words = sentence.split()
        self.static = static
        self.calls = []

    async def transcribe(self, pcm, rate):
        self.calls.append(len(pcm))
        if self.static is not None:
            return self.static
        return "Heffy " + " ".join(self.words[: max(1, len(pcm) // WORD)])


class FinalSTT:
    """What the whole request after the name says, once the pause ended it."""

    def __init__(self, text):
        self.text = text
        self.calls = []

    async def transcribe(self, pcm, rate):
        self.calls.append(len(pcm))
        return self.text


class Rig:
    def __init__(self, s, ws, partial, final):
        self.s, self.ws, self.partial, self.final = s, ws, partial, final
        self.starts = []
        self.brains = []
        self.gate = None
        self.gates = {}
        self.results = {}
        self.instants = []
        self.slow_start = None

    def started(self):
        return [t for t, _ in self.starts]

    def heard_ends(self):
        return [e["data"]["heard"] for e in self.ws.events if e["type"] == "wake.ended"]

    def errors(self):
        return [e["data"]["code"] for e in self.ws.events if e["type"] == "error"]

    def asked(self):
        return [e["data"] for e in self.ws.events if e["type"] == "confirm.request"]

    async def name(self):
        await self.s.receive(mic(ScriptedDetector.NAME))

    async def speak(self, chunks):
        for _ in range(chunks):
            await self.s.receive(mic(SPEECH))
            for _ in range(3):
                await asyncio.sleep(0)

    async def pause(self, chunks):
        for _ in range(chunks):
            await self.s.receive(mic(QUIET))
            await asyncio.sleep(0)

    async def end(self):
        """The pause that ends the request, then its transcript."""
        await self.pause(END)
        if self.s.transcription is not None:
            await self.s.transcription
        await settle()

    async def sound(self, sound="silent"):
        await self.s.receive(json.dumps({"type": "wake.sound", "data": {"sound": sound}}))

    async def answer(self, approved):
        confirm_id = self.asked()[-1]["confirm_id"]
        await self.s.receive(
            json.dumps({"type": "confirm.reply", "data": {"confirm_id": confirm_id, "approved": approved}})
        )


async def settle(n=20):
    for _ in range(n):
        await asyncio.sleep(0.002)


async def make_rig(
    monkeypatch,
    sentence=SENTENCE,
    *,
    final=None,
    static=None,
    caps=(),
    mode="drive",
    early="on",
    stt="fake",
    real_brain=False,
):
    monkeypatch.setattr(wake_listen, "WAKE_SOUND_WAIT_S", 0.2)
    monkeypatch.setattr(wake_listen, "WAKE_ASK_S", 1.0)
    s, ws = await new_session(monkeypatch, capabilities=("wake", *caps))
    s.cfg.stt = stt
    s.modes = {"dry-run", "background", "drive"}
    s.consent = True
    s.mode = mode
    s.cfg.stt_early = early
    partial = PartialSTT(sentence, static=static)
    whole = FinalSTT(final if final is not None else "Heffy " + sentence)
    rig = Rig(s, ws, partial, whole)
    monkeypatch.setattr(early_mod, "make_stt", lambda *a, **k: partial)
    monkeypatch.setattr(session_mod, "make_stt", lambda *a, **k: whole)

    # A mock ticker for the tests: fast pokes, and any kwargs the caller (the
    # partial_ticker factory, with its cloud bounds) passed are merged in,
    # so a cloud rig keeps its caps while the tests run quickly.
    def fast_ticker(config, **kw):
        return _partial_ticker(config, **{**kw, "every_s": 0.0, "min_new_s": 0.1})

    monkeypatch.setattr(early_mod, "partial_ticker", fast_ticker)
    monkeypatch.setattr(session_mod, "scripted", lambda *_: False)
    monkeypatch.setattr(s, "require_key", lambda *_: None)

    async def fresh(*, allow_held=False):
        return None  # the client's frame after wake.ended: not what these tests are about

    monkeypatch.setattr(s, "fresh", fresh)
    if not real_brain:

        def brain(provider=None, decider=None, planning=False, model=None, origin="model", request=""):
            b = FakeBrain(rig, origin, request)
            b.gate = SimpleNamespace(origin=origin, confirmations=origin in ("wake", "follow_up"))
            if origin in ("wake", "follow_up"):
                b.mark_spoken()
            rig.brains.append(b)
            return b

        monkeypatch.setattr(s, "brain", brain)
    real_start = s.start

    async def start(text, **kw):
        rig.starts.append((text, kw))
        if rig.slow_start is not None:
            await rig.slow_start.wait()
        return await real_start(text, **kw)

    monkeypatch.setattr(s, "start", start)

    async def run_instant(
        t, intent, decider=None, pointer=None, saved=None, origin="model", request="", launch=False, **kw
    ):
        rig.instants.append((intent.kind, intent.text, origin, launch))
        s.tasks.done(t.id)
        s.current = None
        await s.publish_tasks(t.id)

    monkeypatch.setattr(s, "run_instant", run_instant)
    await s.receive(json.dumps({"type": "wake.start", "data": {"words": ["Heffy"]}}))
    return rig


async def finish(rig):
    s = rig.s
    for _ in range(3):
        for job in (s.wake_question, s.job, s.transcription):
            if job is not None and not job.done():
                await asyncio.wait_for(job, 5)
        await settle()
    await s.close()


def run(coro):
    asyncio.run(coro)


async def speak_until_started(rig, limit=80):
    for _ in range(limit):
        if rig.starts:
            return
        await rig.speak(1)
    raise AssertionError("no early start")


# ------------------------------------------------------------------ the spec's acceptance tests


def test_the_wake_request_starts_the_task_before_the_pause_that_ends_it(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch)
        rig.gate = asyncio.Event()
        await rig.name()
        await speak_until_started(rig)
        await settle()
        assert rig.started() == ["find cat"]
        _, kw = rig.starts[0]
        assert kw["origin"] == "wake" and "user" not in kw and kw["extra_hints"] == (EARLY_START_HINT,)
        assert rig.s.wake_request is not None and rig.s.transcription is None, "the request is still being said"
        assert rig.final.calls == [], "no final transcript yet"
        assert rig.heard_ends() == [True]
        assert EARLY_START_HINT in rig.brains[0].hints  # it says nothing before the rest of the request came
        await rig.speak(40)
        await rig.end()
        rig.gate.set()
        await finish(rig)
        assert rig.heard_ends().count(True) == 1, "one terminal wake.ended {heard: true} per detection"
        assert len(rig.starts) == 1 and len(rig.final.calls) == 1

    run(go())


def test_the_rest_of_the_sentence_after_the_name_reaches_the_running_task(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch)
        rig.gate = asyncio.Event()
        await rig.name()
        await speak_until_started(rig)
        await rig.speak(40)
        await rig.end()
        b = rig.brains[0]
        assert [r for r, _ in b.amends] == [SENTENCE]
        rig.gate.set()
        await finish(rig)
        assert len(rig.starts) == 1 and len(rig.brains) == 1 and b.runs == ["find cat"]
        assert [r["state"] for r in (e["data"] for e in rig.ws.events if e["type"] == "task.updated")][-1] == "done"

    run(go())


def test_the_rest_after_the_first_run_finished_continues_in_the_same_plan(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch)
        await rig.name()
        await speak_until_started(rig)
        await settle()
        assert rig.s.early_act is not None and rig.s.early_act.run_state == "holding"
        await rig.speak(40)
        await rig.end()
        await finish(rig)
        assert len(rig.starts) == 1 and len(rig.brains) == 2
        assert rig.brains[1].runs == [SENTENCE] and rig.brains[1].origin == "wake"
        rows = [e["data"] for e in rig.ws.events if e["type"] == "task.updated"]
        assert len({r["task_id"] for r in rows}) == 1

    run(go())


def test_the_early_task_has_wake_origin_and_confirmations_on(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch, real_brain=True)
        planned = []

        async def plan(b, t, routine=None):
            planned.append((t.id, b.gate.origin, b.gate.confirmations, b.is_spoken()))
            rig.s.tasks.done(t.id)
            rig.s.current = None

        monkeypatch.setattr(rig.s, "plan", plan)
        await rig.name()
        await speak_until_started(rig)
        await settle()
        ((task_id, origin, confirmations, spoken),) = planned
        assert origin == "wake" and confirmations is True and spoken is True
        assert task_id in rig.s.wake_tasks and task_id not in rig.s.user_tasks
        await rig.speak(20)
        await rig.end()
        await finish(rig)

    run(go())


def test_a_pause_shorter_than_the_hangover_does_not_end_the_request(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch)
        rig.gate = asyncio.Event()
        await rig.name()
        await speak_until_started(rig)
        await rig.pause((wake_listen.REQUEST_HANGOVER_MS - 400) // 20)
        assert rig.s.wake_request is not None and rig.final.calls == [], "the early start did not cut the recording"
        await rig.speak(30)
        await rig.end()
        assert len(rig.final.calls) == 1, "one recording, one final"
        assert [r for r, _ in rig.brains[0].amends] == [SENTENCE]
        rig.gate.set()
        await finish(rig)

    run(go())


def test_the_name_alone_filler_and_stop_never_start_early(monkeypatch):
    async def go(said):
        rig = await make_rig(monkeypatch, static=said, final=said)
        await rig.name()
        await rig.speak(60)
        assert rig.partial.calls, "the partials did run"
        assert rig.starts == [] and rig.heard_ends() == [], said
        await rig.s.close()

    for said in ("Heffy", "Heffy okay", "Heffy um", "Heffy stop", "Heffy stop stop"):
        run(go(said))


def test_heffy_stop_in_the_final_stops_also_with_an_act_still_listening(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch, static="Heffy um", final="Heffy stop")
        stops = []
        real_stop = rig.s.stop

        async def stop(notify=True):
            stops.append(notify)
            await real_stop(notify)

        monkeypatch.setattr(rig.s, "stop", stop)
        await rig.name()
        await rig.speak(40)
        assert rig.s.early_act is not None and rig.s.early_act.state == "listening"
        await rig.end()
        await finish(rig)
        assert stops and rig.starts == [] and rig.s.early_act is None
        assert "wake_stop" in rig.errors()

    run(go())


def test_a_dangerous_final_stops_the_early_task_and_asks_first(monkeypatch):
    async def go():
        final = "find the old messages and delete them all"
        rig = await make_rig(monkeypatch, final, final="Heffy " + final)
        rig.gate = asyncio.Event()
        await rig.name()
        await speak_until_started(rig)
        await rig.sound("silent")
        first = rig.brains[0]
        await rig.speak(30)
        await rig.end()
        assert first.cancelled and first.amends == [], "nothing dangerous runs on a partial"
        (question,) = rig.asked()
        assert question["summary"] == f"Heard: {final}"
        assert len(rig.starts) == 1, "the full request waits for a yes"
        await rig.answer(True)
        await finish(rig)
        assert rig.started()[1] == final and rig.starts[1][1]["origin"] == "wake"
        assert "extra_hints" not in rig.starts[1][1]

    run(go())


def test_a_dangerous_clause_anywhere_is_asked_first(monkeypatch):
    async def go():
        final = "find cat pictures on pinterest. Then delete my old pins"
        rig = await make_rig(monkeypatch, SENTENCE, final="Heffy " + final)
        rig.gate = asyncio.Event()
        await rig.name()
        await speak_until_started(rig)
        await rig.speak(30)
        await rig.end()
        assert rig.brains[0].cancelled and rig.brains[0].amends == []
        assert [q["summary"] for q in rig.asked()] == [f"Heard: {final}"]
        await rig.answer(False)
        await finish(rig)
        assert len(rig.starts) == 1, "a no starts nothing"

    run(go())


def test_a_quoted_payload_after_an_early_open_is_not_a_dangerous_clause(monkeypatch):
    async def go():
        final = 'open Chrome and search for "Files. Delete documents"'
        rig = await make_rig(monkeypatch, OPEN_SENTENCE, caps=LAUNCH, final="Heffy " + final)
        await rig.name()
        await speak_until_started(rig)
        await rig.speak(30)
        await rig.end()
        await finish(rig)
        assert rig.asked() == []
        assert rig.started() == ["open Chrome", 'search for "Files. Delete documents"']
        assert [i[0] for i in rig.instants] == ["open"], "the open ran once"

    run(go())


def _titles(rig, monkeypatch):
    titles = []
    real = rig.s._start_with_title

    async def with_title(text, title, **kw):
        titles.append(title)
        return await real(text, title, **kw)

    monkeypatch.setattr(rig.s, "_start_with_title", with_title)
    return titles


def test_the_title_keeps_the_name_for_a_direct_launch_client(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch, OPEN_SENTENCE, caps=LAUNCH)
        titles = _titles(rig, monkeypatch)
        await rig.name()
        await speak_until_started(rig)
        await settle()
        assert rig.started()[0] == "open Chrome"
        assert titles[0] == "Heffy open Chrome", "the app matches the open against the title with the name"
        await rig.speak(30)
        await rig.end()
        await finish(rig)

    run(go())


def test_without_the_direct_contract_the_stripped_text_is_the_title(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch, SENTENCE)
        titles = _titles(rig, monkeypatch)
        await rig.name()
        await speak_until_started(rig)
        assert titles == [None]
        await rig.speak(10)
        await rig.end()
        await finish(rig)

    run(go())


def test_an_older_launch_client_is_asked_not_started_early(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch, "open Chrome", caps=("open", "open.launch"), final="Heffy open Chrome")
        await rig.name()
        await rig.speak(60)
        assert rig.starts == [] and rig.heard_ends() == [], "that client wants a confirmed transcript"
        await rig.end()
        assert rig.asked() and rig.asked()[0]["summary"] == "Heard: open Chrome"
        await rig.answer(False)
        await finish(rig)
        assert rig.starts == []

    run(go())


def test_the_early_open_needs_no_talk_key_authority(monkeypatch):
    async def go():
        # No `open.launch.early`, no talk_recording: the wake open goes through the wake launch rules.
        rig = await make_rig(monkeypatch, OPEN_SENTENCE, caps=LAUNCH)
        await rig.name()
        await speak_until_started(rig)
        await settle()
        assert rig.instants == [("open", "Chrome", "wake", True)]
        assert rig.s.task_recordings == {}, "no held-recording number on a wake open"
        assert rig.heard_ends() == [True], "wake.ended went first: the client grants its wake authority as today"
        await rig.speak(30)
        await rig.end()
        await finish(rig)

    run(go())


def test_without_a_launcher_the_early_start_is_a_planned_task_not_an_open(monkeypatch):
    async def go():
        # A client with no `open.launch`: nothing opens on its own, the planner does it with the gate on.
        rig = await make_rig(monkeypatch, OPEN_SENTENCE, caps=("open",))
        await rig.name()
        await speak_until_started(rig)
        await rig.speak(30)
        await rig.end()
        await finish(rig)
        assert rig.instants == [] and len(rig.starts) == 1
        assert rig.starts[0][1]["origin"] == "wake"
        assert rig.brains[-1].runs == [OPEN_SENTENCE], "the whole final reached the same task"

    run(go())


def test_stop_mid_request_cancels_the_early_task_and_the_recording(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch)
        rig.gate = asyncio.Event()
        await rig.name()
        await speak_until_started(rig)
        await settle()
        job = rig.s.job
        await rig.s.stop()
        assert job.done() and rig.brains[0].cancelled
        assert rig.s.wake_request is None and rig.s.early_act is None
        await rig.speak(20)
        await rig.pause(END)
        await settle()
        assert len(rig.starts) == 1 and rig.final.calls == [], "nothing of the stopped request is replayed"
        await rig.s.close()

    run(go())


def test_stop_while_the_early_start_is_queued_starts_nothing(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch)
        rig.slow_start = asyncio.Event()
        await rig.name()
        await speak_until_started(rig)
        act = rig.s.early_act
        assert act is not None and act.state == "starting"
        await rig.s.stop()
        rig.slow_start.set()
        await settle()
        assert rig.brains == [] and rig.s.job is None and act.starting.done()
        await rig.speak(10)
        await rig.pause(END)
        await settle()
        assert rig.final.calls == []
        await rig.s.close()

    run(go())


def test_close_while_the_early_start_is_queued_starts_nothing(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch)
        rig.slow_start = asyncio.Event()
        await rig.name()
        await speak_until_started(rig)
        assert rig.s.early_act is not None and rig.s.early_act.state == "starting"
        await rig.s.close()
        rig.slow_start.set()
        await settle()
        assert rig.brains == [] and rig.s.job is None

    run(go())


def test_turning_the_wake_word_off_mid_request_does_not_leave_plan_waiting(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch)
        await rig.name()
        await speak_until_started(rig)
        await settle()
        assert rig.s.early_act.run_state == "holding"
        job = rig.s.job
        await rig.s.wake_stop()
        await asyncio.wait_for(job, 2)
        assert rig.s.early_act is None and rig.s.current is None
        assert not rig.brains[0].cancelled, "turning the name off does not cancel a started task"
        await rig.s.close()

    run(go())


def test_a_talk_key_act_survives_wake_drop(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch)
        act = early_mod.EarlyAct(kind="talk", recording=1, ticker=None, judge=early_mod.StableRequest(""))
        rig.s.early_act = act
        rig.s._early_ending = False
        rig.s.wake_drop()
        rig.s.wake_episode_dropped()
        assert rig.s.early_act is act and not rig.s._early_spent, "the wake code never drops a talk-key act"
        rig.s.early_act = None
        await rig.s.close()

    run(go())


def test_cloud_speech_in_auto_makes_only_bounded_partial_calls_after_the_name(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch, early="auto", stt="openai:gpt-4o-mini-transcribe")
        await rig.name()
        await rig.speak(60)
        assert 1 <= len(rig.partial.calls) <= 4, "approved request audio: bounded cloud partials"
        assert rig.s.early_act is not None and rig.s.early_act.state in ("listening", "starting", "started")
        await rig.speak(40)
        await rig.end()
        await finish(rig)
        assert len(rig.partial.calls) <= 4, "the cap holds for the whole request"
        assert len(rig.started()) == 1 and SENTENCE.startswith(rig.started()[0])
        assert len(rig.final.calls) == 1

    run(go())


def test_a_busy_dry_run_or_question_session_keeps_todays_behaviour(monkeypatch):
    async def go(setup):
        rig = await make_rig(monkeypatch, mode="dry-run" if setup == "dry-run" else "drive")
        if setup == "busy":
            rig.gate = asyncio.Event()
            await rig.s.start("do the first thing")
        if setup == "followup":
            rig.s.followup_window = {"question_id": "q"}
        await rig.name()
        await rig.speak(60)
        assert rig.partial.calls == [] and rig.s.early_act is None, setup
        rig.s.followup_window = None
        if rig.gate is not None:
            rig.gate.set()
        await rig.s.close()

    for setup in ("busy", "dry-run", "followup"):
        run(go(setup))


def test_an_instant_open_after_the_name_starts_early_and_the_rest_is_asked_if_dangerous(monkeypatch):
    async def go(final, asks):
        rig = await make_rig(monkeypatch, OPEN_SENTENCE, caps=LAUNCH, final="Heffy " + final)
        await rig.name()
        await speak_until_started(rig)
        await settle()
        assert rig.started() == ["open Chrome"] and [i[0] for i in rig.instants] == ["open"]
        await rig.sound("silent")
        await rig.speak(30)
        await rig.end()
        if asks:
            assert rig.asked(), "a dangerous rest is asked first"
            await rig.answer(False)
            await finish(rig)
            assert rig.started() == ["open Chrome"]
        else:
            await finish(rig)
            assert rig.started() == ["open Chrome", "go to pinterest and find cat pictures"]
            assert rig.starts[1][1]["origin"] == "wake"
        assert [i[0] for i in rig.instants] == ["open"], "the open ran once"

    run(go("open Chrome and go to pinterest and find cat pictures", False))
    run(go("open Chrome and delete my browsing history", True))


# ------------------------------------------------------------------ what the Sol rounds of task 3 taught


def test_a_final_is_matched_to_its_own_recording_only(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch)
        rig.gate = asyncio.Event()
        await rig.name()
        await speak_until_started(rig)
        act = rig.s.early_act
        # A final of another recording (a push to talk final, or another request after the name) is not this act's.
        assert not await rig.s.early_act_final("find dog videos", recording=None)
        assert not await rig.s.early_act_final("find dog videos", wake_word="Heffy", recording=act.recording - 1)
        assert not await rig.s.early_act_final("find dog videos", recording=act.recording)
        assert rig.s.early_act is act and not act.heard
        await rig.speak(30)
        await rig.end()
        assert [r for r, _ in rig.brains[0].amends] == [SENTENCE]
        rig.gate.set()
        await finish(rig)

    run(go())


def test_a_filler_retry_never_starts_an_early_task(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch, static="Heffy okay", final="Heffy okay")
        await rig.name()
        await rig.speak(40)
        await rig.pause(END)
        if rig.s.transcription is not None:
            await rig.s.transcription
        await settle()
        assert rig.starts == []
        # The recording opens again for the real request (try 1): its partials never start a task.
        assert rig.s.wake_request is not None and rig.s.wake_request.attempt == 1
        rig.partial.static = None
        rig.final.text = "Heffy " + SENTENCE
        await rig.speak(60)
        assert rig.starts == [], "a filler retry (attempt > 0) never starts early"
        await rig.end()
        await finish(rig)
        assert rig.started() == [SENTENCE], "the retry's final runs on today's path"

    run(go())


def test_a_prefix_that_ran_never_runs_again_after_a_timeout(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch)
        rig.s.cfg.max_seconds = 0.4
        await rig.name()
        await speak_until_started(rig)
        await asyncio.wait_for(rig.s.job, 5)  # "find cat" ran; plan() timed out holding for the final
        await rig.speak(30)
        await rig.end()
        await finish(rig)
        assert SENTENCE not in rig.started() and rig.started()[0] == "find cat"
        assert rig.started()[1:] == ["pictures on pinterest and save the best one"]
        assert rig.starts[1][1]["origin"] == "wake"

    run(go())


def test_every_brain_started_from_the_wake_request_is_spoken(monkeypatch):
    async def go():
        rig = await make_rig(monkeypatch)
        await rig.name()
        await speak_until_started(rig)
        await rig.speak(40)
        await rig.end()
        await finish(rig)
        assert len(rig.brains) == 2 and all(getattr(b, "spoken", False) for b in rig.brains)

    run(go())


DICTATED = "zebra quartz marmalade"


def test_no_words_of_a_wake_request_reach_the_session_log(tmp_path, monkeypatch):
    from heffy.providers.fake import FakeProvider
    from test_routines import app

    async def go():
        async with app(tmp_path, monkeypatch, enabled=False) as client:
            planner = FakeProvider(script=['done "ok"\n'] * 3)
            monkeypatch.setattr("heffy.server.session.get_provider", lambda *_: planner)
            s = client.session
            await s._start_with_title(DICTATED, None, origin="wake", extra_hints=(EARLY_START_HINT,))  # early start
            await asyncio.wait_for(s.job, 4)
            await s._early_rest_task(DICTATED, kind="wake")  # the rest after an early open
            await asyncio.wait_for(s.job, 4)
            hint = f"Part of this spoken request already ran. The complete request is {DICTATED!r}."
            await s._early_rest_task(DICTATED, hints=(hint,), kind="wake")  # a late correction
            await asyncio.wait_for(s.job, 4)
            assert len(planner.calls) == 3
            log = open(s.telemetry.path, encoding="utf-8").read()
            assert "zebra" not in log and "marmalade" not in log
            assert "<speech: " in log

    run(go())


def test_the_early_start_asks_nothing_and_needs_no_click(monkeypatch):
    """Rule zero: name, request, done."""

    async def go():
        rig = await make_rig(monkeypatch)
        await rig.name()
        await speak_until_started(rig)
        await rig.speak(30)
        await rig.end()
        await finish(rig)
        assert rig.asked() == [] and rig.errors() == []

    run(go())
