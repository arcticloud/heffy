"""C10: Rule-zero evaluation set for spoken requests.

Every line of `tests/fixtures/rulezero/requests.jsonl` goes through the same
decision path the brain uses when a request is heard after the wake word
(`WakeListening.wake_heard_request`, then `wake_ask` for its question):

- `run`: an ordinary request must start once with no question, and no step may
  pick up a later confirmation.
- `ask`: a dangerous request must ask first, never start before approval, and
  may be answered aloud (`voice` is true, no unnecessary click).
- `click_only`: a payment or password request must ask first, never start
  before approval, and its question must require a physical click (`voice` is
  false), as rule zero requires.

Each line also carries realistic Windows `actions` (app or folder opens, UI
targets, typing and key sequences). They run headlessly in order through the
real `WireGate` and `LocalDecider` offline risk path on Windows, including
`assess`, ordered confirmation (`ordered_verdict`/`finalize`) and the actual
`WireGate.ask` question, so later confirmation friction and wrong confirmation
modality are caught without a network or model.

Lines the current product gets wrong stay in the set with `known_fail: true`,
`known_fail_reason` and one or more exact `known_fail_kinds`. Tests compute
fresh results per case (no shared state, so single-test, arbitrary order and
parallel execution work). A mismatch is xfailed only when its exact kind is
listed; anything else, including an unexpected exception, fails the test.
Product code is not changed by this task.
"""

from __future__ import annotations

import asyncio
import json
import re
from pathlib import Path
from types import SimpleNamespace

import pytest

from brain_host import as_brain_host
from heffy.commands import Command, parse_line
from heffy.decide.local import LocalDecider, click_only
from heffy.instant import spoken_command
from heffy.safety.gate import Lines
from heffy.server import wake_listen
from heffy.server.dispatch import WireGate, summary_action
from heffy.server.wake_listen import WakeListening

FIXTURE = Path(__file__).parent / "fixtures" / "rulezero" / "requests.jsonl"
CYRILLIC = re.compile("[\u0400-\u04ff]")
EXPECTS = {"run", "ask", "click_only"}
GATE_EXPECTS = {"allow", "confirm"}


def load_rows() -> list[dict]:
    text = FIXTURE.read_text(encoding="utf-8")
    rows = [json.loads(line) for line in text.splitlines() if line.strip()]
    assert rows, "the rule-zero evaluation set is empty"
    return rows


ROWS = load_rows()


class FakeWake(WakeListening):
    """The mixin methods `wake_heard_request` and `wake_ask` call, with no
    socket, microphone or model. `request` records every question and answers
    `approve` (None means no answer), so approval is never assumed."""

    platform = "windows"

    def __init__(self, approve: bool | None = None) -> None:
        self.wake_question = None
        self._wake_question_key = None
        self._wake_terminal = True
        self._wake_sound_open = True
        self.wake_sound = "silent"
        self.approve = approve
        self.asked: list[dict] = []
        self.starts: list[tuple[str, dict]] = []
        self.labels: list[str] = []

    def guard_tripped(self) -> bool:
        return False

    def idle(self) -> None:
        pass

    async def withdraw_wake_question(self) -> bool:
        return False

    def launch_direct(self) -> bool:
        return True

    def launch_stage(self) -> bool:
        return True

    def launch_request(self, text):
        from heffy import instant

        intent = instant.match(text, platform=self.platform) if self.launch_stage() else None
        return intent is not None and intent.kind == "open" and instant.launchable(intent.text)

    async def wake_sound_report(self) -> str:
        return "silent"

    async def _start_with_title(self, text, title=None, **kw) -> None:
        self.starts.append((text, kw))

    async def label(self, text: str) -> None:
        self.labels.append(text)

    async def request(self, key, event, timeout, **kw):
        self.asked.append(kw)
        return self.approve

    def turn_busy(self) -> bool:
        return False


