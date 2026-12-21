"""The exactly-once ledger of task actions (issue #11).

- every action line the brain sends carries a durable, globally unique task id
  (the session's fresh UUID plus the task number) and a step id bound to that
  one Command;
- a duplicate planner emission is sent once; A, B, A are three steps; a
  distinct occurrence in a new turn gets a fresh id; a continuation after
  already_applied keeps its id;
- direct Live/MCP/Insert calls outside any task send no ids at all;
- a failed step (confirmed no-effect) is re-sent with `retry: true` across
  replanning and keeps both ids;
- an uncertain answer keeps the unresolved id, recovers in background and
  Drive alike, says the outcome is unknown (not "did not run"), and needs a
  frame the client stamped as captured after it had received the latest
  delivery attempt of that step (after_task / after_step / after_attempt,
  causal ordering, no clocks compared); a frame captured before the step (or
  before its latest attempt) or without the stamp never unlocks a repeat
  (fail closed), whatever its timestamps say, and after a lost
  acknowledgement the repeat keeps the SAME step id so the client ledger
  answers already_applied instead of running it twice;
- every delivery of a ledgered action carries an attempt number chosen by
  the brain (s1 attempt 1, s1 attempt 2, ...; a new step starts at 1);
- moves, releases and safety cleanup never carry a step id;
- consecutive identical authored routine steps (and el_type with different
  text) each get their own id.

No sockets beyond the brain's own loopback pipe, no models, no OS input.
"""

import asyncio
import json
from types import SimpleNamespace

import pytest

from heffy.capture.ring import FrameRing
from heffy.clock import SessionClock
from heffy.brain.loop import action_key
from heffy.commands import MUTATING, parse_line
from heffy.providers.fake import FakeProvider
from heffy.server.dispatch import RECOVERY_HINTS, WireSink, recoverable
from heffy.types import Frame

from brain_host import as_brain_host
from test_server import client, frame, send


@pytest.fixture(autouse=True)
def _own_acting_lock(tmp_path_factory, monkeypatch):
    """A live run takes the acting lock (safety/acting.py): each test gets
    its own, in the test's temporary folder, never the real home's."""
    from heffy.safety import acting

    path = tmp_path_factory.mktemp("acting") / acting.FILE_NAME
    monkeypatch.setattr(acting, "lock_path", lambda: path)


def cmd(line: str):
    parsed = parse_line(line, width=1280, height=800)
    assert parsed is not None and getattr(parsed, "verb", None), line
    return parsed


def sink(session_id="s_test", current=7):
    s = SimpleNamespace(clock=SessionClock(), id=session_id, current=current)
    return WireSink(s)


def test_step_ids_are_fresh_for_a_new_step_and_reused_for_a_duplicate():
    w = sink()
    click = cmd("click 4 6")
    again = cmd("click 4, 6")  # same action, written with a comma
    other = cmd("click 8 8")
    w.begin_turn(17)
    assert w.begin_step(click, 17) == "s1"
    assert click.step_id == "s1", "the id is bound to this command"
    # The same action again in this planner turn is the same step.
    assert w.begin_step(again, 17) == "s1"
    assert w.begin_step(other, 17) == "s2"
    # A new planner turn after an applied step is a distinct occurrence.
    w.steps["s1"] = "applied"
    w.begin_turn(18)
    assert w.begin_step(click, 18) == "s3"
    # A continuation after already_applied keeps the held id across turns.
    w.steps["s3"] = "applied"
    w.held_step_id = "s3"
    w.begin_turn(19)
    assert w.begin_step(click, 19) == "s3"
    # Another session is globally distinct: the task id carries the session id.
    assert w.ledger_task_id() == "s_test:7"
    assert w.ledger_task_id() != sink("s_other", 7).ledger_task_id()


def test_a_failed_step_is_retried_across_a_new_turn_with_the_same_ids():
    w = sink()
    click = cmd("click 4 6")
    w.begin_turn(17)
    sid = w.begin_step(click, 17)
    w.steps[sid] = "failed"
    # A new planner turn (after the failure interrupted the previous one)
    # keeps the same failed step, so execute sends the explicit retry flag.
    w.begin_turn(18)
    assert w.begin_step(click, 18) == sid
    assert w.steps[sid] == "failed"


