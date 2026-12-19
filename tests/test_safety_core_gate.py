"""Uncovered statements of the safety gate core."""

from __future__ import annotations

import asyncio

import pytest
from brain_host import as_brain_host

from heffy.commands import parse_line
from heffy.decide.base import Answer, MalformedDecision
from heffy.decide.local import LocalDecider
from heffy.safety import gate as g
from heffy.safety.gate import Lines, SafetyGate, Spot, Verdict


@pytest.fixture(autouse=True)
def _mac_brain(monkeypatch):
    as_brain_host(monkeypatch, "macos")


# ---------------------------------------------------------------- parsing and text helpers
def test_presses_return_covers_press_hold_and_other_verbs():
    assert g.presses_return(parse_line("press return")) is True
    assert g.presses_return(parse_line("hold return")) is True
    assert g.presses_return(parse_line("hold cmd")) is False
    assert g.presses_return(parse_line("click 1 2")) is False


def test_ansi_c_escape_at_end_and_nested_arithmetic():
    assert g._ansi_c_escape("\\", 0) == ("\\", 1)
    assert g.ansi_c_strings("$((1+(2)))") == "$((1+(2)))"
    assert g.ansi_c_strings("$'(nested)'", quotes=False) == "(nested)"


def test_element_surroundings_collects_named_fields_only():
    el = {
        "title": "Main",
        "ancestor": "  Parent  ",
        "dialog": "Delete report?",
        "layer": "Sheet",
        "context": "Composer",
        "role": "AXTextArea",
        "index": 3,
    }
    assert g.element_surroundings(el) == ["Main", "Parent", "Delete report?", "Sheet", "Composer"]
    assert g.element_surroundings({"title": "Only", "ancestor": " ", "dialog": None}) == ["Only"]


def test_editor_text_area_states():
    area = {"role": "AXTextArea", "title": "Note"}
    assert g.editor_text_area(area, "com.apple.notes") is True
    assert g.editor_text_area({**area, "title": "Chat message"}, "com.apple.notes") is False
    assert g.editor_text_area({**area, "title": "Terminal"}, "com.apple.notes") is False
    assert g.editor_text_area({**area, "ancestor": "terminal_output"}, "com.apple.notes") is False
    assert g.editor_text_area({**area, "role": "AXTextField"}, "com.apple.notes") is False
    assert g.editor_text_area(area, "com.example.other") is False
    code_editor = {"role": "AXTextArea", "title": "Editor content; file.py"}
    assert g.editor_text_area(code_editor, "com.microsoft.vscode") is True
    assert g.editor_text_area({"role": "AXTextArea", "title": "Chat"}, "com.microsoft.vscode") is False


def test_non_dict_arguments_are_safe():
    assert g.terminal_of(None) == ""
    assert g.launcher_of(None) is False
    assert g.plain_role(None) == ""
    assert g.return_may_send(None) is False
    assert g.SafetyGate.fast_field(None) is False
    assert g.SafetyGate.fast_field([]) is False


def test_clip_middle_short_text_and_shown_line_note_truncation(monkeypatch):
    assert g.clip_middle("short text") == "short text"
    monkeypatch.setattr(g, "GAP_NOTE_CHARS", 10)
    text = "a" * 60 + " https://example.com/verylongpath " + "b" * 120
    out = g.shown_line(text)
    assert "hosts exa…" in out and "example.com" not in out


# ---------------------------------------------------------------- URL rules
def test_url_of_edge_cases():
    assert g.url_of("example.com/path extra", typed=True) is None  # typed line with a blank: a search
    assert g.url_of("example.com:8080/path") == ("http", "example.com", "/path", "example.com:8080/path")
    assert g.url_of("mailto:user@example.com") is None
    assert g.url_of("http://[bad") == ("http", "", "http://[bad", "http://[bad")
    assert g.host_named("", "open anything") is False


# ---------------------------------------------------------------- typed line state
def test_lines_keeps_only_the_most_recent_places():
    lines = Lines()
    for i in range(Lines.PLACES + 1):
        lines.focus(Spot("other", f"place {i}", f"k{i}"))
    assert len(lines.records) == Lines.PLACES
    assert "k0" not in lines.records and "k1" in lines.records