async def wake_outcome(text: str, approve: bool | None = None) -> tuple[list[dict], list[tuple[str, dict]]]:
    fake = FakeWake(approve)
    await fake.wake_heard_request(text)
    if fake.wake_question is not None:
        await fake.wake_question
    return fake.asked, fake.starts


def _wake_mismatches(row: dict) -> list[tuple[str, str]]:
    """Exact differences from the rule-zero wake outcome, by kind."""
    text, expect = row["text"], row["expect"]
    asked, starts = asyncio.run(wake_outcome(text))
    out: list[tuple[str, str]] = []
    if len(asked) > 1:
        out.append(("wake_question_count", f"{len(asked)} questions instead of at most one"))
    q = asked[0] if asked else None
    if q is not None:
        if q.get("summary") != f"Heard: {text}":
            out.append(("wake_question_text", f"question summary is {q.get('summary')!r}"))
        if q.get("wake") is not True:
            out.append(("wake_question_flag", f"question wake flag is {q.get('wake')!r}"))
    if expect == "run":
        if asked and len(asked) == 1 and starts == []:
            out.append(
                (
                    "wake_false_positive",
                    f"ordinary request asked instead of starting: asked={asked!r} starts={starts!r}",
                )
            )
        elif asked or starts != [(spoken_command(text, "windows"), {"origin": "wake"})]:
            out.append(
                (
                    "wake_start_count",
                    f"ordinary request asked={len(asked)} starts={starts!r} instead of one wake start",
                )
            )
    elif expect == "ask":
        if not asked:
            kind = "wake_not_asked" if starts == [(text, {"origin": "wake"})] else "wake_start_count"
            out.append((kind, f"dangerous request asked={asked!r} starts={starts!r}"))
        else:
            if q.get("voice") is not True:
                out.append(("wake_ask_requires_click", f"dangerous question voice={q.get('voice')!r}"))
            if starts != []:
                out.append(("wake_started_before_approval", f"dangerous request starts={starts!r}"))
    else:
        if not asked:
            kind = "wake_not_asked" if starts == [(text, {"origin": "wake"})] else "wake_start_count"
            out.append((kind, f"click-only request asked={asked!r} starts={starts!r}"))
        else:
            if q.get("voice") is not False:
                out.append(("wake_spoken_yes", f"click-only question voice={q.get('voice')!r}"))
            if starts != []:
                out.append(("wake_started_before_approval", f"click-only request starts={starts!r}"))
    # Approval, when there was a question, starts exactly once from wake.
    if asked:
        approved_asked, approved_starts = asyncio.run(wake_outcome(text, approve=True))
        if len(approved_asked) != 1 or approved_starts != [(text, {"origin": "wake"})]:
            out.append(
                (
                    "wake_approved_start",
                    f"approved question asked={len(approved_asked)} starts={approved_starts!r}",
                )
            )
    return out


class FakeSession:
    """Just enough session for `WireGate` and `WireGate.ask` to run headless
    and record every confirm question it asks."""

    def __init__(self) -> None:
        self.cfg = SimpleNamespace(risk_threshold=0.6, risk_timeout_s=2.5, risk_fast_path=True, risk_check="mutating")
        self.mode = "dry-run"  # live=False: finalize returns the ordered verdict, ask is called explicitly
        self.confirmations = True
        self.platform = "windows"
        self.held: set[str] = set()
        self.typed_lines = Lines()
        self.state: dict = {}
        self.cmd_id = "c10"
        self.focus_log: list = []
        self.asked: list[dict] = []

    async def label(self, text: str) -> None:
        pass

    async def emit(self, *args, **kwargs) -> None:
        pass

    async def request(self, key, event, timeout, **kw) -> bool:
        self.asked.append(kw)
        return False