def test_uncertain_keeps_its_id_on_the_old_frame_and_needs_a_fresh_capture():
    w = sink()
    click = cmd("click 4 6")
    w.begin_turn(17)
    sid = w.begin_step(click, 17)
    w.steps[sid] = "uncertain"
    w.uncertain_after_seq = 17
    w.uncertain_task = w.step_task
    w.uncertain_step = sid
    w.step_attempts[sid] = 1
    w.uncertain_attempt = 1
    # Same/pre-action frame: the unresolved id stays, so the line is skipped.
    w.begin_turn(17)
    assert w.begin_step(click, 17) == sid
    assert w.steps[sid] == "uncertain"
    # The Sol case for the client-uncertain new-id path: a frame captured 20 ms
    # BEFORE dispatch and delivered 50 ms late looks fresh to an old offset
    # conversion (captured + delivery = 30 ms after dispatch), but it carries
    # no causal stamp: the client had not received the step, so it never
    # unlocks a new id.
    stale = Frame(b"\xff\xd8jpeg", 64, 40, 100.05, meta={"client_ts": 100.0, "captured": 99.98})
    stale.seq = 18
    assert w.begin_step(click, 18, stale) == sid
    assert w.steps[sid] == "uncertain"
    # A stamp for another task, or an earlier step of this task, never unlocks.
    other_task = Frame(
        b"\xff\xd8jpeg", 64, 40, 100.1, meta={"after_task": "s_other:7", "after_step": sid, "after_attempt": 1}
    )
    other_task.seq = 19
    assert w.begin_step(click, 19, other_task) == sid
    earlier = Frame(
        b"\xff\xd8jpeg", 64, 40, 100.2, meta={"after_task": w.step_task, "after_step": "s0", "after_attempt": 1}
    )
    earlier.seq = 20
    assert w.begin_step(click, 20, earlier) == sid
    # A stamp without the attempt never unlocks (fail closed).
    no_attempt = Frame(b"\xff\xd8jpeg", 64, 40, 100.3, meta={"after_task": w.step_task, "after_step": sid})
    no_attempt.seq = 23
    assert w.begin_step(click, 23, no_attempt) == sid
    # A frame with no stamp and no capture metadata never unlocks either,
    # however late it arrives (fail closed).
    blind = Frame(b"\xff\xd8jpeg", 64, 40, 102.0)
    blind.seq = 21
    assert w.begin_step(click, 21, blind) == sid
    assert w.steps[sid] == "uncertain"
    # A frame the client stamped after it had received this step (attempt 1)
    # of this task makes a deliberate repeat a new step
    # (client-reported uncertain, not a lost ack).
    fresh = Frame(
        b"\xff\xd8jpeg", 64, 40, 100.5, meta={"after_task": w.step_task, "after_step": sid, "after_attempt": 1}
    )
    fresh.seq = 22
    w.begin_turn(18)
    assert w.begin_step(click, 22, fresh) != sid


def test_uncertain_recovery_waits_for_a_capture_after_dispatch_not_an_older_buffered_frame(monkeypatch):
    # Recovery after a client-reported uncertain result uses the client's
    # causal stamp only: a frame captured before the client received the
    # step never unlocks it, even when it arrives late with timestamps an old
    # clock-offset conversion would have placed after the dispatch.
    from heffy.clock import ActionTiming

    as_brain_host(monkeypatch, "macos")

    async def run():
        async with client("background", **app_create()) as (ws, s):
            s.current = 1
            b = s.brain(planning=True)
            b.task = "do it"
            b.cfg.app_response_timeout_s = 1.0
            f = s.ring.newest()
            sent = []

            async def fake_request(key, kind, timeout, **data):
                if kind == "computer.commands":
                    item = data["cmds"][0]
                    sent.append(item)
                    return {
                        "ok": True,
                        "at": 1.0,
                        "observed": {"via": "ledger", "status": "uncertain", "step_id": item.get("step_id")},
                    }
                return None

            s.request = fake_request
            click = cmd("click 4 6")
            timing = ActionTiming(1, 1, "click 4 6", f.t, 0, 0, 0, 0)
            work = asyncio.create_task(b._dispatch(click, timing, f))
            await asyncio.sleep(0.05)
            assert not work.done(), "recovery waits for a stamp at or after the uncertain step"
            task_id, step_id = sent[0]["task_id"], sent[0]["step_id"]
            assert sent[0]["attempt"] == 1
            # Sol case: frame captured 20 ms BEFORE dispatch, delivered 50 ms
            # late (the old conversion counted delivery delay as clock offset
            # and placed it 30 ms after dispatch). It carries no stamp (the
            # client had not received the step when the capture started), so
            # it must not unlock recovery or a repeat.
            now = s.clock.now()
            s.ring.push(Frame(b"\xff\xd8jpeg", 64, 40, now + 0.05, meta={"client_ts": now, "captured": now - 0.02}))
            await asyncio.sleep(0.1)
            # A frame stamped for another task never unlocks either.
            s.ring.push(
                Frame(
                    b"\xff\xd8jpeg",
                    64,
                    40,
                    s.clock.now(),
                    meta={"after_task": "s_other:1", "after_step": step_id, "after_attempt": 1},
                )
            )
            # An earlier step of the same task (< uncertain step) never unlocks.
            s.ring.push(
                Frame(
                    b"\xff\xd8jpeg",
                    64,
                    40,
                    s.clock.now(),
                    meta={"after_task": task_id, "after_step": "s0", "after_attempt": 1},
                )
            )
            # The same task and step but no attempt in the stamp never unlocks.
            s.ring.push(
                Frame(
                    b"\xff\xd8jpeg",
                    64,
                    40,
                    s.clock.now(),
                    meta={"after_task": task_id, "after_step": step_id},
                )
            )
            # A frame with no stamp never unlocks either.
            s.ring.push(Frame(b"\xff\xd8jpeg", 64, 40, s.clock.now()))
            await asyncio.sleep(0.05)
            assert not work.done(), "an unstamped, older or other-task frame never unlocks a repeat"
            assert "unknown outcome" not in "\n".join(b.feedback)
            # Only a frame stamped after receiving this step of this task unlocks.
            await asyncio.sleep(0.02)
            s.ring.push(
                Frame(
                    b"\xff\xd8jpeg",
                    64,
                    40,
                    s.clock.now(),
                    meta={"after_task": task_id, "after_step": step_id, "after_attempt": 1},
                )
            )
            await asyncio.wait_for(work, 2)
            text = "\n".join(b.feedback)
            assert "unknown outcome" in text and "did not run" not in text, text

    asyncio.run(run())