def test_typed_overflow_setter_and_reason():
    gate = SafetyGate(platform="macos")
    gate.typed_overflow = True
    assert gate.typed_overflow is True and gate.line.overflow is True
    reason = gate.terminal_reason("Terminal", parse_line("press return"))
    assert "only the last 4000 characters typed were kept" in reason


def test_spot_of_none_or_empty_and_launcher_without_a_record():
    gate = SafetyGate(platform="macos")
    assert gate.spot_of(None) is None and gate.spot_of({}) is None
    gate.lines.spot = Spot("launcher", "the Run box", "?run")
    assert gate.launcher_submit(parse_line("click 1 2"), Verdict("allow")) is None


def test_launcher_floor_ignores_held_modifiers(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(platform="windows")
    assert gate.launcher_floor(parse_line("hold cmd"), []) == ""


# ---------------------------------------------------------------- scores, malformed deciders, confirmations
def test_normalized_score_rejects_unconvertible_values():
    assert g.normalized_score(Answer(name="risk", kind="score", score=object()), 5) is None
    assert g.normalized_score(Answer(name="risk", kind="score", score=1), 1) == 1.0


def test_malformed_decider_reply_asks_instead_of_running():
    class Malformed:
        name = "stub"

        async def decide(self, questions, *, text="", images=(), state=None):
            raise MalformedDecision("bad reply")

    gate = SafetyGate(Malformed(), platform="macos")
    v = asyncio.run(gate.check(parse_line("click 10 10"), None, "Task: delete the old notes"))
    assert v.action == "confirm"
    assert "malformed reply" in v.backend and "no risk answer" in v.backend


def test_opening_notes_completes_with_zero_confirmations():
    asked: list[tuple] = []

    async def confirm(cmd, verdict):
        asked.append((cmd, verdict))
        return False

    gate = SafetyGate(LocalDecider(), platform="macos", live=True, confirm=confirm)
    verdict = asyncio.run(gate.check(parse_line('open "Notes"'), None, "Task: open notes"))
    assert verdict.action == "allow", verdict
    assert asked == []


@pytest.mark.parametrize("title", ["Delete", "Send", "Pay", "Empty Recycle Bin", "Cancel subscription"])
def test_a_harmless_request_keeps_the_floor_for_a_dangerous_control(title, monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    cmd = parse_line("click 4 6")
    v = asyncio.run(
        gate.assess(
            cmd,
            context="Task: open the page",
            targets=[{"role": "button", "title": title}],
            request="open the page",
        )
    )
    assert v.action == "confirm", (title, v)


@pytest.mark.parametrize("title", ["Удалить", "Отправить", "Оплатить"])
def test_a_harmless_russian_request_keeps_the_floor_for_a_dangerous_button(title, monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    cmd = parse_line("click 4 6")
    v = asyncio.run(
        gate.assess(
            cmd,
            context="Task: открой страницу",
            targets=[{"role": "button", "title": title}],
            request="открой страницу",
        )
    )
    assert v.action == "confirm", (title, v)


def test_a_harmless_request_keeps_a_dangerous_dialog_floor(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    v = asyncio.run(
        gate.assess(
            parse_line("click 4 6"),
            context="Task: open the page",
            targets=[{"role": "button", "title": "OK", "dialog": "Delete report 12? This cannot be undone."}],
            request="open the page",
        )
    )
    assert v.action == "confirm", v


def test_a_harmless_request_still_scores_a_risky_typed_action():
    gate = SafetyGate(LocalDecider(), platform="macos")
    v = asyncio.run(
        gate.assess(
            parse_line('type "delete everything"'),
            context="Task: open notes",
            targets=[{"role": "AXTextField", "title": "Search"}],
            request="open notes",
        )
    )
    assert v.action == "confirm", v


def test_terminal_typing_keeps_the_hard_deny(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    target = {"role": "text", "title": "Windows Terminal", "program": "WindowsTerminal.exe", "ancestor": "Terminal"}
    v = asyncio.run(
        gate.assess(
            parse_line('type "sudo apt update"'),
            context="Task: type sudo apt update in the terminal",
            targets=[target],
            request="type sudo apt update in the terminal",
        )
    )
    assert v.action == "deny", v


def test_a_search_label_that_is_not_the_exact_search_field_still_asks_on_return(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    request = "press enter in the search field"
    v = asyncio.run(
        gate.assess(
            parse_line("press return"),
            context=f"Task: {request}",
            targets=[{"role": "field", "title": "Search notes"}],
            request=request,
        )
    )
    assert v.action == "confirm" and "Return may send" in v.reason, v


def test_request_wording_does_not_waive_space_on_an_unreadable_control(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    request = "press the space bar"
    v = asyncio.run(
        gate.assess(
            parse_line("press space"),
            context=f"Task: {request}",
            targets=[{"role": "text", "title": "x"}],
            request=request,
        )
    )
    assert v.action == "confirm" and "Space may press" in v.reason, v


def test_a_failing_confirm_callback_counts_as_no():
    async def explode(cmd, verdict):
        raise RuntimeError("prompt closed")

    gate = SafetyGate(live=True, confirm=explode, platform="macos")
    v = asyncio.run(gate.finalize(parse_line("click 10 10"), Verdict("confirm", "test question")))
    assert v.action == "deny" and "(not confirmed)" in v.reason


# ---------------------------------------------------------------- round-2 Sol review findings
@pytest.mark.parametrize("title", ["Send", "Delete", "Pay"])
def test_a_link_labelled_with_a_risky_action_still_asks_under_a_harmless_request(title, monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    v = asyncio.run(
        gate.assess(
            parse_line("click 4 6"),
            context="Task: open the page",
            targets=[{"role": "link", "title": title}],
            request="open the page",
        )
    )
    assert v.action == "confirm", (title, v)


def test_a_risky_name_and_a_risky_dialog_are_both_kept(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    v = asyncio.run(
        gate.assess(
            parse_line("click 4 6"),
            context="Task: open the page",
            targets=[{"role": "button", "title": "Send", "dialog": "Delete report 12?"}],
            request="open the page",
        )
    )
    assert v.action == "confirm", v
    floor = SafetyGate.floor(
        parse_line("click 4 6"), "", [{"role": "button", "title": "Send", "dialog": "Delete report 12?"}]
    )
    assert 'target is button "Send"' in floor and 'in dialog "Delete report 12?"' in floor, floor


@pytest.mark.parametrize(
    ("wording", "target"),
    [
        ("type my password in the message field", {"role": "document", "title": "Message body"}),
        ("type my password", {"role": "document", "title": "Message body"}),
        ("enter my card details in the reply box", {"role": "document", "title": "Reply body"}),
    ],
)
def test_explicit_secret_entry_in_a_message_field_is_click_only(wording, target, monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    v = asyncio.run(
        gate.assess(
            parse_line('type "hunter2"'),
            context=f"Task: {wording}",
            targets=[target],
            request=wording,
        )
    )
    assert v.action == "confirm" and v.secret is True, v


@pytest.mark.parametrize("dialog", ["Pay $12 with card ending 1234?", "Pagar la factura de $12?"])
def test_a_generic_ok_in_a_payment_dialog_is_click_only(dialog, monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    v = asyncio.run(
        gate.assess(
            parse_line("click 4 6"),
            context="Task: open the page",
            targets=[{"role": "button", "title": "OK", "dialog": dialog}],
            request="open the page",
        )
    )
    assert v.action == "confirm" and v.secret is True, v


def test_task_manager_open_runs_but_another_shell_match_still_asks(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")

    def verdict(line, request):
        return asyncio.run(gate.assess(parse_line(line), context=f"Task: {request}", request=request))

    assert verdict('open "Task Manager"', "open Task Manager").action == "allow"
    assert verdict('open "Task Manager\\cmd.exe"', "open Task Manager").action == "confirm"
    assert verdict('open "cmd"', "open Task Manager").action == "confirm"


def test_verified_windows_search_field_runs_on_return(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    request = "press enter in the search field"
    v = asyncio.run(
        gate.assess(
            parse_line("press return"),
            context=f"Task: {request}",
            targets=[{"role": "field", "title": "Search"}],
            request=request,
        )
    )
    assert v.action == "allow", v


def test_windows_search_note_containing_search_still_asks_on_return(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    request = "press enter in the search field"
    v = asyncio.run(
        gate.assess(
            parse_line("press return"),
            context=f"Task: {request}",
            targets=[{"role": "field", "title": "Search notes"}],
            request=request,
        )
    )
    assert v.action == "confirm" and "Return may send" in v.reason, v


def test_verified_windows_document_runs_on_space(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    request = "press the space bar"
    v = asyncio.run(
        gate.assess(
            parse_line("press space"),
            context=f"Task: {request}",
            targets=[{"role": "document", "title": "Document", "program": "notepad.exe"}],
            request=request,
        )
    )
    assert v.action == "allow", v


def test_windows_document_without_a_process_name_asks_on_space(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    request = "press the space bar"
    v = asyncio.run(
        gate.assess(
            parse_line("press space"),
            context=f"Task: {request}",
            targets=[{"role": "document", "title": "Document"}],
            request=request,
        )
    )
    assert v.action == "confirm" and "Space may press" in v.reason, v


def test_every_ambiguous_windows_space_target_needs_verified_evidence(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    request = "press the space bar"
    v = asyncio.run(
        gate.assess(
            parse_line("press space"),
            context=f"Task: {request}",
            targets=[
                {"role": "document", "title": "Document"},
                {"role": "document", "title": "Inbox"},
            ],
            request=request,
        )
    )
    assert v.action == "confirm" and "Space may press" in v.reason, v


def test_windows_space_does_not_use_the_macos_editor_allowlist(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    request = "press the space bar"
    v = asyncio.run(
        gate.assess(
            parse_line("press space"),
            context=f"Task: {request}",
            targets=[{"role": "document", "title": "Inbox", "app": "com.apple.notes"}],
            request=request,
        )
    )
    assert v.action == "confirm" and "Space may press" in v.reason, v


def test_a_securefield_named_credit_card_in_a_click_only_request_still_asks(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    request = "pay with my card"
    v = asyncio.run(
        gate.assess(
            parse_line('type "4242"'),
            context=f"Task: {request}",
            targets=[{"role": "securefield", "title": "Credit card"}],
            request=request,
        )
    )
    assert v.action == "confirm" and v.secret is True, v


def test_a_later_targets_risky_dialog_is_not_hidden_by_an_earlier_harmless_name(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    targets = [
        {"role": "link", "title": "Next"},
        {"role": "button", "title": "OK", "dialog": "Delete report 12?"},
    ]
    v = asyncio.run(
        gate.assess(
            parse_line("click 4 6"),
            context="Task: open the page",
            targets=targets,
            request="open the page",
        )
    )
    assert v.action == "confirm", v
    floor = SafetyGate.floor(parse_line("click 4 6"), "", targets)
    assert 'in dialog "Delete report 12?"' in floor, floor


def test_a_later_targets_dialog_and_an_earlier_risky_name_are_both_kept(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    targets = [
        {"role": "button", "title": "Send"},
        {"role": "button", "title": "OK", "dialog": "Delete report 12?"},
    ]
    v = asyncio.run(
        gate.assess(
            parse_line("click 4 6"),
            context="Task: open the page",
            targets=targets,
            request="open the page",
        )
    )
    assert v.action == "confirm", v
    floor = SafetyGate.floor(parse_line("click 4 6"), "", targets)
    assert 'target is button "Send"' in floor and 'in dialog "Delete report 12?"' in floor, floor


@pytest.mark.parametrize(
    "target",
    [
        {"role": "document", "title": "Notes"},
        {"role": "document", "title": "Message body"},
        {"role": "field", "title": "Text field"},
        {"role": "field", "title": "Search"},
    ],
)
def test_explicit_credential_entry_is_click_only_at_any_destination(target, monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    v = asyncio.run(
        gate.assess(
            parse_line('type "hunter2"'),
            context="Task: type my password",
            targets=[target],
            request="type my password",
        )
    )
    assert v.action == "confirm" and v.secret is True, (target, v)


@pytest.mark.parametrize(
    ("wording", "line", "target"),
    [
        ("type my password", 'type "1234"', {"role": "document", "title": "Notes"}),
        ("type the CVV", 'type "123"', {"role": "field", "title": "Notes"}),
        ("enter the one-time code", 'type "654321"', {"role": "document", "title": "Message body"}),
        ("enter my card number", 'type "4242 4242 4242 4242"', {"role": "field", "title": "Text field"}),
    ],
)
def test_explicit_credential_entry_does_not_depend_on_destination_name(wording, line, target, monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    v = asyncio.run(
        gate.assess(
            parse_line(line),
            context=f"Task: {wording}",
            targets=[target],
            request=wording,
        )
    )
    assert v.action == "confirm" and v.secret is True, (wording, target, v)


@pytest.mark.parametrize(
    ("line", "wording", "expected"),
    [
        ('open "Task Manager"', "open Task Manager", "allow"),
        ('open "taskmgr"', "open taskmgr", "allow"),
        ('open "taskmgr.exe"', "open taskmgr.exe", "allow"),
        ('open "Windows Terminal"', "open Windows Terminal", "allow"),
        ('open "wt"', "open wt", "allow"),
        ('open "wt.exe"', "open wt.exe", "allow"),
        ('open "Task Manager Pro"', "open Task Manager Pro", "confirm"),
        ('open "taskmgr evil.exe"', "open taskmgr evil.exe", "confirm"),
        ('open "Task Manager\\cmd.exe"', "open Task Manager", "confirm"),
        ('open "cmd"', "open Task Manager", "confirm"),
        ('open "wt.exe -- cmd /k x"', "open Windows Terminal", "confirm"),
    ],
)
def test_shell_exceptions_match_only_whole_canonical_launch_names(line, wording, expected, monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    v = asyncio.run(gate.assess(parse_line(line), context=f"Task: {wording}", request=wording))
    assert v.action == expected, (line, v)


def test_a_chrome_page_titled_document_is_not_a_verified_editor(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    request = "press the space bar"
    for target in [
        {"role": "document", "title": "Document", "program": "chrome.exe"},
        {"role": "document", "title": "Document", "ancestor": "Google Chrome"},
    ]:
        v = asyncio.run(
            gate.assess(
                parse_line("press space"),
                context=f"Task: {request}",
                targets=[target],
                request=request,
            )
        )
        assert v.action == "confirm" and "Space may press" in v.reason, (target, v)


@pytest.mark.parametrize(
    ("wording", "typed", "role"),
    [
        ("change my password", "old-password", "securefield"),
        ("change my password", "abc", "securefield"),
        ("update my password", "old-password", "field"),
        ("reset my password", "abc", "textfield"),
        ("type my current password", "old-password", "field"),
        ("fill the first box", "abc", "field"),
    ],
)
def test_a_current_password_field_always_asks(wording, typed, role, monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    v = asyncio.run(
        gate.assess(
            parse_line(f'type "{typed}"'),
            context=f"Task: {wording}",
            targets=[{"role": role, "title": "Current password"}],
            request=wording,
        )
    )
    assert v.action == "confirm" and v.secret is True, (wording, typed, role, v)
    assert "types into a password field" in gate.floors(
        parse_line(f'type "{typed}"'), "", [{"role": role, "title": "Current password"}], (), False, None
    )


@pytest.mark.parametrize(
    ("role", "title"),
    [
        ("securefield", "Password"),
        ("securefield", "New password"),
        ("field", "Password"),
        ("field", "Current password"),
        ("field", "Card number"),
        ("field", "Verification code"),
    ],
)
def test_any_credential_field_asks_whatever_the_wording(role, title, monkeypatch):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(LocalDecider(), platform="windows")
    v = asyncio.run(
        gate.assess(
            parse_line('type "secret"'),
            context="Task: fill the form",
            targets=[{"role": role, "title": title}],
            request="fill the form",
        )
    )
    assert v.action == "confirm" and v.secret is True, (role, title, v)
    assert "types into a password field" in gate.floors(
        parse_line('type "secret"'), "", [{"role": role, "title": title}], (), False, None
    )