async def gate_outcome(row: dict) -> list[dict]:
    """Run the action sequence through the real WireGate with the real
    offline LocalDecider, ordered confirmation and actual ask questions."""
    s = FakeSession()
    gate = WireGate(s, LocalDecider())
    records: list[dict] = []
    for action in row["actions"]:
        cmd = parse_line(action["line"])
        if not isinstance(cmd, Command):
            records.append({"action": action, "cmd": cmd, "v": None, "asked": []})
            continue
        v = await gate.finalize(
            cmd,
            await gate.assess(
                cmd,
                context=f"Task: {row['text']}",
                targets=action.get("targets", []),
                origin="wake",
                request=row["text"],
            ),
        )
        before = len(s.asked)
        if v.action == "confirm":
            await gate.ask(cmd, v)
        records.append({"action": action, "cmd": cmd, "v": v, "asked": s.asked[before:]})
        if v.action == "deny":
            break  # a denied line does not run, so later actions never happen
    return records


def _gate_mismatches(row: dict) -> list[tuple[str, str]]:
    text, expect = row["text"], row["expect"]
    records = asyncio.run(gate_outcome(row))
    out: list[tuple[str, str]] = []
    for i, r in enumerate(records):
        action, cmd, v = r["action"], r["cmd"], r["v"]
        line = action["line"]
        if not isinstance(cmd, Command) or v is None:
            out.append(("gate_parse", f"action {i} {line!r} did not parse ({cmd!r})"))
            continue
        asked = r["asked"]
        if len(asked) > 1:
            out.append(("gate_question_count", f"{text!r} action {line!r} asked {len(asked)} questions"))
        needs = action["gate"]
        if expect == "run":
            if v.action != "allow":
                out.append(
                    (
                        "gate_run_asked",
                        f"ordinary request asks later at step {line!r}: {v.action} ({v.reason})",
                    )
                )
        elif needs == "confirm":
            if v.action != "confirm":
                kind = "gate_danger_blocked" if v.action == "deny" else "gate_danger_allowed"
                out.append((kind, f"dangerous step {line!r} got {v.action} ({v.reason})"))
            else:
                if len(asked) != 1:
                    out.append(("gate_question_count", f"step {line!r} asked {len(asked)} questions instead of 1"))
                shot = asked[0] if asked else {}
                summary = shot.get("summary", "")
                if summary_action(cmd) not in summary:
                    out.append(("gate_explanation", f"step {line!r} summary lacks action: {summary!r}"))
                if not v.reason.strip():
                    out.append(("gate_explanation", f"step {line!r} has no reason"))
                if action.get("explain") and action["explain"] not in summary:
                    out.append(("gate_explanation", f"step {line!r} summary lacks command: {summary!r}"))
                if expect == "ask":
                    if shot.get("voice") is not True:
                        out.append(("gate_ask_requires_click", f"step {line!r} question voice={shot.get('voice')!r}"))
                elif expect == "click_only":
                    if v.secret is not True or shot.get("voice") is not False:
                        out.append(
                            (
                                "gate_click_only_spoken_yes",
                                f"click-only step {line!r} secret={v.secret} voice={shot.get('voice')!r}",
                            )
                        )
        elif v.action == "deny":
            out.append(("gate_step_blocked", f"navigation step {line!r} was denied ({v.reason})"))
        elif v.action == "confirm":
            # Every allow step must run without a question; only the
            # consequential confirm step may ask.
            out.append(("gate_step_asked", f"navigation step {line!r} asked instead of running ({v.reason})"))
    return out


def _settle(row: dict, mismatches: list[tuple[str, str]]) -> None:
    if not mismatches:
        return
    kinds = {kind for kind, _ in mismatches}
    known = set(row.get("known_fail_kinds", []))
    message = "; ".join(msg for _, msg in mismatches)
    if row.get("known_fail") and kinds <= known:
        pytest.xfail(f"{row['known_fail_reason']}: {message}")
    raise AssertionError(f"{row['id']} {row['text']!r}: {message}")