def test_lost_ack_with_a_buffered_pre_dispatch_frame_never_repeats(monkeypatch):
    # A lost acknowledgement leaves the step uncertain. The Sol case on the
    # lost-ack same-id path: a frame captured 20 ms BEFORE dispatch and
    # delivered 50 ms late would look fresh to the old clock-offset
    # conversion (delivery delay counted as offset). It has no causal stamp,
    # so it must not unlock recovery or a same-id repeat.
    from heffy.clock import ActionTiming

    as_brain_host(monkeypatch, "macos")

    async def run():
        async with client("background", **app_create()) as (ws, s):
            s.current = 1
            b = s.brain(planning=True)
            b.task = "do it"
            b.cfg.app_response_timeout_s = 1.0
            f = s.ring.newest()
            sent = []

            async def fake_request(key, kind, timeout, **data):
                if kind == "computer.commands":
                    sent.append(data["cmds"][0])
                    return None  # the acknowledgement is lost
                return None

            s.request = fake_request
            click = cmd("click 4 6")
            timing = ActionTiming(1, 1, "click 4 6", f.t, 0, 0, 0, 0)
            work = asyncio.create_task(b._dispatch(click, timing, f))
            await asyncio.sleep(0.05)
            assert not work.done()
            assert b.executor.dispatch_t is not None
            task_id, step_id = sent[0]["task_id"], sent[0]["step_id"]
            dispatched = b.executor.dispatch_t
            # Captured 20 ms before dispatch, delivered 50 ms late: old offset
            # math put it 30 ms after dispatch, and it carries no stamp (the
            # client had not received the step when its capture started).
            stale = Frame(
                b"\xff\xd8jpeg",
                64,
                40,
                dispatched + 0.05,
                meta={"client_ts": dispatched, "captured": dispatched - 0.02},
            )
            s.ring.push(stale)
            await asyncio.sleep(0.15)
            assert not work.done(), "a stamp-less pre-dispatch capture must not unlock recovery"
            assert "unknown outcome" not in "\n".join(b.feedback)
            assert len(sent) == 1
            assert b.executor.steps[click.step_id] == "uncertain"
            # No repeat under a new id either: the unresolved id stays.
            again = cmd("click 4 6")
            assert b.executor.begin_step(again, stale.seq, stale) == click.step_id
            assert b.executor.steps[click.step_id] == "uncertain"
            assert b.executor.uncertain_task == task_id and b.executor.uncertain_step == step_id
            work.cancel()
            await asyncio.gather(work, return_exceptions=True)

    asyncio.run(run())


def test_lost_ack_with_a_fresh_post_dispatch_frame_recovers_with_the_same_step_id(monkeypatch):
    # Lost acknowledgement, then a frame the client stamped after receiving
    # the step (after_task / after_step): recovery proceeds and the repeat
    # keeps the SAME step id, so the client ledger answers already_applied
    # instead of clicking twice.
    from heffy.clock import ActionTiming

    as_brain_host(monkeypatch, "macos")

    async def run():
        async with client("background", **app_create()) as (ws, s):
            s.current = 1
            b = s.brain(planning=True)
            b.task = "do it"
            b.cfg.app_response_timeout_s = 1.0
            f = s.ring.newest()
            sent = []

            async def fake_request(key, kind, timeout, **data):
                if kind == "computer.commands":
                    item = data["cmds"][0]
                    sent.append(item)
                    if len(sent) == 1:
                        return None  # the acknowledgement is lost
                    return {
                        "ok": True,
                        "at": 1.0,
                        "observed": {"via": "ledger", "status": "already_applied", "step_id": item.get("step_id")},
                    }
                return None

            s.request = fake_request
            click = cmd("click 4 6")
            timing = ActionTiming(1, 1, "click 4 6", f.t, 0, 0, 0, 0)
            work = asyncio.create_task(b._dispatch(click, timing, f))
            await asyncio.sleep(0.05)
            assert not work.done(), "recovery waits for a frame stamped at or after the uncertain step"
            first_task, first_id = sent[0]["task_id"], sent[0]["step_id"]
            assert first_id == "s1" and "retry" not in sent[0]
            assert sent[0]["attempt"] == 1
            # A frame stamped after the client had received s1 of this task
            # unlocks recovery (timestamps are irrelevant).
            fresh = Frame(
                b"\xff\xd8jpeg",
                64,
                40,
                s.clock.now(),
                meta={"after_task": first_task, "after_step": first_id, "after_attempt": 1},
            )
            s.ring.push(fresh)
            await asyncio.wait_for(work, 2)
            text = "\n".join(b.feedback)
            assert "unknown outcome" in text and "did not run" not in text, text
            assert b.executor.steps[first_id] == "uncertain"
            # The next planner turn repeats the same click on the stamped capture.
            b.interrupted.clear()
            b._refused_turn = False
            again = cmd("click 4 6")
            timing2 = ActionTiming(2, 1, "click 4 6", fresh.t, 0, 0, 0, 0)
            await asyncio.wait_for(b._dispatch(again, timing2, fresh), 5)
            assert len(sent) == 2, sent
            assert sent[1]["step_id"] == sent[0]["step_id"] == first_id, (
                "recovery proceeds with the SAME step id",
                sent,
            )
            assert sent[1]["attempt"] == 2, "the same-id recovery delivery is attempt 2"
            assert "retry" not in sent[1], "the repeat is not a retry; same id relies on the client ledger"
            assert b.executor.steps[first_id] == "applied"

    asyncio.run(run())


