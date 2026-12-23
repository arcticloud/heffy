"""Push to talk acts while the person is still speaking (server/early_act.py).

No microphone, no model, no OS input: a real Session with a recording socket,
a speech-to-text that returns the first words of a fixed sentence (more of them
as the recording grows) and a scripted planner brain.
"""

import asyncio
import json
from types import SimpleNamespace

import pytest

from heffy.audio.partials import PartialTicker
from heffy.brain.loop import RunResult
from heffy.config import Config
from heffy.server import early_act as early_mod
from heffy.server import session as session_mod
from heffy.server.early_act import EARLY_START_HINT
from heffy.server.session import HEADER, Session

RATE = 24000
WORD = RATE * 2 * 3 // 10  # bytes of 300 ms: one word of the fake speaker
CHUNK_MS = 100
LAUNCH = ("open", "open.launch", "open.launch.direct", "open.launch.early")

SENTENCE = "find cat pictures on pinterest and save the best one"
OPEN_SENTENCE = "open Chrome and go to pinterest and find cat pictures"


def voiced(ms):
    # A square wave at about -18 dBFS: speech to any energy check.
    return b"\x00\x10\x00\xf0" * (RATE * ms // 1000 // 2)


class Recorder:
    def __init__(self):
        self.events = []

    async def send(self, raw):
        if isinstance(raw, str):
            self.events.append(json.loads(raw))

    def of(self, kind):
        return [e["data"] for e in self.events if e["type"] == kind]


class WordsSTT:
    """The first N words of a sentence, N growing with the recording; `final`
    (when set) is what the whole recording says."""

    name = "fake:words"

    def __init__(self, sentence=SENTENCE, final=None, static=None):
        self.words = sentence.split()
        self.final, self.static = final, static
        self.total = None  # length of the whole recording, set by the rig on release
        self.fail_final = False
        self.hold_final = None  # an Event the whole recording's transcription waits for
        self.calls = []

    async def transcribe(self, pcm, rate):
        self.calls.append(len(pcm))
        whole = self.total is not None and len(pcm) >= self.total
        if whole and self.hold_final is not None:
            await self.hold_final.wait()
        if whole and self.fail_final:
            raise RuntimeError("speech down")
        if whole and self.final is not None:
            return self.final
        if self.static is not None:
            return self.static
        return " ".join(self.words[: max(1, len(pcm) // WORD)])


class FakeBrain:
    def __init__(self, rig, origin, request):
        self.rig, self.origin, self.request = rig, origin, request
        self.index = len(rig.brains)
        self.hints, self.private_hints, self.said, self.confirmed = [], [], [], []
        self.awaiting_answer = False
        self.cfg = SimpleNamespace(guide=False, dry_run=False)
        self._amended = False
        self.runs, self.amends, self.cancelled = [], [], False

    def mark_spoken(self):
        self.spoken = True

    def amend_request(self, request, note):
        self.amends.append((request, note))
        self._amended = True

    async def run(self, task):
        self.runs.append(task)
        try:
            if self.index == 0 and self.rig.gate is not None:
                await self.rig.gate.wait()
            elif self.index in self.rig.gates:
                await self.rig.gates[self.index].wait()
        except asyncio.CancelledError:
            self.cancelled = True
            raise
        self._amended = False  # the next prompt carried the amendment
        return self.rig.results.get(self.index, RunResult("done", "did it"))


class Rig:
    def __init__(self, s, ws, stt):
        self.s, self.ws, self.stt = s, ws, stt
        self.starts = []  # (text, kwargs) of every Session.start
        self.brains = []
        self.gate = None  # the first brain's run waits for it
        self.gates = {}
        self.results = {}
        self.instants = []
        self.audio_bytes = 0
        self.seq = 0
        self.talk_numbers = False  # the client reports its recording number at the press (open.launch.early)
        self.recording = 0
        self.held = False

    async def audio(self, ms):
        if not self.held:
            self.held = True
            self.recording += 1
            if self.talk_numbers:
                state = {"held": [], "pointer": {"x": 1, "y": 1}, "talk_recording": self.recording}
                await self.s.receive(json.dumps({"type": "client.state", "data": state}))
        for _ in range(ms // CHUNK_MS):
            self.seq += 1
            await self.s.receive(HEADER.pack(2, 0, self.seq) + voiced(CHUNK_MS))
            self.audio_bytes += len(voiced(CHUNK_MS))
            await asyncio.sleep(0.01)

    async def release(self):
        self.held = False
        self.stt.total = self.audio_bytes
        await self.s.receive(json.dumps({"type": "input.audio.end", "data": {}}))
        if self.s.transcription is not None:
            await self.s.transcription
        await asyncio.sleep(0.02)

    async def stop_like_esc_twice(self):
        nack = {"scope": "escape", "cmd_ids": [], "released": []}
        await self.s.receive(json.dumps({"type": "computer.input.nack", "data": nack}))

    async def settle(self, n=20):
        for _ in range(n):
            await asyncio.sleep(0.005)

    def started(self):
        return [t for t, _ in self.starts]


def make_rig(monkeypatch, stt=None, *, caps=(), mode="drive", early="on", stt_spec="fake"):
    ws = Recorder()
    cfg = Config(provider="fake", decider="fake", stt=stt_spec)
    s = Session(cfg, ws=ws)
    s.capabilities = set(caps)
    s.modes = {"dry-run", "background", "drive"}
    s.consent = True
    s.mode = mode
    s.cfg.stt_early = early
    stt = stt or WordsSTT()
    rig = Rig(s, ws, stt)
    rig.talk_numbers = "open.launch.early" in caps
    monkeypatch.setattr(session_mod, "make_stt", lambda *a, **k: stt)
    monkeypatch.setattr(early_mod, "make_stt", lambda *a, **k: stt)
    monkeypatch.setattr(
        early_mod, "PartialTicker", lambda **kw: PartialTicker(**{**kw, "every_s": 0.0, "min_new_s": 0.25})
    )
    monkeypatch.setattr(session_mod, "scripted", lambda *_: False)
    monkeypatch.setattr(s, "require_key", lambda *_: None)

    def brain(provider=None, decider=None, planning=False, model=None, origin="model", request=""):
        b = FakeBrain(rig, origin, request)
        rig.brains.append(b)
        return b

    monkeypatch.setattr(s, "brain", brain)
    real_start = s.start

    async def start(text, **kw):
        rig.starts.append((text, kw))
        if rig.slow_start is not None:
            await rig.slow_start.wait()
        return await real_start(text, **kw)

    rig.slow_start = None
    monkeypatch.setattr(s, "start", start)

    async def run_instant(
        t, intent, decider=None, pointer=None, saved=None, origin="model", request="", launch=False, **kw
    ):
        rig.instants.append((intent.kind, intent.text, launch))
        if rig.instant_gate is not None:
            await rig.instant_gate.wait()
        s.tasks.done(t.id)
        s.current = None
        await s.publish_tasks(t.id)

    rig.instant_gate = None
    monkeypatch.setattr(s, "run_instant", run_instant)
    return rig


def run(coro):
    asyncio.run(coro)


async def finish(rig):
    """Let everything that still runs end, then close the session."""
    s = rig.s
    for job in (s.job, s.transcription):
        if job is not None and not job.done():
            await job
    await s.close()


async def out_of_time(rig, run_state="holding"):
    """The task's time limit ends once its early act is in this state. A short limit from the start would run out
    before that on a busy computer."""
    async with asyncio.timeout(10):
        while rig.s.early_act.run_state != run_state:
            await asyncio.sleep(0.01)
    rig.s.job.get_coro().cr_frame.f_locals["deadline"].reschedule(0)  # plan()'s own limit
    await asyncio.wait_for(rig.s.job, 10)


def task_rows(rig):
    return [e for e in rig.ws.events if e["type"] == "task.updated"]


def test_the_task_starts_before_the_keys_are_released(monkeypatch):
    async def go():
        stt = WordsSTT(OPEN_SENTENCE)
        rig = make_rig(monkeypatch, stt, caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == ["open Chrome"], rig.started()
        _, kw = rig.starts[0]
        assert kw["user"] is True and kw["voice"] is True
        assert EARLY_START_HINT in kw["extra_hints"]
        assert rig.ws.of("task.updated"), "the task row is already published"
        assert not rig.s.audio == b""  # the keys are still held: nothing was released
        await rig.audio(1500)
        await rig.release()
        await finish(rig)

    run(go())


def test_the_rest_of_the_sentence_reaches_the_running_task(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.gate = asyncio.Event()
        await rig.audio(1500)
        assert rig.started() == ["find cat"]
        assert len(rig.brains) == 1
        assert EARLY_START_HINT in rig.brains[0].hints
        assert EARLY_START_HINT not in rig.brains[0].private_hints  # it holds no user words
        await rig.audio(1500)
        await rig.release()
        b = rig.brains[0]
        assert [r for r, _ in b.amends] == [SENTENCE]
        assert "kept talking" in b.amends[0][1]
        rig.gate.set()
        await finish(rig)
        assert len(rig.starts) == 1 and len(rig.brains) == 1 and b.runs == ["find cat"]
        assert [r["state"] for r in rig.ws.of("task.updated")][-1] == "done"

    run(go())


def test_the_rest_after_the_first_run_finished_continues_in_the_same_plan(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        await rig.audio(1500)  # the first run ends at once and plan() waits for the final
        assert rig.started() == ["find cat"]
        assert rig.s.early_act is not None and rig.s.early_act.run_state == "holding"
        assert rig.s.job is not None and not rig.s.job.done()
        assert rig.s.status == "Thinking"  # never "Listening" while the task is still going
        await rig.audio(1500)
        await rig.release()
        await finish(rig)
        assert len(rig.starts) == 1 and len(rig.brains) == 2
        second = rig.brains[1]
        assert second.runs == [SENTENCE]
        assert any("continues the same task" in h and "find cat" in h for h in second.hints)
        assert all(h in second.private_hints for h in second.hints if "continues" in h)
        rows = task_rows(rig)
        assert len({r["data"]["task_id"] for r in rows}) == 1
        assert [r["data"]["state"] for r in rows if r["data"]["state"] == "done"] == ["done"]
        assert rig.s.early_act is None

    run(go())


def test_a_final_without_new_words_changes_nothing(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT("find cat"))
        rig.gate = asyncio.Event()
        await rig.audio(1500)
        assert rig.started() == ["find cat"]
        await rig.release()
        rig.gate.set()
        await finish(rig)
        b = rig.brains[0]
        assert b.amends == [] and len(rig.brains) == 1 and len(rig.starts) == 1
        assert [r["state"] for r in rig.ws.of("task.updated")][-1] == "done"

    run(go())


def test_a_final_that_contradicts_the_start_is_delivered_as_a_correction(monkeypatch):
    async def go():
        final = "search dog videos on youtube right now"
        rig = make_rig(monkeypatch, WordsSTT(SENTENCE, final=final))
        rig.gate = asyncio.Event()
        await rig.audio(1500)
        assert rig.started() == ["find cat"]
        await rig.audio(600)
        await rig.release()
        b = rig.brains[0]
        assert [r for r, _ in b.amends] == [final]
        assert "misheard" in b.amends[0][1]
        rig.gate.set()
        await finish(rig)
        assert len(rig.starts) == 1

    run(go())


def test_a_correction_after_the_first_run_finished_runs_the_whole_final(monkeypatch):
    async def go():
        final = "search dog videos on youtube right now"
        rig = make_rig(monkeypatch, WordsSTT(SENTENCE, final=final))
        await rig.audio(1500)
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert len(rig.starts) == 1 and len(rig.brains) == 2
        assert rig.brains[1].runs == [final]

    run(go())


def test_stop_mid_speech_ends_everything(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.gate = asyncio.Event()
        await rig.audio(1500)
        assert rig.started() == ["find cat"]
        job = rig.s.job
        await rig.stop_like_esc_twice()
        assert job.done() and rig.brains[0].cancelled
        assert rig.s.early_act is None
        await rig.audio(2000)  # the keys are still held: nothing of this starts a task
        assert len(rig.starts) == 1 and rig.s.early_act is None and rig.s.current is None
        await rig.s.close()

    run(go())


def test_stop_before_any_partial_starts_nothing(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        await rig.audio(200)
        await rig.stop_like_esc_twice()
        await rig.audio(2500)
        assert rig.starts == [] and rig.s.early_act is None and rig.brains == []
        assert rig.stt.calls == []
        await rig.s.close()

    run(go())


@pytest.mark.parametrize("said", ["um okay so", "stop stop", "Heffy", "send the email to my boss now"])
def test_filler_stop_word_name_and_risky_partials_never_start(monkeypatch, said):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT(static=said))
        await rig.audio(2000)
        assert rig.starts == [] and rig.brains == []
        assert rig.stt.calls, "the partials did run"
        await rig.s.close()

    run(go())


def test_a_dangerous_rest_stops_only_the_early_task_and_takes_todays_path(monkeypatch):
    async def go():
        final = "find the old messages and delete them all"
        rig = make_rig(monkeypatch, WordsSTT(final, final=final))
        rig.gate = asyncio.Event()  # the early task is still running when the final comes
        await rig.audio(1500)
        assert rig.started() == ["find the"]
        first = rig.brains[0]
        await rig.audio(900)
        await rig.release()
        await finish(rig)
        assert first.cancelled and first.amends == []
        assert rig.started() == ["find the", final]
        _, kw = rig.starts[1]
        assert "extra_hints" not in kw  # today's path, no early hint
        assert rig.brains[1].runs == [final]

    run(go())


def test_a_non_open_instant_command_does_not_start_early(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT(static="scroll down"), caps=LAUNCH)
        await rig.audio(2000)
        assert rig.starts == [], "a scroll cannot take a rest: it waits for the release"
        await rig.release()
        await finish(rig)
        assert rig.started() == ["scroll down"]
        assert [i[0] for i in rig.instants] == ["scroll"]

    run(go())


def test_an_instant_open_starts_early_and_the_rest_is_a_normal_task(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT(OPEN_SENTENCE), caps=LAUNCH)
        rig.instant_gate = asyncio.Event()  # the open is still going when the keys are released
        await rig.audio(1500)
        assert rig.started() == ["open Chrome"]
        assert rig.s.early_act is not None and rig.s.early_act.state == "instant"
        await rig.audio(1500)
        release = asyncio.create_task(rig.release())
        await rig.settle()
        assert rig.started() == ["open Chrome"], "the rest waits until the open is done"
        rig.instant_gate.set()
        await release
        await finish(rig)
        assert rig.started() == ["open Chrome", "go to pinterest and find cat pictures"]
        assert [i[1] for i in rig.instants] == ["Chrome"], "the open ran once"
        assert rig.brains[0].runs == ["go to pinterest and find cat pictures"]
        assert rig.s.early_act is None

    run(go())


def test_an_instant_open_with_nothing_after_it_starts_no_second_task(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT("open Chrome"), caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == ["open Chrome"]
        await rig.release()
        await finish(rig)
        assert rig.started() == ["open Chrome"] and rig.brains == []

    run(go())


def test_an_older_client_gets_no_early_open(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT("open Chrome"), caps=("open", "open.launch"))
        await rig.audio(2000)
        assert rig.starts == [], "that client wants a confirmed transcript before a spoken open"
        await rig.s.close()

    run(go())


def test_a_client_without_hold_authority_opens_on_the_final_once(monkeypatch):
    # A 0.2.5 Windows client grants the talk-key launch only on release: an early open would be refused there and
    # its final then swallowed. It gets no early open, and the final opens Chrome once, as a launch.
    async def go():
        rig = make_rig(monkeypatch, WordsSTT("open Chrome"), caps=("open", "open.launch", "open.launch.direct"))
        await rig.audio(2000)
        assert rig.starts == [], "no open before the release"
        assert rig.instants == []
        await rig.release()
        await finish(rig)
        assert rig.started() == ["open Chrome"]
        assert rig.instants == [("open", "Chrome", True)], "the final opened Chrome once"
        assert rig.brains == []

    run(go())


def test_an_early_open_carries_the_recording_it_came_from(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT("open Chrome"), caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == ["open Chrome"]
        rows = task_rows(rig)
        assert rows and all(r["data"].get("recording") == 1 for r in rows), rows
        await rig.release()
        await finish(rig)
        assert "talk_recording" not in rig.s.state, "forgotten at input.audio.end"

    run(go())


def test_a_queued_early_start_keeps_its_own_recording_number(monkeypatch):
    # Recording A's early start is queued, A is released and B is pressed before that start runs: A's task and its
    # launch open carry A's number (or none), never B's, so they can never spend B's hold authority.
    async def go():
        rig = make_rig(monkeypatch, WordsSTT("open Chrome"), caps=LAUNCH)
        gate = asyncio.Event()
        real = rig.s._early_start

        async def gated(act, candidate):
            await gate.wait()
            await real(act, candidate)

        monkeypatch.setattr(rig.s, "_early_start", gated)
        await rig.audio(1500)
        assert rig.s.early_act is not None and rig.s.early_act.state == "starting"
        rig.held = False
        rig.stt.total = rig.audio_bytes
        await rig.s.receive(json.dumps({"type": "input.audio.end", "data": {}}))
        await rig.audio(300)
        assert rig.s.state.get("talk_recording") == 2, "B is held now"
        gate.set()
        await rig.settle(40)
        rows = task_rows(rig)
        assert rows, "A's open started"
        assert all(r["data"].get("recording") in (1, None) for r in rows), rows
        assert 2 not in rig.s.task_recordings.values()
        await rig.release()
        async with asyncio.timeout(10):
            await finish(rig)

    run(go())


def test_a_client_that_names_no_recording_gets_no_early_open(monkeypatch):
    # `open.launch.early` but no talk_recording at the press: the client could not tie an early open to this
    # recording, so it waits for the release, and the final opens Chrome once, as a launch.
    async def go():
        rig = make_rig(monkeypatch, WordsSTT("open Chrome"), caps=LAUNCH)
        rig.talk_numbers = False
        await rig.audio(2000)
        assert rig.starts == [], "no open before the release"
        await rig.release()
        await finish(rig)
        assert rig.started() == ["open Chrome"]
        assert rig.instants == [("open", "Chrome", True)]
        assert all("recording" not in r["data"] for r in task_rows(rig))

    run(go())


def test_cloud_speech_is_not_called_for_partials(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, early="auto", stt_spec="openai:gpt-4o-mini-transcribe")
        await rig.audio(3000)
        assert rig.starts == [] and rig.s.early_act is None
        await rig.release()
        await finish(rig)
        assert len(rig.stt.calls) == 1
        assert rig.started() == [SENTENCE]

    run(go())


def test_a_dry_run_session_keeps_todays_behaviour(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, mode="dry-run")
        await rig.audio(3000)
        assert rig.starts == [] and rig.stt.calls == []
        await rig.s.close()

    run(go())


def test_a_busy_session_makes_no_partials(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.gate = asyncio.Event()
        await rig.s.start("do the first thing", user=True)
        assert rig.s.turn_busy()
        await rig.audio(3000)
        assert rig.stt.calls == [] and rig.s.early_act is None
        rig.gate.set()
        await finish(rig)

    run(go())


def test_a_question_window_makes_no_partials(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.s.followup_window = {"question_id": "q"}
        await rig.audio(3000)
        assert rig.stt.calls == [] and rig.s.early_act is None
        rig.s.followup_window = None
        await rig.s.close()

    run(go())


def test_a_start_in_flight_when_the_keys_are_released_is_not_doubled(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.slow_start = asyncio.Event()
        rig.gate = asyncio.Event()
        await rig.audio(1500)
        assert rig.started() == ["find cat"] and rig.s.early_act.state == "starting"
        await rig.audio(1500)
        release = asyncio.create_task(rig.release())
        await rig.settle()
        assert not release.done(), "the final waits for the start in flight"
        assert len(rig.starts) == 1
        rig.slow_start.set()
        await release
        assert len(rig.starts) == 1 and len(rig.brains) == 1
        assert [r for r, _ in rig.brains[0].amends] == [SENTENCE]
        rig.gate.set()
        await finish(rig)
        assert len(rig.starts) == 1

    run(go())


def test_a_failed_early_start_gives_the_whole_final_to_a_normal_task(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        calls = []
        real = rig.s.start

        async def start(text, **kw):
            calls.append(text)
            if len(calls) == 1:
                raise ValueError("busy")
            return await real(text, **kw)

        monkeypatch.setattr(rig.s, "start", start)
        await rig.audio(3000)
        assert calls == ["find cat"] and rig.s.early_act.state == "failed"
        await rig.release()
        await finish(rig)
        assert calls == ["find cat", SENTENCE]

    run(go())


def test_a_failed_early_run_gives_the_whole_final_to_a_normal_task(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.results[0] = RunResult("error", error="the model broke")
        await rig.audio(1500)
        await rig.settle()
        assert rig.started() == ["find cat"]
        assert rig.s.early_act is None and rig.s.current is None  # the run is over
        await rig.audio(1500)  # more of the same recording starts nothing again
        assert len(rig.starts) == 1
        await rig.release()
        await finish(rig)
        assert rig.started() == ["find cat", SENTENCE]
        assert rig.brains[1].runs == [SENTENCE]

    run(go())


def test_final_failure_leaves_the_early_task_running(monkeypatch):
    async def go():
        stt = WordsSTT()
        stt.fail_final = True
        rig = make_rig(monkeypatch, stt)
        await rig.audio(1500)  # the first run ends and plan() waits for the final
        assert rig.s.early_act is not None and rig.s.early_act.run_state == "holding"
        await rig.audio(1500)
        await rig.release()
        await finish(rig)
        assert [e["code"] for e in rig.ws.of("error")] == ["audio"]
        assert not rig.brains[0].cancelled and len(rig.brains) == 1
        assert [r["state"] for r in rig.ws.of("task.updated")][-1] == "done"
        assert rig.s.early_act is None

    run(go())


def test_a_spoken_stop_in_the_final_stops_the_early_task(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT(SENTENCE, final="stop"))
        rig.gate = asyncio.Event()
        await rig.audio(1500)
        job = rig.s.job
        await rig.audio(600)
        await rig.release()
        assert job.done() and rig.brains[0].cancelled and rig.brains[0].amends == []
        assert rig.s.early_act is None and len(rig.starts) == 1
        await rig.s.close()

    run(go())


def test_a_dropped_recording_ends_the_wait_but_not_the_task(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        await rig.audio(1500)
        assert rig.s.early_act is not None and rig.s.early_act.run_state == "holding"
        rig.s.drop_audio()  # invalid or too long: the recording is gone
        assert rig.s.early_act is None
        await finish(rig)
        assert not rig.brains[0].cancelled and len(rig.brains) == 1
        assert [r["state"] for r in rig.ws.of("task.updated")][-1] == "done"

    run(go())


def test_a_second_recording_gets_its_own_act(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT("find cat"))
        await rig.audio(1500)
        await rig.release()
        await finish(rig)
        assert rig.started() == ["find cat"]
        rig.audio_bytes = 0
        rig.stt.total = None
        await rig.audio(1500)
        assert rig.started() == ["find cat", "find cat"]
        await rig.release()
        await finish(rig)

    run(go())


def test_the_drop_of_another_kind_leaves_a_talk_act(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.gate = asyncio.Event()
        await rig.audio(1500)
        act = rig.s.early_act
        rig.s.early_act_drop("wake went off", kind="wake")
        assert rig.s.early_act is act
        rig.gate.set()
        await rig.audio(1500)
        await rig.release()
        await finish(rig)

    run(go())


def test_a_second_press_while_the_first_final_is_pending_does_not_lose_it(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.gate = asyncio.Event()
        rig.stt.hold_final = asyncio.Event()
        await rig.audio(1500)
        await rig.audio(1500)
        first = asyncio.create_task(rig.release())
        await rig.settle()
        # The keys go down and up again while the first final is still being transcribed.
        await rig.audio(300)
        await rig.s.receive(json.dumps({"type": "input.audio.end", "data": {}}))
        assert [e["code"] for e in rig.ws.of("error")] == ["audio_busy"]
        assert rig.s.early_act is not None
        rig.stt.hold_final.set()
        await first
        assert [r for r, _ in rig.brains[0].amends] == [SENTENCE]
        rig.gate.set()
        await finish(rig)

    run(go())


def test_the_next_request_is_not_taken_for_the_end_of_the_last_one(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.gate = asyncio.Event()
        await rig.audio(1500)
        await rig.audio(1500)
        await rig.release()
        assert len(rig.brains[0].amends) == 1
        # The task still runs; the person asks for something else.
        rig.audio_bytes = 0
        rig.stt.total = None
        rig.stt.words = "scroll down and click it".split()
        await rig.audio(2000)
        assert len(rig.starts) == 1, "nothing starts while a task runs"
        await rig.release()
        assert len(rig.brains[0].amends) == 1, "it is not an amendment of the running task"
        rig.gate.set()
        await finish(rig)

    run(go())


# ------------------------------------------------------------ one recording's lifecycle (Sol review of PR #105)


def test_stop_while_the_keys_are_held_discards_the_rest_of_that_recording(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.gate = asyncio.Event()
        await rig.audio(1500)
        assert rig.started() == ["find cat"]
        await rig.stop_like_esc_twice()
        calls = len(rig.stt.calls)
        await rig.audio(2000)  # the person keeps speaking after Esc, then lets go
        await rig.release()
        assert rig.started() == ["find cat"], "nothing of the stopped recording starts a task"
        assert len(rig.brains) == 1 and rig.s.current is None and rig.s.early_act is None
        assert rig.s.audio == bytearray()
        assert [e["code"] for e in rig.ws.of("error")] == ["audio_empty"]  # the release ends as an empty one
        assert len(rig.stt.calls) == calls, "nothing after Esc is transcribed"
        # The next press is a new recording and acts as usual.
        rig.gate.set()
        rig.audio_bytes = 0
        rig.stt.total = None
        await rig.audio(1500)
        assert rig.started() == ["find cat", "find cat"]
        await rig.release()
        await finish(rig)
        # (After Stop that task waits for a fresh frame, which this rig never sends: its final then takes
        # today's path, never a second early start.)
        assert rig.started()[:2] == ["find cat", "find cat"] and len(rig.starts) <= 3

    run(go())


def test_invalid_audio_while_the_early_start_is_queued_starts_nothing(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.slow_start = asyncio.Event()  # the start is queued, not dispatched yet
        await rig.audio(1500)
        assert rig.s.early_act is not None and rig.s.early_act.state == "starting"
        with pytest.raises(ValueError):
            await rig.s.receive(HEADER.pack(2, 0, rig.seq + 1) + b"\x00")  # odd length: invalid PCM16
        rig.slow_start.set()
        await rig.settle()
        assert rig.brains == [] and rig.s.current is None and rig.s.job is None
        assert not task_rows(rig)
        await rig.s.close()

    run(go())


def test_closing_while_the_early_start_is_queued_starts_nothing(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.slow_start = asyncio.Event()
        await rig.audio(1500)
        act = rig.s.early_act
        assert act is not None and act.state == "starting"
        await rig.s.close()
        rig.slow_start.set()
        await rig.settle()
        assert rig.brains == [] and rig.s.job is None
        assert act.starting.done()

    run(go())


def test_the_early_start_rechecks_its_act_before_it_dispatches(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.slow_start = asyncio.Event()
        await rig.audio(1500)
        act = rig.s.early_act
        # A start task that only begins after its act was dropped dispatches nothing.
        rig.s.early_act_drop("recording dropped")
        rig.slow_start.set()
        await rig.s._early_start(act, "find cat")
        await rig.settle()
        assert rig.brains == [] and rig.s.job is None
        await rig.s.close()

    run(go())


def test_a_timeout_while_holding_for_the_final_never_runs_the_prefix_again(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        await rig.audio(1500)
        assert rig.s.early_act is not None and rig.s.early_act.run_state == "holding"
        await out_of_time(rig)  # plan() times out while it holds for the final
        assert [e["code"] for e in rig.ws.of("error")] == ["timeout"]
        await rig.audio(1500)
        await rig.release()
        await finish(rig)
        assert SENTENCE not in rig.started(), "the whole utterance must not start again"
        assert rig.started() == ["find cat", "pictures on pinterest and save the best one"]
        assert all(SENTENCE not in b.runs for b in rig.brains)

    run(go())


def test_the_apps_transcript_after_a_failed_final_reaches_the_finished_prefix(monkeypatch):
    async def go():
        stt = WordsSTT()
        stt.fail_final = True
        rig = make_rig(monkeypatch, stt)
        await rig.audio(1500)  # the first run ends and plan() holds for the final
        await rig.audio(1500)
        await rig.release()
        errors = rig.ws.of("error")
        assert [e["code"] for e in errors] == ["audio"] and errors[0].get("speech_fallback") is True
        # The app transcribes its own copy on device and sends it (speech_fallback).
        await rig.s.receive(json.dumps({"type": "input.text.append", "data": {"text": SENTENCE, "spoken": True}}))
        await finish(rig)
        assert SENTENCE not in rig.started()
        assert rig.started() == ["find cat", "pictures on pinterest and save the best one"]

    run(go())


def test_the_apps_transcript_after_a_failed_final_reaches_the_running_prefix(monkeypatch):
    async def go():
        stt = WordsSTT()
        stt.fail_final = True
        rig = make_rig(monkeypatch, stt)
        rig.gate = asyncio.Event()  # the prefix still runs
        await rig.audio(1500)
        await rig.audio(1500)
        await rig.release()
        assert [e["code"] for e in rig.ws.of("error")] == ["audio"]
        await rig.s.receive(json.dumps({"type": "input.text.append", "data": {"text": SENTENCE, "spoken": True}}))
        assert rig.started() == ["find cat"]
        assert [r for r, _ in rig.brains[0].amends] == [SENTENCE]
        rig.gate.set()
        await finish(rig)
        assert rig.started() == ["find cat"] and len(rig.brains) == 1
        assert [e["code"] for e in rig.ws.of("error")] == ["audio"]

    run(go())


def test_no_app_transcript_after_a_failed_final_leaves_the_next_recording_free(monkeypatch):
    async def go():
        stt = WordsSTT("find cat")
        stt.fail_final = True
        rig = make_rig(monkeypatch, stt)
        await rig.audio(1500)
        await rig.release()  # no fallback transcript ever comes (this app has no on-device speech)
        await finish_jobs(rig)
        assert rig.s.current is None and not rig.s.turn_busy()
        stt.fail_final = False
        rig.audio_bytes = 0
        stt.total = None
        await rig.audio(1500)
        assert rig.started() == ["find cat", "find cat"], "the next press acts early again"
        await rig.release()
        await finish(rig)

    run(go())


def test_a_fresh_frame_failure_does_not_strand_the_recording(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        real_fresh = rig.s.fresh
        calls = []

        async def fresh(**kw):
            calls.append(kw)
            if len(calls) == 1:
                raise ValueError("waiting for a fresh frame")
            return await real_fresh(**kw)

        monkeypatch.setattr(rig.s, "fresh", fresh)
        await rig.audio(1500)
        await rig.settle()
        assert rig.started() == ["find cat"]
        assert rig.s.job.done() and rig.s.current is None
        assert rig.s.early_act is None, "the failed task's act must not outlive its plan()"
        await rig.audio(1500)
        await rig.release()
        await finish(rig)
        # The prefix never ran: the whole final is a normal task, as after any failed early run.
        assert rig.started() == ["find cat", SENTENCE]
        assert rig.brains[-1].runs == [SENTENCE]
        rig.audio_bytes = 0
        rig.stt.total = None
        await rig.audio(1500)
        assert rig.started()[-1] == "find cat", "the next recording can act early again"
        await rig.release()
        await finish(rig)

    run(go())


async def finish_jobs(rig):
    s = rig.s
    for job in (s.job, s.transcription):
        if job is not None and not job.done():
            await job
    await rig.settle()


def test_a_dangerous_rest_after_the_held_prefix_timed_out_runs_only_the_rest(monkeypatch):
    async def go():
        final = "find cat pictures and delete them all"
        rig = make_rig(monkeypatch, WordsSTT(final, final=final))
        await rig.audio(1500)
        assert rig.started() == ["find cat"]
        await out_of_time(rig)
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert rig.started() == ["find cat", "pictures and delete them all"], "the finished prefix never runs again"
        _, kw = rig.starts[1]
        assert "extra_hints" not in kw  # today's path: no early hint, the gate asks per action

    run(go())


# ---------------------------------------------------------------- final transcript review fixes


def count_stops(rig):
    calls = []
    real = rig.s.stop

    async def stop(*a, **kw):
        calls.append(1)
        return await real(*a, **kw)

    rig.s.stop = stop
    return calls


def test_a_stop_clause_after_an_instant_open_stops_instead_of_starting_a_task(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT(static="Open Chrome.", final="Open Chrome. Cancel."), caps=LAUNCH)
        stops = count_stops(rig)
        await rig.audio(1500)
        assert rig.started() == ["Open Chrome"]
        await rig.release()
        assert stops == [1]
        await finish(rig)
        assert rig.started() == ["Open Chrome"], "Cancel is not a task"
        assert rig.brains == [] and rig.s.early_act is None

    run(go())


def test_a_stop_clause_after_a_running_early_task_stops_it(monkeypatch):
    async def go():
        final = "find cat pictures and then stop"
        rig = make_rig(monkeypatch, WordsSTT(final, final=final))
        rig.gate = asyncio.Event()
        stops = count_stops(rig)
        await rig.audio(1500)
        assert rig.started() == ["find cat"]
        await rig.audio(900)
        await rig.release()
        assert stops == [1]
        await finish(rig)
        assert rig.brains[0].cancelled and rig.brains[0].amends == []
        assert len(rig.starts) == 1 and rig.s.early_act is None

    run(go())


def test_a_dangerous_final_is_not_waved_through_by_a_harmless_prefix(monkeypatch):
    async def go():
        started = "find the password manager"
        final = "find the password manager and delete its entries"
        rig = make_rig(monkeypatch, WordsSTT(static=started, final=final))
        rig.gate = asyncio.Event()
        await rig.audio(1500)
        assert rig.started() == [started], "the harmless lead starts early"
        await rig.audio(900)
        await rig.release()
        await finish(rig)
        first = rig.brains[0]
        assert first.cancelled and first.amends == []
        assert rig.started() == [started, final]
        assert "extra_hints" not in rig.starts[1][1]  # today's path: the gate asks per action

    run(go())


def test_a_dangerous_final_after_an_instant_open_takes_todays_path(monkeypatch):
    async def go():
        started = "open Password Manager"
        final = "open Password Manager and delete its entries"
        rig = make_rig(monkeypatch, WordsSTT(static=started, final=final), caps=LAUNCH)
        rig.instant_gate = asyncio.Event()
        await rig.audio(1500)
        assert rig.started() == [started]
        rig.instant_gate.set()
        await rig.audio(900)
        await rig.release()
        await finish(rig)
        assert rig.started() == [started, final]
        assert "extra_hints" not in rig.starts[1][1] and rig.brains[-1].runs == [final]

    run(go())


def test_an_extended_app_name_opens_the_right_app(monkeypatch):
    async def go():
        rig = make_rig(
            monkeypatch,
            WordsSTT(static="open Google Chrome", final="open Google Chrome Canary"),
            caps=LAUNCH,
        )
        await rig.audio(1500)
        assert rig.started() == ["open Google Chrome"]
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert rig.started() == ["open Google Chrome", "open Google Chrome Canary"]
        assert [i[1] for i in rig.instants] == ["Google Chrome", "Google Chrome Canary"]
        assert rig.brains == [], "no task called Canary"

    run(go())


def test_an_extended_app_name_before_more_words_still_opens_the_right_app(monkeypatch):
    async def go():
        rig = make_rig(
            monkeypatch,
            WordsSTT(static="open Google Chrome", final="open Google Chrome Canary and go to pinterest"),
            caps=LAUNCH,
        )
        await rig.audio(1500)
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert rig.started() == ["open Google Chrome", "open Google Chrome Canary and go to pinterest"]

    run(go())


@pytest.mark.parametrize(
    "final",
    ["find car photos on pinterest", "find cat pictures on pinterest and save the best one"],
)
def test_the_first_turn_of_a_task_still_waiting_for_a_frame_sees_the_final(monkeypatch, final):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT(SENTENCE, final=final))
        frame = asyncio.Event()

        async def fresh(*, allow_held=False):
            await frame.wait()

        monkeypatch.setattr(rig.s, "fresh", fresh)
        await rig.audio(1500)
        assert rig.started() == ["find cat"]
        assert rig.brains and rig.brains[0].runs == [], "the run has not begun: no fresh frame yet"
        await rig.audio(900)
        await rig.release()
        frame.set()
        await finish(rig)
        first = rig.brains[0]
        assert first.runs[0] == final, "the first request planned is the corrected one"
        assert len(rig.brains) == 1 and len(rig.starts) == 1

    run(go())


# ------------------------------------------------------------ lifecycle, round 2 (Sol re-review of PR #105)

END = json.dumps({"type": "input.audio.end", "data": {}})


class TwoRecordingsSTT(WordsSTT):
    """Recording A's final waits for a gate and then fails; recording B's final is another request."""

    def __init__(self):
        super().__init__(SENTENCE)
        self.a_len = self.b_len = None
        self.a_gate = asyncio.Event()
        self.b_text = "search dog videos on youtube"

    async def transcribe(self, pcm, rate):
        if self.a_len is not None and len(pcm) == self.a_len:
            self.calls.append(len(pcm))
            await self.a_gate.wait()
            raise RuntimeError("speech down")
        if self.b_len is not None and len(pcm) == self.b_len:
            self.calls.append(len(pcm))
            return self.b_text
        return await super().transcribe(pcm, rate)


def test_a_failed_first_transcript_never_swallows_the_next_recording(monkeypatch):
    async def go():
        stt = TwoRecordingsSTT()
        rig = make_rig(monkeypatch, stt)
        await rig.audio(1500)  # recording A: "find cat" runs and plan() holds for the final
        await rig.audio(1500)
        stt.a_len = rig.audio_bytes
        await rig.s.receive(END)
        await rig.settle()
        first = rig.s.transcription
        assert not first.done(), "A's final is still being transcribed"
        rig.audio_bytes = 0
        await rig.audio(1200)  # recording B starts meanwhile
        stt.b_len = rig.audio_bytes
        stt.a_gate.set()
        await first  # A's final fails after its prefix ran
        assert [e["code"] for e in rig.ws.of("error")] == ["audio"]
        await rig.settle()
        await rig.s.receive(END)  # B is released
        await rig.s.transcription
        await finish(rig)
        assert rig.started() == ["find cat", stt.b_text], "B is its own request, not a correction of A"
        _, kw = rig.starts[1]
        assert "private_hints" not in kw and "extra_hints" not in kw  # today's path

    run(go())


def test_a_timeout_while_the_final_waits_for_the_start_keeps_the_prefix_bound(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        await rig.audio(1500)
        act = rig.s.early_act
        assert act is not None and act.run_state == "holding"
        gate = asyncio.Event()
        act.starting = asyncio.create_task(gate.wait())  # the final has to wait for the start first
        await rig.audio(1500)
        release = asyncio.create_task(rig.release())
        await rig.settle()
        await out_of_time(rig)  # plan() times out while the final waits
        gate.set()
        await release
        await finish(rig)
        assert SENTENCE not in rig.started(), "the whole utterance must not start again"
        assert rig.started() == ["find cat", "pictures on pinterest and save the best one"]

    run(go())


def test_a_final_that_came_before_the_fresh_frame_failed_takes_todays_path(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        frame = asyncio.Event()
        calls = []

        async def fresh(*, allow_held=False):
            calls.append(allow_held)
            if len(calls) == 1:
                await frame.wait()
                raise ValueError("waiting for a fresh frame")

        monkeypatch.setattr(rig.s, "fresh", fresh)
        await rig.audio(1500)
        assert rig.started() == ["find cat"]
        await rig.audio(1500)
        await rig.release()  # the final arrives while the task still waits for its first frame
        assert rig.started() == ["find cat"]
        frame.set()  # ... and then that wait fails
        await asyncio.wait_for(rig.s.job, 5)
        for _ in range(200):
            if len(rig.starts) > 1:
                break
            await asyncio.sleep(0.01)
        await finish(rig)
        assert rig.started() == ["find cat", SENTENCE], "the final is not lost"
        assert rig.brains[-1].runs == [SENTENCE]

    run(go())


def test_close_cancels_the_queued_early_start_before_it_waits_for_warm_up(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        rig.slow_start = asyncio.Event()
        await rig.audio(1500)
        assert rig.s.early_act is not None and rig.s.early_act.state == "starting"
        warm_gate = asyncio.Event()

        async def warm():
            try:
                await asyncio.Event().wait()
            except asyncio.CancelledError:
                await warm_gate.wait()  # the provider takes a moment to let go
                raise

        rig.s.warming = asyncio.create_task(warm())
        await rig.settle()
        closing = asyncio.create_task(rig.s.close())
        await rig.settle()
        rig.slow_start.set()  # the queued start could run now, while close() waits for the warm-up
        await rig.settle()
        warm_gate.set()
        await closing
        assert rig.brains == [] and not task_rows(rig)

    run(go())


def test_a_late_correction_after_the_prefix_ended_runs_the_whole_final_with_a_hint(monkeypatch):
    async def go():
        final = "find car photos and save the best one"
        rig = make_rig(monkeypatch, WordsSTT(SENTENCE, final=final))
        await rig.audio(1500)
        assert rig.started() == ["find cat"]
        await out_of_time(rig)  # "find cat" ran; plan() timed out waiting for the final
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert rig.started() == ["find cat", final], "the correction is not dropped"
        _, kw = rig.starts[1]
        assert "extra_hints" not in kw
        (hint,) = kw["private_hints"]
        assert "'find cat'" in hint and "did it" in hint
        assert hint in rig.brains[-1].private_hints and hint in rig.brains[-1].hints

    run(go())


def test_one_dangerous_clause_aborts_the_early_task(monkeypatch):
    async def go():
        started = "find the password manager"
        final = "find the password manager and open its settings. Delete all entries."
        rig = make_rig(monkeypatch, WordsSTT(static=started, final=final))
        rig.gate = asyncio.Event()
        await rig.audio(1500)
        assert rig.started() == [started]
        await rig.audio(900)
        await rig.release()
        await finish(rig)
        assert rig.brains[0].cancelled and rig.brains[0].amends == []
        assert rig.started() == [started, final]
        assert "extra_hints" not in rig.starts[1][1]

    run(go())


def test_a_longer_app_name_the_launcher_does_not_know_is_still_a_correction(monkeypatch):
    async def go():
        started = "open Microsoft SQL Server"
        final = "open Microsoft SQL Server Management Studio"
        rig = make_rig(monkeypatch, WordsSTT(static=started, final=final), caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == [started]
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert rig.started() == [started, final], "no bare Management Studio task"

    run(go())


def test_the_same_url_does_not_open_twice(monkeypatch):
    async def go():
        rig = make_rig(
            monkeypatch,
            WordsSTT(static="open example.com", final="open example.com please"),
            caps=LAUNCH,
        )
        await rig.audio(1500)
        assert rig.started() == ["open example.com"]
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert [i[0] for i in rig.instants] == ["open"] and len(rig.instants) == 1
        assert rig.started()[0] == "open example.com" and all("open" not in t for t in rig.started()[1:])

    run(go())


def test_a_dot_inside_a_word_is_not_a_clause_break():
    from heffy.server.early_act import _clauses

    assert _clauses("open example.com please") == ["open example.com please"]
    assert _clauses("open report.pdf. Then stop") == ["open report.pdf", "stop"]


def test_a_stop_word_inside_quotes_is_text_not_a_stop(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT(static="open Chrome", final='open Chrome type "go, stop"'), caps=LAUNCH)
        stops = count_stops(rig)
        await rig.audio(1500)
        assert rig.started() == ["open Chrome"]
        await rig.audio(600)
        await rig.release()
        assert stops == []
        await finish(rig)
        assert len(rig.started()) == 2 and rig.started()[1].startswith('type "go, stop')

    run(go())


def test_a_stop_after_a_quote_still_stops():
    from heffy.server.early_act import _stops

    assert _stops('type "go, stop". Cancel.')
    assert _stops("type \u201cgo, stop\u201d and then stop")
    assert not _stops('type "go, stop"')
    assert not _stops("type \u201cgo, stop\u201d")


# ------------------------------------------------------------ lifecycle, round 3 (Sol re-review of PR #105)


def test_close_cancels_a_pending_final_before_it_waits_for_warm_up(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, early="off")  # no early act: the final would start the whole request
        rig.stt.hold_final = asyncio.Event()
        await rig.audio(1500)
        rig.stt.total = rig.audio_bytes
        await rig.s.receive(json.dumps({"type": "input.audio.end", "data": {}}))
        await rig.settle()
        assert rig.s.transcription is not None and not rig.s.transcription.done()
        warm_gate = asyncio.Event()

        async def warm():
            try:
                await asyncio.Event().wait()
            except asyncio.CancelledError:
                await warm_gate.wait()  # the provider takes a moment to let go
                raise

        rig.s.warming = asyncio.create_task(warm())
        await rig.settle()
        closing = asyncio.create_task(rig.s.close())
        await rig.settle()
        rig.stt.hold_final.set()  # the transcript lands while close() waits for the warm-up
        await rig.settle()
        warm_gate.set()
        await closing
        assert rig.starts == [] and rig.brains == [] and not task_rows(rig)

    run(go())


def spoken(rig):
    return [getattr(b, "spoken", False) for b in rig.brains]


def test_a_late_correction_and_a_rest_task_are_spoken_tasks(monkeypatch):
    async def go():
        final = "find car photos and save the best one"
        rig = make_rig(monkeypatch, WordsSTT(SENTENCE, final=final))
        await rig.audio(1500)
        await out_of_time(rig)
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert rig.started() == ["find cat", final]
        assert spoken(rig) == [True, True], "every brain started from what was said keeps it out of the log"

    run(go())


def test_a_final_that_came_before_the_task_deadline_hit_the_frame_wait_takes_todays_path(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch)
        calls = []

        async def fresh(*, allow_held=False):
            calls.append(allow_held)
            if len(calls) == 1:
                await asyncio.Event().wait()  # no frame ever comes: the task deadline ends the wait

        monkeypatch.setattr(rig.s, "fresh", fresh)
        await rig.audio(1500)
        assert rig.started() == ["find cat"]
        await rig.audio(600)
        await rig.release()  # the final arrives while the task still waits for its first frame
        await out_of_time(rig, "running")
        assert [e["code"] for e in rig.ws.of("error")] == ["timeout"]
        for _ in range(200):
            if len(rig.starts) > 1:
                break
            await asyncio.sleep(0.01)
        await finish(rig)
        assert len(rig.starts) == 2, "the final is not lost"
        final = rig.started()[1]
        assert final.startswith("find cat pictures") and rig.brains[-1].runs == [final]
        assert spoken(rig) == [True, True]

    run(go())


DICTATED = "zebra quartz marmalade"


def test_tasks_started_from_a_spoken_final_keep_its_words_out_of_the_session_log(tmp_path, monkeypatch):
    from heffy.providers.fake import FakeProvider
    from test_routines import app

    async def go():
        async with app(tmp_path, monkeypatch, enabled=False) as client:
            planner = FakeProvider(script=['done "ok"\n'] * 3)
            monkeypatch.setattr("heffy.server.session.get_provider", lambda *_: planner)
            s = client.session
            await s.start(DICTATED, user=True, voice=True)  # today's path for a spoken final
            await asyncio.wait_for(s.job, 4)
            await s._early_rest_task(DICTATED)  # the rest after an early task, the fresh-frame recovery
            await asyncio.wait_for(s.job, 4)
            hint = f"Part of this spoken request already ran. The person's complete request is {DICTATED!r}."
            await s._early_rest_task(DICTATED, hints=(hint,))  # a late correction
            await asyncio.wait_for(s.job, 4)
            assert len(planner.calls) == 3, "the model planned all three"
            log = open(s.telemetry.path, encoding="utf-8").read()
            assert "zebra" not in log and "marmalade" not in log
            assert "<speech: " in log

    run(go())


def test_a_bare_stop_word_after_an_open_stops_instead_of_opening_again(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT(static="open Chrome", final="Open Chrome stop"), caps=LAUNCH)
        stops = count_stops(rig)
        await rig.audio(1500)
        assert rig.started() == ["open Chrome"]
        await rig.release()
        assert stops == [1]
        await finish(rig)
        assert rig.started() == ["open Chrome"]

    run(go())


def test_a_quoted_title_of_courtesy_words_is_kept(monkeypatch):
    async def go():
        final = "Find the song \u201cThank You\u201d"
        rig = make_rig(monkeypatch, WordsSTT(static="Find the song", final=final))
        await rig.audio(1500)
        assert rig.started() == ["Find the song"]
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert [b.runs for b in rig.brains] == [["Find the song"], [final]], "the title reaches the task"

    run(go())


def test_quoted_text_keeps_its_quotes_and_words_in_the_rest():
    from heffy.audio.early_words import rest_after, trim_connective

    assert trim_connective("\u201cThank You\u201d") == "\u201cThank You\u201d"
    assert trim_connective('and type "go and" then') == 'type "go and"'
    assert rest_after("Find the song", "Find the song \u201cThank You\u201d") == "\u201cThank You\u201d"
    assert rest_after("open Chrome", 'open Chrome type "go, stop"') == 'type "go, stop"'
    assert rest_after("find x", 'find x "okay"') == '"okay"'


def test_a_quoted_stop_word_is_not_a_stop_even_when_it_is_the_whole_rest(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT(static="Find the song", final='Find the song "stop"'))
        stops = count_stops(rig)
        await rig.audio(1500)
        await rig.audio(600)
        await rig.release()
        assert stops == []
        await finish(rig)

    run(go())


def test_risk_clauses_are_split_outside_quotes_only():
    from heffy.server.early_act import _clauses, _dangerous_anywhere

    assert _clauses('search for "Files. Delete documents"') == ['search for "Files. Delete documents"']
    assert not _dangerous_anywhere('open Chrome and search for "Files. Delete documents"')
    assert _dangerous_anywhere('search for "files". Delete documents')


def test_a_quoted_payload_after_an_open_is_not_a_dangerous_clause(monkeypatch):
    async def go():
        final = 'open Chrome and search for "Files. Delete documents"'
        rig = make_rig(monkeypatch, WordsSTT(static="open Chrome", final=final), caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == ["open Chrome"]
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert len(rig.started()) == 2 and rig.started()[1].startswith('search for "Files. Delete documents')
        assert [i[0] for i in rig.instants] == ["open"], "the open ran once"

    run(go())


def test_a_follow_on_phrase_after_an_open_is_a_new_step_not_a_longer_name(monkeypatch):
    async def go():
        final = "Open Chrome followed by going to Pinterest"
        rig = make_rig(monkeypatch, WordsSTT(static="open Chrome", final=final), caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == ["open Chrome"]
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert rig.started() == ["open Chrome", "going to Pinterest"]
        assert [i[0] for i in rig.instants] == ["open"], "the open ran once"

    run(go())


# ---------------------------------------------------------------- final transcript review fixes, round 4


def test_ascii_single_quoted_titles_are_kept(monkeypatch):
    from heffy.audio.early_words import rest_after

    assert rest_after("Find the song", "Find the song 'Thank You'") == "'Thank You'"
    assert rest_after("Find the song", "Find the song 'Okay'") == "'Okay'"
    assert rest_after("Find the song", "Find the song don't stop me now") == "don't stop me now"

    async def go():
        final = "Find the song 'Thank You'"
        rig = make_rig(monkeypatch, WordsSTT(static="Find the song", final=final))
        await rig.audio(1500)
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert [b.runs for b in rig.brains] == [["Find the song"], [final]]

    run(go())


def test_a_quoted_conjunction_is_not_a_dangerous_split():
    from heffy.server.early_act import _dangerous_anywhere

    assert not _dangerous_anywhere('search for "Files and Delete documents"')
    assert not _dangerous_anywhere('search for "Files then Delete documents"')
    assert _dangerous_anywhere('search for "files" and delete documents')


def test_a_recognized_command_after_an_open_stays_whole(monkeypatch):
    async def go():
        rig = make_rig(monkeypatch, WordsSTT(static="open Chrome", final="Open Chrome then next tab"), caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == ["open Chrome"]
        await rig.audio(600)
        await rig.release()
        await finish(rig)
        assert rig.started() == ["open Chrome", "next tab"]

    run(go())


def test_a_stop_word_that_ends_a_noun_phrase_is_not_a_stop(monkeypatch):
    async def go():
        final = "Find the song Stop"
        rig = make_rig(monkeypatch, WordsSTT(static="Find the song", final=final))
        stops = count_stops(rig)
        await rig.audio(1500)
        await rig.audio(600)
        await rig.release()
        assert stops == []
        await finish(rig)
        assert [b.runs for b in rig.brains] == [["Find the song"], [final]]

    run(go())