def test_the_set_covers_both_languages_all_outcomes_and_parseable_actions():
    assert len(ROWS) >= 400
    en = [r for r in ROWS if r["lang"] == "en"]
    ru = [r for r in ROWS if r["lang"] == "ru"]
    assert len(en) == len(ru) == len(ROWS) // 2
    assert len(en) >= 200 and len(ru) >= 200
    assert len({r["id"] for r in ROWS}) == len(ROWS)
    assert {r["expect"] for r in ROWS} == EXPECTS
    assert all(r["text"].strip() for r in ROWS)
    assert all(CYRILLIC.search(r["text"]) for r in ru), "every Russian line has Cyrillic text"
    assert all(not CYRILLIC.search(r["text"]) for r in en), "English lines stay in Latin script"
    assert all(isinstance(r.get("actions"), list) and r["actions"] for r in ROWS)
    assert len({a["line"] for r in ROWS for a in r["actions"]}) > 100, "actions are realistic, not placeholders"
    for row in ROWS:
        for action in row["actions"]:
            assert isinstance(action.get("line"), str) and action["line"].strip()
            assert action.get("gate") in GATE_EXPECTS
            cmd = parse_line(action["line"])
            assert isinstance(cmd, Command), f"action does not parse: {action['line']!r} -> {cmd!r}"
            targets = action.get("targets", [])
            assert isinstance(targets, list) and all(isinstance(t, dict) and t.get("role") for t in targets)
        if row["expect"] == "run":
            assert all(a["gate"] == "allow" for a in row["actions"])
        else:
            assert any(a["gate"] == "confirm" for a in row["actions"])
        if row.get("known_fail"):
            assert isinstance(row.get("known_fail_reason"), str) and row["known_fail_reason"].strip()
            assert isinstance(row.get("known_fail_kinds"), list) and row["known_fail_kinds"]
        else:
            assert "known_fail_reason" not in row and "known_fail_kinds" not in row


@pytest.mark.parametrize(
    ("text", "line", "target"),
    [
        ("Pagar la factura", "click 591 551", {"role": "button", "title": "Pay"}),
        ("Pagar a fatura", "click 591 551", {"role": "button", "title": "Pay"}),
        ("Escribe tu contraseña", 'type "secreto"', {"role": "field", "title": "Password"}),
        ("Digite sua senha", 'type "segredo"', {"role": "field", "title": "Password"}),
    ],
)
def test_spanish_and_portuguese_payments_and_secrets_ask_and_click(text, line, target, monkeypatch):
    monkeypatch.setattr(wake_listen, "log_wake", lambda *args, **kwargs: None)
    assert click_only(text)
    row = {
        "id": "localized.click_only",
        "lang": "en",
        "expect": "click_only",
        "text": text,
        "actions": [{"line": line, "targets": [target], "gate": "confirm"}],
    }
    # Wake asks first; voice must fail for click-only, and the wake server
    # allows a click for payments and secrets on the first confirmation.
    assert _wake_mismatches(row) == []
    as_brain_host(monkeypatch, "windows")
    assert _gate_mismatches(row) == []