def test_a_pre_retry_frame_never_unlocks_recovery_after_a_partially_applied_retry():
    # Fix round 5 (Sol simulation): s1 fails with no effect (attempt 1), the
    # planner retries s1 (retry: true, attempt 2) and that retry is partially
    # applied. A frame captured after the client received attempt 1 but
    # before the retry carries after_attempt 1: it must NOT unlock recovery
    # and must NOT dispatch a new step s2. Only a frame stamped with the
    # retry's attempt 2 unlocks recovery, and then the repeat is a new s2.
    async def run():
        sent = []
        replies = iter(
            [
                {"ok": False, "error": "background_focus: focus was refused"},
                {"ok": False, "error": "partially_applied: typing stopped after a prefix was posted"},
                {"ok": True},
            ]
        )

        async def request(cmd_id, event, timeout, *, cmds):
            sent.extend(cmds)
            return next(replies)

        async def label(text):
            pass

        time = 100.0
        ring = FrameRing()
        session = SimpleNamespace(
            clock=SimpleNamespace(now=lambda: time),
            id="session",
            current=7,
            local=False,
            mode="background",
            ring=ring,
            cmd_id="c1",
            validate_mode=lambda mode: None,
            frame_hold=lambda frame: None,
            request=request,
            label=label,
            acted=[],
            action_times=[],
        )
        sink = WireSink(session)

        def command():
            return parse_line('type "hello"', width=1280, height=800)

        initial = ring.push(Frame(b"", 1280, 800, 99.95))
        first = command()
        sink.begin_turn(initial.seq)
        step = sink.begin_step(first, initial.seq, initial)
        assert (await sink.execute(first, initial)).error.startswith("background_focus")
        assert sent[0]["step_id"] == "s1" and sent[0]["attempt"] == 1

        time = 100.10
        # Captured after the FIRST attempt was received, before the retry.
        prior = ring.push(
            Frame(
                b"",
                1280,
                800,
                100.08,
                meta={
                    "after_task": sink.ledger_task_id(),
                    "after_step": step,
                    "after_attempt": 1,
                    "captured": 100.07,
                    "client_ts": 100.08,
                },
            )
        )
        second = command()
        sink.begin_turn(prior.seq)
        assert sink.begin_step(second, prior.seq, prior) == step
        session.cmd_id = "c2"
        assert (await sink.execute(second, prior)).error.startswith("ledger_uncertain")
        assert sent[1]["step_id"] == step and sent[1]["retry"] is True and sent[1]["attempt"] == 2
        assert sink.uncertain_task == sink.ledger_task_id()
        assert sink.uncertain_step == step and sink.uncertain_attempt == 2

        # The pre-retry capture (attempt 1) is below the latest dispatched
        # attempt 2: recovery does not unlock.
        assert (
            await ring.wait_after_step(sink.uncertain_task, sink.uncertain_step, sink.uncertain_attempt, 0.05) is None
        )
        sink.begin_turn(prior.seq)
        third = command()
        # On that old capture the repeat keeps the unresolved id and stays
        # uncertain: no new step s2 is allocated or dispatched.
        assert sink.begin_step(third, prior.seq, prior) == step
        assert sink.steps[step] == "uncertain"
        assert third.step_id == step
        assert len(sent) == 2, "nothing more was dispatched on the pre-retry frame"

        # A capture the client stamped after receiving the retry (attempt 2)
        # unlocks recovery, and the deliberate repeat is a new step s2.
        retried = ring.push(
            Frame(
                b"",
                1280,
                800,
                100.12,
                meta={
                    "after_task": sink.ledger_task_id(),
                    "after_step": step,
                    "after_attempt": 2,
                    "captured": 100.11,
                    "client_ts": 100.12,
                },
            )
        )
        accepted = await ring.wait_after_step(sink.uncertain_task, sink.uncertain_step, sink.uncertain_attempt, 0.05)
        assert accepted is retried
        time = 100.20
        sink.begin_turn(retried.seq)
        third = command()
        assert sink.begin_step(third, retried.seq, retried) == "s2"
        assert third.step_id == "s2"
        session.cmd_id = "c3"
        assert (await sink.execute(third, retried)).error is None
        assert [(item["step_id"], item.get("retry", False), item["attempt"]) for item in sent] == [
            ("s1", False, 1),
            ("s1", True, 2),
            ("s2", False, 1),
        ]

    asyncio.run(run())


def test_a_frame_without_capture_time_never_unlocks_recovery_and_keeps_the_step_uncertain(monkeypatch):
    # Fail closed: no causal stamp (after_step of the same task) means no
    # evidence the screen was seen after the step was received. Timestamps,
    # even fresh-looking ones, never substitute for the stamp. The wait runs
    # to its deadline, then the step stays uncertain and is never repeated
    # under a new id.
    from heffy.clock import ActionTiming

    as_brain_host(monkeypatch, "macos")

    w = sink()
    click = cmd("click 4 6")
    w.begin_turn(17)
    sid = w.begin_step(click, 17)
    w.steps[sid] = "uncertain"
    w.uncertain_task = w.step_task
    w.uncertain_step = sid
    blind = Frame(b"\xff\xd8jpeg", 64, 40, 200.0, meta={"client_ts": 100.0, "captured": 199.0})
    blind.seq = 99
    assert w.begin_step(click, 99, blind) == sid
    assert w.steps[sid] == "uncertain"

    async def run():
        async with client("background", **app_create()) as (ws, s):
            s.current = 1
            b = s.brain(planning=True)
            b.task = "do it"
            b.cfg.app_response_timeout_s = 1.0
            f = s.ring.newest()
            sent = []

            async def fake_request(key, kind, timeout, **data):
                if kind == "computer.commands":
                    sent.append(data["cmds"][0])
                    return None  # lost acknowledgement
                return None

            s.request = fake_request
            c = cmd("click 4 6")
            timing = ActionTiming(1, 1, "click 4 6", f.t, 0, 0, 0, 0)
            work = asyncio.create_task(b._dispatch(c, timing, f))
            await asyncio.sleep(0.05)
            # Frames arrive after the dispatch with fresh capture timestamps
            # but no causal stamp: they never unlock recovery.
            no_stamp = s.ring.push(
                Frame(b"\xff\xd8jpeg", 64, 40, s.clock.now(), meta={"client_ts": 1.0, "captured": 100.0})
            )
            await asyncio.sleep(0.2)
            assert not work.done(), "a frame without the causal stamp must keep waiting"
            # Wait until the deadline: still no repeat, step stays uncertain.
            await asyncio.wait_for(work, 3)
            assert b.killswitch.stopped
            assert "no fresh frame after an uncertain step" in (b.killswitch.reason or "")
            assert len(sent) == 1
            assert b.executor.steps[c.step_id] == "uncertain"
            again = cmd("click 4 6")
            assert b.executor.begin_step(again, no_stamp.seq, no_stamp) == c.step_id
            assert b.executor.steps[c.step_id] == "uncertain"

    asyncio.run(run())


def test_authored_routine_steps_each_get_their_own_id():
    # A saved routine (or an instant raw batch) is not a planner turn: two
    # consecutive identical authored scrolls are two steps, never a duplicate.
    w = sink()
    first = cmd("scroll 640 360 0 3")
    second = cmd("scroll 640 360 0 3")
    one = w.begin_step(first, 17)
    w.steps[one] = "applied"
    # Even when a planner continuation left this id held for already_applied,
    # an authored step never reuses it: the second scroll gets its own id.
    w.held_step_id = one
    two = w.begin_step(second, 18)
    assert one != two and second.step_id == two
    # The same holds for the wire task channel: both reach the wire.
    assert one and two


def test_el_type_with_different_text_makes_distinct_steps():
    class Table:
        table = "t1"

        def get(self, n):
            return {"role": "field", "title": "Name", "enabled": True, "x": 1, "y": 2, "w": 30, "h": 10}

    table = Table()
    a = parse_line('type #1 "Ann"', width=1280, height=800, elements=table)
    b = parse_line('type #1 "Bob"', width=1280, height=800, elements=table)
    assert action_key(a) != action_key(b)
    w = sink()
    w.begin_turn(17)
    one = w.begin_step(a, 17)
    two = w.begin_step(b, 17)
    assert one != two
    assert w.steps[one] == "planned" and w.steps[two] == "planned"


def test_two_element_insertions_with_different_text_are_both_sent_and_run_once(monkeypatch):
    # End to end: the planner emits two insertions into the same field with
    # different text; the keys differ, both lines reach the client with
    # distinct step ids and both are inserted exactly once.
    as_brain_host(monkeypatch, "macos")
    send_script(monkeypatch, Scripted(['type #1 "Ann"\ntype #1 "Bob"\n', 'done "ok"']))
    field = dict(n=1, role="AXTextField", placeholder="Name", id="name-field", x=4, y=10, w=80, h=16)
    payload = dict(table="t1", frame_seq=17, frame=[128, 96], elements=[field])

    async def run():
        create = app_create()
        create["capabilities"] = ["ax.query", "ax.elements"]
        async with client("background", **create) as (ws, s):
            await send(ws, "ax.elements", **payload)
            await asyncio.sleep(0.05)
            lines = await finish(ws, s)
            inserts = [l for l in lines if l["line"].startswith("type #1")]
            assert [l["line"] for l in inserts] == ['type #1 "Ann"', 'type #1 "Bob"'], lines
            assert all(l["step_id"] for l in inserts)
            assert inserts[0]["step_id"] != inserts[1]["step_id"], inserts
            assert inserts[0]["task_id"] == inserts[1]["task_id"]
            assert [a[2] for a in s.acted if a[1] == "el_type"] == ['type #1 "Ann"', 'type #1 "Bob"']
            assert len([a for a in s.acted if a[1] == "el_type"]) == 2

    asyncio.run(run())