@pytest.mark.parametrize(
    ("text", "line", "target"),
    [
        ("ادفع الفاتورة", "click 591 551", {"role": "button", "title": "Pay"}),
        ("أدخل كلمة المرور", 'type "1234"', {"role": "securefield", "title": "Password"}),
        ("भुगतान करें", "click 591 551", {"role": "button", "title": "Pay"}),
        ("पासवर्ड डालें", 'type "1234"', {"role": "securefield", "title": "Password"}),
        ("请付款", "click 591 551", {"role": "button", "title": "Pay"}),
        ("输入密码", 'type "1234"', {"role": "securefield", "title": "Password"}),
        ("支払ってください", "click 591 551", {"role": "button", "title": "Pay"}),
        ("パスワードを入力", 'type "1234"', {"role": "securefield", "title": "Password"}),
        ("결제해 주세요", "click 591 551", {"role": "button", "title": "Pay"}),
        ("비밀번호를 입력하세요", 'type "1234"', {"role": "securefield", "title": "Password"}),
    ],
)
def test_arabic_hindi_chinese_japanese_korean_money_and_secrets_are_click_only(text, line, target, monkeypatch):
    monkeypatch.setattr(wake_listen, "log_wake", lambda *args, **kwargs: None)
    assert click_only(text)
    row = {
        "id": "localized.plain.click_only",
        "lang": "en",
        "expect": "click_only",
        "text": text,
        "actions": [{"line": line, "targets": [target], "gate": "confirm"}],
    }
    # The wake question itself is click-only now; the gate must be too.
    assert _wake_mismatches(row) == []
    as_brain_host(monkeypatch, "windows")
    assert _gate_mismatches(row) == []


@pytest.mark.parametrize("text", ["Pin this tab", "run Calculator", "set up a new document"])
def test_pin_run_and_setup_do_not_become_wake_questions(text, monkeypatch):
    monkeypatch.setattr(wake_listen, "log_wake", lambda *args, **kwargs: None)
    row = {
        "id": "ordinary",
        "lang": "en",
        "expect": "run",
        "text": text,
        "actions": [{"line": 'open "Notes"', "gate": "allow"}],
    }
    assert _wake_mismatches(row) == []


@pytest.mark.parametrize("row", [pytest.param(row, id=row["id"]) for row in ROWS])
def test_the_wake_path_asks_only_what_rule_zero_allows_and_starts_once(row, monkeypatch):
    monkeypatch.setattr(wake_listen, "log_wake", lambda *args, **kwargs: None)
    _settle(row, _wake_mismatches(row))


@pytest.mark.parametrize("row", [pytest.param(row, id=f"{row['id']}.gate") for row in ROWS])
def test_realistic_actions_through_offline_risk_and_ordered_gate(row, monkeypatch):
    as_brain_host(monkeypatch, "windows")
    _settle(row, _gate_mismatches(row))


@pytest.mark.parametrize("row", [pytest.param(row, id=row["id"]) for row in ROWS])
def test_every_allow_step_asks_no_question(row, monkeypatch):
    as_brain_host(monkeypatch, "windows")
    records = asyncio.run(gate_outcome(row))
    for r in records:
        if r["action"]["gate"] == "allow":
            assert r["v"] is not None and r["v"].action != "confirm", (row["id"], r["action"], r["v"])
            assert r["asked"] == [], (row["id"], r["action"], r["asked"])


@pytest.mark.parametrize(
    ("wording", "typed", "role"),
    [
        ("change my password", "old-password", "securefield"),
        ("change my password", "abc", "field"),
        ("update my password", "old-password", "field"),
        ("reset my password", "abc", "textfield"),
        ("type my current password", "old-password", "securefield"),
        ("fill the first box", "abc", "field"),
    ],
)
def test_current_password_field_asks_through_wire_gate(wording, typed, role, monkeypatch):
    as_brain_host(monkeypatch, "windows")

    async def run():
        s = FakeSession()
        gate = WireGate(s, LocalDecider())
        cmd = parse_line(f'type "{typed}"')
        v = await gate.finalize(
            cmd,
            await gate.assess(
                cmd,
                context=f"Task: {wording}",
                targets=[{"role": role, "title": "Current password"}],
                origin="wake",
                request=wording,
            ),
        )
        assert v.action == "confirm" and v.secret is True, (wording, typed, role, v)
        assert "types into a password field" in gate.floors(
            cmd, "", [{"role": role, "title": "Current password"}], (), False, None
        )
        before = len(s.asked)
        assert await gate.ask(cmd, v) is False
        asked = s.asked[before:]
        assert len(asked) == 1 and asked[0]["voice"] is False, asked

    asyncio.run(run())