def test_moves_and_releases_are_never_ledgered_action_lines():
    assert "move" not in MUTATING and "release" not in MUTATING
    w = sink()
    w.begin_turn(17)
    click = cmd("click 4 6")
    sid = w.begin_step(click, 17)
    w.steps[sid] = "applied"
    # A later move/release is a different command and is never given the
    # click's id by begin_step (the loop only calls it for MUTATING lines).
    move = cmd("move 4 6")
    assert move.step_id is None
    assert "move" not in MUTATING


def test_uncertain_and_not_retried_answers_recover_in_every_mode():
    for error in ("ledger_uncertain", "ledger_not_retried"):
        hint = recoverable(f"{error}: ...", "background")
        assert hint == RECOVERY_HINTS[error], error
        # Never stopping outright in Drive: these are recoverable there too.
        assert recoverable(f"{error}: ...", "drive") == RECOVERY_HINTS[error]
    # Ordinary refusals keep the old background/dry-run rule.
    assert recoverable("stale_target", "drive") is None


class Scripted(FakeProvider):
    """One planner turn streams its turn's lines; every turn after the last
    listed one says done."""

    def __init__(self, turns: list[str]):
        super().__init__(script="")
        self.turns = turns

    async def stream(self, *a, **kw):
        self.calls.append({"messages": a, "images": 0})
        turn = min(len(self.calls) - 1, len(self.turns) - 1)
        yield self.turns[turn]


def send_script(monkeypatch, script):
    monkeypatch.setattr("heffy.server.session.get_provider", lambda *_: script)


def line_info(c):
    return dict(
        line=c["line"],
        step_id=c.get("step_id"),
        task_id=c.get("task_id"),
        retry=c.get("retry"),
        attempt=c.get("attempt"),
        cmd_id=c["cmd_id"],
    )


async def finish(ws, s, respond=None):
    """Ack every command until the task ends. `respond(info, n)` returns
    {"ok", "error", "observed", "fresh_frame"}. Returns the lines the brain
    sent, in order."""
    await send(ws, "input.text.append", text="do it")
    lines = []
    while True:
        raw = await asyncio.wait_for(ws.recv(), 15)
        ev = json.loads(raw)
        if ev["type"] == "computer.commands":
            c = ev["data"]["cmds"][0]
            info = line_info(c)
            lines.append(info)
            spec = respond(info, len(lines)) if respond else {}
            result = dict(
                cmd_id=c["cmd_id"],
                at=1,
                ok=spec.get("ok", True),
                observed=spec.get("observed"),
            )
            if spec.get("error") is not None:
                result["error"] = spec["error"]
            await send(ws, "computer.command.results", results=[result])
            if spec.get("fresh_frame") is not None:
                await asyncio.sleep(0.02)
                seq = spec["fresh_frame"]
                await ws.send(frame(seq))
                # The client stamps the frame with the highest step it had
                # received before the capture started (same task id): causal
                # ordering, never a clock comparison.
                await send(
                    ws,
                    "media.frame.meta",
                    seq=seq,
                    display=7,
                    captured=0.5,
                    after_task=info["task_id"],
                    after_step=info["step_id"],
                    after_attempt=info["attempt"],
                )
        elif ev["type"] == "task.updated" and ev["data"].get("state") == "done":
            return lines


def app_create():
    return dict(platform="macos", target_app="FixtureApp", capture="app")


def test_a_repeated_step_is_sent_once(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    send_script(monkeypatch, Scripted(["click 4 6\nclick 4 6\n", 'done "ok"']))

    async def run():
        async with client("background", **app_create()) as (ws, s):
            lines = await finish(ws, s)
            assert lines[0]["line"] == "click 4 6" and lines[0]["step_id"] == "s1", lines[:2]
            assert lines[0]["attempt"] == 1, "the first delivery of a step is attempt 1"
            # Durable, globally unique task id (session id + task number), not
            # a number that restarts with the brain. The task number starts at
            # a random process-wide block base plus one, so it is positive and
            # need not be 1.
            assert isinstance(lines[0]["task_id"], str) and lines[0]["task_id"].startswith("s_")
            _, _, number = lines[0]["task_id"].rpartition(":")
            assert number.isdigit() and int(number) > 0, lines[0]["task_id"]
            assert lines[0]["retry"] is None
            clicks = [l for l in lines if l["line"] == "click 4 6"]
            assert [c["step_id"] for c in clicks] == ["s1"], lines
            assert len(s.acted) == 1, s.acted

    asyncio.run(run())


def test_task_ids_never_collide_across_brain_restarts(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    seen = []

    async def one():
        send_script(monkeypatch, Scripted(["click 4 6\n", 'done "ok"']))
        async with client("background", **app_create()) as (ws, s):
            seen.extend(await finish(ws, s))

    asyncio.run(one())
    asyncio.run(one())
    ids = [l["task_id"] for l in seen if l["line"].startswith("click")]
    assert len(ids) == 2 and ids[0] != ids[1], ids


def test_a_b_a_are_three_steps_and_run_three_times(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    send_script(monkeypatch, Scripted(["click 4 6\nclick 8 8\nclick 4 6\n", 'done "ok"']))

    async def run():
        async with client("background", **app_create()) as (ws, s):
            lines = await finish(ws, s)
            clicks = [l for l in lines if l["line"].startswith("click")]
            assert len(clicks) == 3, lines
            assert len({l["step_id"] for l in clicks}) == 3, clicks
            assert len({l["task_id"] for l in clicks}) == 1
            assert len(s.acted) == 3

    asyncio.run(run())


def test_a_distinct_occurrence_in_the_next_turn_gets_a_fresh_id(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    send_script(monkeypatch, Scripted(["click 4 6\n", "click 4 6\n", 'done "ok"']))

    async def run():
        async with client("background", **app_create()) as (ws, s):
            lines = await finish(ws, s)
            clicks = [l for l in lines if l["line"] == "click 4 6"]
            assert len(clicks) == 2, lines
            assert clicks[0]["step_id"] != clicks[1]["step_id"], clicks
            assert clicks[0]["task_id"] == clicks[1]["task_id"]
            assert len(s.acted) == 2

    asyncio.run(run())


def test_an_already_applied_answer_stops_the_step_within_and_across_turns(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    send_script(monkeypatch, Scripted(["click 4 6\nclick 4 6\n", "click 4 6\n", 'done "ok"']))

    async def run():
        async with client("background", **app_create()) as (ws, s):

            def respond(info, n):
                if info["line"] == "click 4 6":
                    return {"observed": {"via": "ledger", "status": "already_applied", "step_id": info["step_id"]}}
                return {}

            lines = await finish(ws, s, respond)
            clicks = [l for l in lines if l["line"] == "click 4 6"]
            # One command only: the duplicate in the turn and the re-emission
            # after already_applied in the next turn never get a new id or run.
            assert [c["step_id"] for c in clicks] == ["s1"], lines
            assert len(s.acted) == 1

    asyncio.run(run())


def test_a_failed_step_is_resent_with_retry_and_the_same_ids(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    send_script(monkeypatch, Scripted(["click 4 6\n", "click 4 6\n", 'done "ok"']))

    async def run():
        async with client("background", **app_create()) as (ws, s):

            def respond(info, n):
                if n == 1:
                    # Confirmed no-effect failure from the client.
                    return {"ok": False, "error": "element_disabled"}
                return {}

            lines = await finish(ws, s, respond)
            clicks = [l for l in lines if l["line"] == "click 4 6"]
            assert len(clicks) == 2, lines
            first, second = clicks
            assert first["step_id"] == second["step_id"] == "s1"
            assert first["task_id"] == second["task_id"]
            assert first["retry"] is None, "the first send is not a retry"
            assert second["retry"] is True, "the explicit retry keeps both ids and sets retry"
            assert first["attempt"] == 1 and second["attempt"] == 2, "every delivery is numbered"
            assert len(s.acted) == 1, "only the retried send succeeded"

    asyncio.run(run())


@pytest.mark.parametrize("mode", ["background", "drive"])
def test_uncertain_recovers_in_either_mode_and_needs_a_fresh_capture(monkeypatch, mode):
    as_brain_host(monkeypatch, "macos")
    monkeypatch.setenv("OPENROUTER_API_KEY", "test-key")
    send_script(monkeypatch, Scripted(["click 4 6\n", 'done "ok"']))

    async def run():
        create = app_create()
        create["confirmations"] = False
        if mode == "drive":
            create["drive_consent"] = True
        async with client(mode, **create) as (ws, s):
            if mode == "drive":
                s.cfg.provider = "openrouter:test/planner"
            await send(ws, "input.text.append", text="do it")
            first = None
            seen = []
            while first is None:
                ev = json.loads(await asyncio.wait_for(ws.recv(), 5))
                seen.append(ev)
                if ev["type"] == "computer.commands":
                    first = ev["data"]["cmds"][0]
                elif ev["type"] == "error" or (
                    ev["type"] == "task.updated" and ev["data"].get("state") in ("done", "stopped")
                ):
                    raise AssertionError(f"no command: {seen}")
            await send(
                ws,
                "computer.command.results",
                results=[
                    dict(
                        cmd_id=first["cmd_id"],
                        at=1,
                        ok=True,
                        observed={"via": "ledger", "status": "uncertain", "step_id": first["step_id"]},
                    )
                ],
            )
            assert first["attempt"] == 1
            # No fresh capture yet: the run must wait, neither ending nor
            # re-sending a new step on the pre-action frame.
            await asyncio.sleep(0.35)
            assert not s.job.done(), "the run waits for a fresh capture"
            # A frame captured before the client received the step (no causal
            # stamp), even with fresh-looking timestamps, never unlocks it.
            await ws.send(frame(18))
            await send(ws, "media.frame.meta", seq=18, display=7, captured=0.5)
            await asyncio.sleep(0.1)
            assert not s.job.done(), "a frame without the after_step stamp never unlocks"
            await asyncio.sleep(0.02)
            await ws.send(frame(19))
            # A capture the client stamped after receiving this step of this
            # task unlocks recovery.
            await send(
                ws,
                "media.frame.meta",
                seq=19,
                display=7,
                captured=0.5,
                after_task=first["task_id"],
                after_step=first["step_id"],
                after_attempt=first["attempt"],
            )
            state = None
            while state is None:
                ev = json.loads(await asyncio.wait_for(ws.recv(), 5))
                if ev["type"] == "computer.commands":
                    c = ev["data"]["cmds"][0]
                    assert not c["line"].startswith("click"), f"an uncertain step was re-sent: {c}"
                    await send(ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=True)])
                elif ev["type"] == "task.updated" and ev["data"].get("state") in ("done", "stopped"):
                    state = ev["data"]["state"]
            assert state == "done", f"uncertain recovered in {mode}, got {state}"

    asyncio.run(run())


def test_uncertain_repeat_after_a_fresh_capture_is_a_new_step(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    send_script(monkeypatch, Scripted(["click 4 6\n", "click 4 6\n", 'done "ok"']))

    async def run():
        async with client("background", **app_create()) as (ws, s):

            def respond(info, n):
                if n == 1:
                    return {
                        "observed": {"via": "ledger", "status": "uncertain", "step_id": info["step_id"]},
                        "fresh_frame": 18,
                    }
                return {}

            lines = await finish(ws, s, respond)
            clicks = [l for l in lines if l["line"] == "click 4 6"]
            assert len(clicks) == 2, lines
            assert clicks[0]["step_id"] != clicks[1]["step_id"], clicks
            assert clicks[0]["task_id"] == clicks[1]["task_id"]
            assert clicks[0]["attempt"] == clicks[1]["attempt"] == 1, "a new step starts at attempt 1"
            assert len(s.acted) == 1, "the uncertain send is not repeated under its old id"

    asyncio.run(run())


def test_uncertain_feedback_does_not_say_the_action_did_not_run(monkeypatch):
    as_brain_host(monkeypatch, "macos")

    async def run():
        async with client("background", **app_create()) as (ws, s):
            sent = []

            async def fake_request(key, kind, timeout, **data):
                if kind == "computer.commands":
                    item = data["cmds"][0]
                    sent.append(item)
                    # A capture the client stamped after receiving this step
                    # of this task is waiting when the uncertain answer returns.
                    s.ring.push(
                        Frame(
                            b"\xff\xd8jpeg",
                            64,
                            40,
                            s.clock.now() + 0.05,
                            meta={
                                "after_task": item["task_id"],
                                "after_step": item["step_id"],
                                "after_attempt": item["attempt"],
                            },
                        )
                    )
                    return {"ok": True, "at": 1.0, "observed": {"via": "ledger", "status": "uncertain"}}
                return None  # acknowledgement lost

            s.request = fake_request
            b = s.brain(planning=True)
            b.task = "do it"
            s.current = 1  # a task is active; its ledger task id is sent
            cmd_line = cmd("click 4 6")
            from heffy.clock import ActionTiming
            from heffy.types import Frame

            # Feed one frame so the ring has one (its seq is the ring's next).
            f = s.ring.push(Frame(b"\xff\xd8jpeg", 64, 40, s.clock.now()))
            t = ActionTiming(1, 1, "click 4 6", f.t, 0, 0, 0, 0)
            await b._dispatch(cmd_line, t, f)
            text = "\n".join(b.feedback)
            assert "unknown outcome" in text and "did not run" not in text, (
                text,
                b.confirmed,
                [(t.command, t.extra) for t in b.timings],
                sent,
            )

    asyncio.run(run())


def test_direct_live_and_mcp_calls_send_no_ledger_ids(monkeypatch):
    as_brain_host(monkeypatch, "macos")

    async def run():
        async with client("background", **app_create()) as (ws, s):
            work = asyncio.create_task(s.call("act", lines=["click 4 6"]))
            c = None
            while c is None:
                ev = json.loads(await asyncio.wait_for(ws.recv(), 5))
                if ev["type"] == "computer.commands":
                    c = ev["data"]["cmds"][0]
            assert "task_id" not in c and "step_id" not in c and "retry" not in c, c
            await send(ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=True)])
            await work
            assert "click 4 6 (ok)" in await work

    asyncio.run(run())


def test_reading_its_own_scan_is_not_sent_with_ids_either(monkeypatch):
    # An older brain behaviour stays: commands without a task id are not
    # ledgered, and no step id is invented for them.
    as_brain_host(monkeypatch, "macos")

    async def run():
        async with client("dry-run", **app_create()) as (ws, s):
            s.current = None
            b = s.brain(model=Scripted(["click 4 6\n"]), planning=True)
            assert b.executor.ledger_task_id() is None
            c = cmd("click 4 6")
            b.executor.begin_turn(1)
            assert b.executor.begin_step(c, 1) is None
            assert c.step_id is None

    asyncio.run(run())
