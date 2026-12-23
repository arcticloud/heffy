"""Per-run bridge from the streaming planner to an acknowledging client."""

import base64
import math
import unicodedata
import uuid
from contextlib import suppress
from dataclasses import replace
from io import BytesIO

from PIL import Image
from .. import draw, voice_latency
from ..act.quartz import DryRunBackend
from ..act.executor import Executor, ExecResult
from ..brain.loop import STOPPED_BEFORE_SEND, Brain, action_key
from ..capture.ring import frame_after_step
from ..clock import ActionTiming
from ..decide.local import _INVISIBLE, LocalDecider
from ..commands import (
    COORD_VERBS,
    ELEMENT_REF_VERBS,
    GUIDE_VERBS,
    MUTATING,
    Command,
    element_text,
    format_command,
    parse_line,
    wire_line,
)
from ..elements import _clean_text
from ..platforms import resolve_platform
from ..act.keys import normalize_key
from ..safety.gate import URL_REASONS, MODIFIER_KEYS, SafetyGate, _unside, shown_line, visible
from ..tasks.routines import Recording


def target(cmd, frame):
    if cmd.verb in ELEMENT_REF_VERBS:
        el = cmd.args["element"]
        return dict(x=el["x"] + el["w"] // 2, y=el["y"] + el["h"] // 2, display=frame.meta.get("display", 0))
    if cmd.verb not in COORD_VERBS:
        return None
    a = cmd.args
    return dict(
        x=a.get("x", a.get("x1")),
        y=a.get("y", a.get("y1")),
        display=frame.meta.get("display", 0),
    )


CLIPBOARD_NOTICE = "I copied a picture to your clipboard. It replaced what you had copied before."

# Windows Drive types one character per SendInput call with a 15 ms pause
# (keys.rs TYPE_GAP_MS, public #939, #1129): 1,000 characters take about 15 s,
# inside the 30 s the brain waits for a command. A longer line is refused here
# before it gets a command id, and the model is told to split it.
WINDOWS_DRIVE_TYPE_CHARS = 1_000


def type_too_long(cmd: Command, mode: str, platform: str | None) -> str | None:
    """The refusal for a Windows Drive `type` line over
    WINDOWS_DRIVE_TYPE_CHARS characters, else None."""
    if cmd.verb != "type" or mode != "drive" or resolve_platform(platform) != "windows":
        return None
    n = len(cmd.args.get("text", ""))
    if n <= WINDOWS_DRIVE_TYPE_CHARS:
        return None
    return (
        f"type of {n} characters refused: Windows Drive types at most {WINDOWS_DRIVE_TYPE_CHARS} "
        f"characters in one type line. Nothing was typed. Split the text into type lines of at most "
        f"{WINDOWS_DRIVE_TYPE_CHARS} characters each."
    )


def crop_png(frame, a):
    """`copy X Y W H`: that region of `frame` as a base64 PNG with its size,
    clipped to the frame, or None when nothing of it is inside."""
    try:
        img = Image.open(BytesIO(frame.jpeg))
        box = (max(0, a["x"]), max(0, a["y"]), min(img.width, a["x"] + a["w"]), min(img.height, a["y"] + a["h"]))
        if box[2] - box[0] < 2 or box[3] - box[1] < 2:
            return None
        crop = img.crop(box).convert("RGB")
        buf = BytesIO()
        crop.save(buf, "PNG")
    except Exception:
        return None
    return dict(png=base64.b64encode(buf.getvalue()).decode("ascii"), width=crop.width, height=crop.height)


# Coordinate lines that post no input and read the turn's own frame (the
# brain crops inspect's zoom from it before the client runs the line): a
# screen that changed since cannot make them act on the wrong thing.
READS_ITS_FRAME = frozenset({"inspect"})

# S8: a hard limit on how old the newest screenshot may be when a line that
# acts on what is on screen goes out, whatever the client reports. While a
# task runs the Windows client sends a frame every second (driver.rs
# FRAME_EVERY) and the macOS app at least every second (Capture.swift
# heartbeat, an unchanged frame too); 3 s is three of those, so a slow grab
# or upload does not hold a line back. Older means the client stopped
# sending the screen (a failed grab, a hung app, a hidden password field it
# cannot place) and the line would act on an old picture. The line waits up
# to FRAME_WAIT_S for a fresh frame, then the usual stale check compares it
# with the frame the line was planned on; with none, the line is not sent
# and the run stops and names the cause. A client that reports frames_held
# gets the hold handling instead (frame_hold, frames_held_max_s). Dry-run
# posts no input, so it is not held back.
FRAME_MAX_AGE_S = 3.0
FRAME_WAIT_S = 10.0
# Lines whose effect depends on what is on screen: pointer actions (where
# they land), keys and typing (where focus is). Element lines are re-read by
# the client before it acts; `release` always goes out.
SCREEN_DEPENDENT = frozenset({"click", "double", "drag", "scroll", "move", "press", "type", "hold"})
FRAME_TOO_OLD = "frame_too_old"


# B2 review, N12: how old the picture is, not only the frame. A frame that
# re-sends an earlier capture (session._note_capture) is as old as the frame
# that first carried it, and a frame the client sent long after it captured
# the pixels is older by that delay (client clock, so a client can only make
# a frame look older, never fresher than its arrival). At most
# CAPTURE_DELAY_MAX_S is added.
CAPTURE_DELAY_MAX_S = 60.0


def frame_age(f, now: float) -> float:
    age = now - f.meta.get("picture_t", f.t)
    ts, cap = f.meta.get("client_ts"), f.meta.get("captured")
    if isinstance(ts, (int, float)) and isinstance(cap, (int, float)):
        age += min(max(ts - cap, 0.0), CAPTURE_DELAY_MAX_S)
    return age


def frame_too_old_reason(age: float | None) -> str:
    if age is None:
        return "stopped: the app has sent no screenshot, so Heffy could not see where the next step would act"
    return (
        f"stopped: the app has sent no new screenshot for {age:.0f} s, so Heffy could not see "
        "where the next step would act (the app in front may be busy, or the screen could not be captured)"
    )


def stale(cmd, frame, latest, now):
    if cmd.verb in ELEMENT_REF_VERBS:
        return False  # the client re-reads the element itself before acting
    if cmd.verb in READS_ITS_FRAME:
        return False  # posts no input; its zoom comes from the turn's own frame (public #938)
    point = target(cmd, frame)
    if not point or latest is frame or now - frame.t <= 1.5:
        return False
    if (frame.width, frame.height, frame.meta.get("display")) != (
        latest.width,
        latest.height,
        latest.meta.get("display"),
    ):
        return True
    if frame.jpeg == latest.jpeg:
        return False
    x, y = point["x"], point["y"]
    u, v = cmd.args.get("x2", x), cmd.args.get("y2", y)
    box = (min(x, u) - 8, min(y, v) - 8, max(x, u) + 9, max(y, v) + 9)

    def pixels(f):
        with Image.open(BytesIO(f.jpeg)) as im:
            return im.crop(box).tobytes()

    return pixels(frame) != pixels(latest)


# S14b: the confirmation's question. The person reads it on a one-line pill
# or a three-line card, so it says what matters first: the action, where it
# lands, the keys held with it, and only then the text, which for `type` is
# its length with its head and tail (a long text cannot hide what matters
# behind a harmless start). Format characters (bidi overrides, zero-width
# marks) are stripped, so none can reorder or hide what is shown; another
# control character is written as its escape (\x1b, \x19), since it acts
# (Escape and Shift+Tab move the focus); a line break or tab is shown as a
# symbol (a line break is Return).
TEXT_VERBS = {"type", "el_type", "open"}
SUMMARY_ACTION_CHARS = 120


# Combining marks kept on one base letter in the question: two cover Thai
# (vowel and tone mark) and decomposed Vietnamese; thirty strike-through
# marks on "Send" do not get through (B2 review, N9).
MAX_MARKS_SHOWN = 2


def plain(text: str) -> str:
    """`text` with format characters and invisible fillers stripped (the
    Hangul fillers of the risk word matcher: ten of them push the rest of a
    name out of view), combining marks past MAX_MARKS_SHOWN per letter
    dropped, other control characters and line or paragraph separators
    written as escapes, and line breaks and tabs shown as ⏎ and ⇥."""
    out = []
    marks = 0
    for ch in _INVISIBLE.sub("", str(text).replace("\r\n", "\n")):
        cat = unicodedata.category(ch)
        if cat in ("Cf", "Co", "Cs"):
            continue  # also never splits a run of marks
        if cat in ("Mn", "Me"):
            marks += 1
            if marks > MAX_MARKS_SHOWN:
                continue
        else:
            marks = 0
        if ch in "\r\n":
            out.append(" \u23ce ")
        elif ch == "\t":
            out.append(" \u21e5 ")
        elif cat in ("Cc", "Zl", "Zp"):
            out.append(ch.encode("unicode_escape").decode("ascii"))
        else:
            out.append(ch)
    return "".join(out)


def pointer_line(cmd) -> str:
    """A pointer line rebuilt from its arguments, or "" for other lines."""
    a = cmd.args
    try:
        if cmd.verb in ("move", "double", "drag", "scroll"):
            return format_command(cmd)
        if cmd.verb == "click":
            button = "" if a.get("button", "left") == "left" else f" {a['button']}"
            count = f" x{a['count']}" if a.get("count", 1) > 1 else ""
            return f"click {a['x']} {a['y']}{button}{count}"
        if cmd.verb in ("hold", "release") and a.get("key") == "mouse":
            button = "" if a.get("button", "left") == "left" else f" {a['button']}"
            return f"{cmd.verb} mouse{button}"
    except (KeyError, TypeError):
        return ""
    return ""


def summary_action(cmd) -> str:
    """The line without its text: `type`, `type #4`, `open`, or the line."""
    if cmd.verb == "type":
        return "type"
    if cmd.verb == "el_type":
        return f"type #{cmd.args.get('el')}"
    if cmd.verb == "open":
        return "open"
    # A key line as the client will press it (S13): canonical key names. A
    # pointer line from its parsed numbers, never the model's raw text (B2
    # review, N9: "double 4 6 on the harmless Cancel button").
    line = plain(pointer_line(cmd) or wire_line(cmd)).strip()
    return line if len(line) <= SUMMARY_ACTION_CHARS else line[: SUMMARY_ACTION_CHARS - 1] + "\u2026"


# The client's cap on the question (MAX_SUMMARY_CHARS in the Rust client),
# which cuts the end. A question that leads with the line it runs is cut here
# first, so the cut falls on the explanation, never on the line.
MAX_SUMMARY_CHARS = 600


def confirm_summary(cmd, target: str, held, lead: bool = False) -> str:
    """Action, target, held keys, then the text (S14b). With `lead`, the
    gate's reason comes first (it starts with the line that runs, S1 review,
    F3), then the line Heffy sends, without its text."""
    if lead:
        out = plain(target) + "; Heffy's line: " + summary_action(cmd)
        if cmd.verb in TEXT_VERBS:
            n = len(str(cmd.args.get("text") or ""))
            out += f", {n} character{'' if n == 1 else 's'}"
        if held:
            out += " (held: " + ", ".join(sorted(plain(k) for k in held)) + ")"
        return out if len(out) <= MAX_SUMMARY_CHARS else out[: MAX_SUMMARY_CHARS - 1] + "\u2026"
    out = summary_action(cmd)
    if target:
        out += f" ({plain(target)})"
    if held:
        out += " (held: " + ", ".join(sorted(plain(k) for k in held)) + ")"
    if cmd.verb in TEXT_VERBS:
        text = str(cmd.args.get("text") or "")
        shown = plain(shown_line(plain(text)))
        if cmd.verb == "open":
            out += f': "{shown}"'
        else:
            out += f': {len(text)} character{"" if len(text) == 1 else "s"}, "{shown}"'
    return out


# B2 review, N4: when the question shows a text clipped (head and tail, runs
# of blanks collapsed), `confirm.request.detail` carries all of it so the
# panel can show it, every control and format character written as its
# escape (a line break and a tab stay). At most MAX_DETAIL_CHARS.
MAX_DETAIL_CHARS = 20_000


def confirm_detail(text: str | None) -> str | None:
    """The whole text for `confirm.request.detail`, or None when the
    question shows it whole."""
    if not text:
        return None
    flat = plain(text)
    if shown_line(flat) == visible(flat):
        return None
    out = "".join(ch if ch in "\n\t" else visible(ch) for ch in str(text).replace("\r\n", "\n"))
    if len(out) > MAX_DETAIL_CHARS:
        out = out[:MAX_DETAIL_CHARS] + f"\u2026 [{len(out) - MAX_DETAIL_CHARS} more characters]"
    return out


# S14e: a keyboard line the person approved acts on whatever has focus when
# it goes out. If the client reported another focused control while the
# question was open, the approval was for something else: the line is not
# sent. A report Heffy cannot read (its own panel, which the person may
# have clicked to answer, or none) does not count as a change.
RECHECKED_AFTER_ANSWER = frozenset({"press", "type", "hold"})


def focus_report(state) -> tuple | None:
    f = state.get("ax_focus") if isinstance(state, dict) else None
    if not isinstance(f, dict):
        return None
    key = tuple(_clean_text(f.get(k)) for k in ("role", "title", "context", "program"))
    return key if key[0] else None


def key_is_secret(key: tuple | None) -> bool:
    """A focus report that is a password field."""
    return bool(key) and ("secure" in key[0].lower() or "password" in key[0].lower())


def describe_focus(key: tuple, other: tuple | None = None) -> str:
    """A focus report key for the person; next to `other`, what differs:
    the dialog or the program when role and name are the same."""
    role, title = key[0], key[1]
    out = f'{role} "{title[:60]}"' if title else role
    if other is not None and key[:2] == other[:2]:
        if key[3] != other[3]:
            out += f" in {key[3][:40] or 'another program'}"
        elif key[2] != other[2]:
            out += " in another dialog"
    return out


def _report_key(report) -> tuple | None:
    """A client's `ax.result.at` report as a focus key, None when it names nothing."""
    return focus_report({"ax_focus": report}) if isinstance(report, dict) else None


# S12: a pixel click, double click (right click included) or drag lands on
# whatever is under the point, and so does a mouse press or release (`hold
# mouse`, `release mouse`, `release all` with the button down) at the
# pointer. With an element table the gate reads the
# element there (Brain._plan); a whole-screen session has none, so before
# such a line goes out the brain asks the client to name the control under
# the point (`ax.query` with `at`, capability `ax.at`) and the gate floors
# on that report as on a table entry; so does a point on no entry of a
# table, complete or cut short. A report can only add a confirmation.
# When nothing names the control (an older client, the macOS app, a
# timeout, nothing there, a pane or page: `names_control`) and the checker
# does not see the screenshot, the line asks.
POINTER_VERBS = frozenset({"click", "double", "drag"})
UNKNOWN_UNDER_POINTER = "the target under the pointer is unknown"
CUT_TABLE = "; the list of controls Heffy read was cut short"


def pointer_point(cmd) -> tuple[int, int] | None:
    """Where a pixel click, double click or drag lands (a drag: its drop)."""
    if cmd.verb not in POINTER_VERBS:
        return None
    a = cmd.args
    if cmd.verb == "drag":
        return a["x2"], a["y2"]
    return (a["x"], a["y"]) if "x" in a else None


def reported_element(report) -> dict | None:
    """A client's report of one control ({role, title, context?, program?})
    as an element dict the gate reads; None when it names nothing."""
    if not isinstance(report, dict):
        return None
    role, title, context = (_clean_text(report.get(k)) for k in ("role", "title", "context"))
    if not (role or title):
        return None
    el = {"role": (role or "element")[:64]}
    if title:
        el["title"] = title
    if context:
        el["dialog"] = context
    program = _clean_text(report.get("program"))
    if program:
        el["program"] = program[:64]
    return el


# B2 review, N2: the roles a client report names a control with, when the
# name is the control's own. Anything else (a pane, list or toolbar the
# Windows client folds into "group", a whole window or page, a bare image or
# text, a role the brain does not know, an empty name, a name the client took
# from an ancestor or the window) cannot say what a click there presses: the
# target is unknown, and the line asks under a checker that does not see the
# screenshot. A risky name on such a surface still floors.
NAMED_ROLES = frozenset(
    {"button", "link", "tab", "menuitem", "checkbox", "radio", "combobox", "field", "securefield", "slider"}
    | {"row", "cell"}
)


def names_control(report) -> bool:
    """Does a client's `ax.result.at` report name the control itself: a role
    in NAMED_ROLES, a name with a letter in it, and the name its own
    (`named_by` absent or "self")?"""
    el = reported_element(report)
    if el is None or el["role"] not in NAMED_ROLES or not any(ch.isalpha() for ch in el.get("title", "")):
        return False  # no name, or one with no letters: an icon (N8)
    return (_clean_text(report.get("named_by")) or "") in ("", "self")


def _reported_name(name: str) -> str:
    """A client's held-key name as the gate names it: mouse_left -> mouse,
    ctrl -> control, alt -> option, win -> cmd, rightctrl -> control. A name
    normalize_key does not know stays as sent, lowercased."""
    k = name.strip().lower()
    if k.startswith("mouse"):
        return "mouse"
    return _unside(normalize_key(k) or k)


class WireGate(SafetyGate):
    def __init__(self, session, decider):
        self.s = session
        cfg = session.cfg
        live = session.mode != "dry-run"
        super().__init__(
            decider,
            live=live,
            confirm=self.ask,
            threshold=cfg.risk_threshold,
            timeout_s=cfg.risk_timeout_s,
            # risk_check = "off" only applies to dry runs. In background and
            # drive mode, sends, deletes, purchases, payments and credentials
            # are always risk-checked, whatever the config file says; they ask
            # first unless the user turned confirmations off in the app.
            mode=cfg.risk_check if not live else "mutating",
            confirmations=getattr(session, "confirmations", True),
            platform=getattr(session, "platform", None),
            fast_path=cfg.risk_fast_path,
        )

        self.held = session.held
        self.lines = session.typed_lines
        self._refocused = ""  # set by ask: the focus changed while the question was open

    def reported_held(self) -> set[str]:
        """Keys the client says are down (client.state `held`), named as the
        gate names them (mouse_left is the mouse). The Windows and Linux
        clients send ctrl, alt and win, the gate's rules say control, option
        and cmd, so each name goes through normalize_key and loses its side
        (rightctrl is control). A report the gate cannot read counts as every
        modifier held."""
        names = self.s.state.get("held") or []
        if not isinstance(names, list) or not all(isinstance(k, str) for k in names):
            return set(MODIFIER_KEYS)
        return {_reported_name(k) for k in names}

    # The gate's own held set holds only keys it approved; the client
    # reports what is really down. After a desync (a reconnect with cmd
    # still down, the set cleared on Paused or Listening) either can miss a
    # key, so a key either one holds counts: `press delete` under a reported
    # cmd asks like `press cmd+delete`.
    def held_keys(self, held=()):
        return super().held_keys(set(held) | self.reported_held())

    def mouse_held(self, held=()):
        return super().mouse_held(set(held) | self.reported_held())

    async def ask(self, cmd, verdict, again: bool = False):
        s = self.s
        key = uuid.uuid4().hex
        await s.label("Waiting for you")
        # A floor on the target names what the line lands on: `press space
        # (button "Delete selected")`, `press #2 (button "OK" in dialog ...)`.
        target = (
            verdict.reason.removeprefix("target is ")
            if verdict.reason.startswith("target is ")
            else (verdict.reason if verdict.reason.startswith("the focused element") else "")
        )
        if verdict.reason.startswith((UNKNOWN_UNDER_POINTER, *URL_REASONS)) or verdict.terminal:
            # S16: a URL question leads with the host and what it carries.
            target = verdict.reason
        if not target and (el := element_text(cmd)):
            target = el
        before = focus_report(s.state)
        lead = target.startswith(("runs ", *URL_REASONS))
        if verdict.terminal or target.startswith("runs "):
            full = self.running_line(cmd)  # the whole line a Return runs
        else:
            full = str(cmd.args.get("text") or "") if cmd.verb in TEXT_VERBS else None
        detail = confirm_detail(full)
        summary = confirm_summary(cmd, target, self.held, lead=lead)
        # A spoken yes may answer any question but one about typing into a
        # password field and one with a long text to read to the end on the
        # panel. The silence rules of the voice answer are the protection.
        pointed = getattr(s, "pointer_seen", None)
        seen_now = [before, pointed[1] if pointed and pointed[0] == s.cmd_id else None]
        voice = (
            detail is None
            and not verdict.secret
            and not (cmd.verb in ("type", "el_type") and any(key_is_secret(k) for k in seen_now))
        )
        # Every focus report that arrives while the question is open (B2
        # review, N7), not only the last one.
        s.focus_log = []
        try:
            approved = await s.request(
                key,
                "confirm.request",
                60,
                confirm_id=key,
                cmd_id=s.cmd_id,
                summary=summary,
                countdown_s=60,
                voice=voice,
                **({"detail": detail} if detail else {}),
            )
        finally:
            log, s.focus_log = s.focus_log or [], None
        await s.label("Working")
        if approved is not True:
            return False
        if cmd.verb in RECHECKED_AFTER_ANSWER and not (cmd.verb == "hold" and cmd.args.get("key") == "mouse"):
            # A report Heffy cannot read (none, an empty role) is what
            # its own panel gives when the person clicks it to answer: it
            # changes nothing. A readable one of another control, or of the
            # same one in another dialog or program, refuses the line, even
            # when an unreadable one came after it.
            seen = [k for k in (focus_report({"ax_focus": f}) for f in log) if k]
            changed = next((k for k in seen if k != before), None) if before else None
            if changed is not None:
                self._refocused = (
                    f"the focused control changed while you answered (from {describe_focus(before)} "
                    f"to {describe_focus(changed, before)}), so the approved line was not sent"
                )
                return False
            if before is None and seen and not again:
                # Asked because the focus was unknown; now a report names it:
                # ask again with the control named.
                now = seen[-1]
                return await self.ask(
                    cmd,
                    replace(
                        verdict,
                        reason=f"the focused element is now {describe_focus(now)}",
                        secret=verdict.secret or key_is_secret(now),
                    ),
                    again=True,
                )
        return await self.same_under_pointer(cmd)

    async def same_under_pointer(self, cmd) -> bool:
        """After a Yes on a pixel click, double click, drag, mouse press or
        release whose target the client named before the question (or could
        not), ask the client again on the newest frame (N7). Anything else
        there now refuses the line."""
        s = self.s
        seen = getattr(s, "pointer_seen", None)
        pointing = getattr(s, "pointing", None)
        if not seen or seen[0] != s.cmd_id or not pointing or pointing[0] != s.cmd_id or pointing[1] is None:
            return True
        newest = s.ring.newest()
        frame_seq = newest.seq if newest is not None else pointing[2]
        now = _report_key(await s.ax_at(pointing[1][0], pointing[1][1], frame_seq))
        if now == seen[1]:
            return True
        was = describe_focus(seen[1]) if seen[1] else "nothing Heffy could name"
        is_now = describe_focus(now) if now else "nothing Heffy can name"
        self._refocused = (
            f"what is under the pointer changed while you answered (from {was} to {is_now}), "
            "so the approved line was not sent"
        )
        return False

    def sees_screen(self, v) -> bool:
        """Did a checker that sees the screenshot score this line? Not the
        keyword heuristic (`local`), a text-only decider, or a decider that
        failed and left the line to the heuristic."""
        d = self.decider
        if d is None or isinstance(d, LocalDecider) or getattr(d, "text_only", False):
            return False
        return not (v.backend or "").startswith("local")

    async def check_pointer(self, cmd, v):
        """S12: an allowed pixel click, double click, drag, mouse press or
        release whose target no table entry named. The client names the control under the point and
        the gate floors on it; nothing named asks unless a checker that sees
        the screenshot scored the line. Only ever adds a confirmation."""
        s = self.s
        pointing = getattr(s, "pointing", None)
        if v.action != "allow" or self.mode == "off" or not pointing or pointing[0] != s.cmd_id:
            return v
        _, point, frame_seq, seen = pointing
        if seen == "hit" or (point is None and seen != "unknown"):
            # A table entry is under it: assess floored on it. A point on no
            # control of a complete table is read like no table (B2 review,
            # N3): an empty table is what a canvas, Qt or WebView app gives.
            return v
        report = None if point is None else await s.ax_at(point[0], point[1], frame_seq)
        if point is not None:
            s.pointer_seen = (s.cmd_id, _report_key(report))  # read again after a Yes (N7)
        el = reported_element(report)
        if el is not None:
            runs = self.runs_rule(cmd, [el])
            if runs is not None:
                # It runs a program or pastes into a terminal (S1 review): asks
                # whatever the switch, like the same press on a table entry.
                return replace(
                    v,
                    action="confirm",
                    reason=runs[1],
                    terminal=runs[0],
                    runs=runs[1],
                    secret=v.secret or self.touches_secret(cmd, "", [el], runs[1]),
                )
            if v.seen is None:
                # Where the click lands, for the gate's place (gate.Lines): a
                # right click on a terminal pastes into it.
                v = self.ordered_verdict(cmd, replace(v, seen=self.spot_of(el), sure=True))
                if v.action != "allow":
                    return v
            floor = self.floor(cmd, "", [el])
            if floor:
                return replace(
                    v, action="confirm", reason=floor, secret=v.secret or self.touches_secret(cmd, "", [el], floor)
                )
            if names_control(report):
                return v
        if seen == "pointed" or self.sees_screen(v):
            return v
        if self.acts_plainly([el] if el else (), seen=v.seen):
            # A normal request's click on nothing Heffy can name (rule zero).
            return v
        return replace(
            v,
            action="confirm",
            reason=UNKNOWN_UNDER_POINTER + (CUT_TABLE if seen == "cut" else ""),
            secret=v.secret or (el is not None and self.touches_secret(cmd, "", [el], "")),
        )

    async def finalize(self, cmd, v):
        v = await self.check_pointer(cmd, self.ordered_verdict(cmd, v))
        s = self.s
        pastes = self.pastes(cmd)
        if v.action == "allow" and (cmd.verb == "type" or pastes) and key_is_secret(focus_report(s.state)):
            # Scored before the focus moved into a password field (a streamed
            # line, or a paste): the field known now decides.
            how = "pastes" if pastes else "types"
            v = replace(v, action="confirm", reason=f"{how} into a password field", secret=True)
        # S14a: computer.safety.started goes out once the gate decided, and
        # names where the line will act only when the gate lets it through
        # unasked. A line that asks shows no point before the person answered
        # (the model must not choose where the question appears); after a
        # Yes the command itself carries its target.
        preview = getattr(s, "preview", None)
        if preview and preview[0] == s.cmd_id:
            s.preview = None
            if v.action == "allow" and preview[1]:
                await s.emit("computer.safety.started", cmd_id=s.cmd_id, target=preview[1], frame_seq=preview[2])
                s.preview_shown = s.cmd_id
            else:
                await s.emit("computer.safety.started", cmd_id=s.cmd_id)
        await s.emit(
            "computer.safety.finished",
            cmd_id=s.cmd_id,
            outcome="block" if v.action == "deny" else v.action,
            risk=v.risk,
            reason=v.reason,
        )
        self._refocused = ""
        v = await super().finalize(cmd, v)
        if self._refocused:
            v.action, v.reason = "deny", self._refocused
            self._refocused = ""
            await s.emit("computer.safety.finished", cmd_id=s.cmd_id, outcome="block", risk=v.risk, reason=v.reason)
        return v


class DryRunOnly(ValueError):
    """A scripted (fake:) planner asked to act outside dry-run."""

    MESSAGE = "The Demo model only shows what it would do. Switch to Show me, or pick a real model to run tasks."

    def __init__(self, message: str = MESSAGE):
        super().__init__(message)


# How the apps name each keyed vendor (Settings > Models).
VENDOR_NAMES = {
    "openrouter": "OpenRouter",
    "openai": "OpenAI",
    "anthropic": "Anthropic",
    "gemini": "Gemini",
    "deepseek": "DeepSeek",
    "vercel": "Vercel AI Gateway",
    "typesafe": "Typesafe",
}


class MissingKey(ValueError):
    """The chosen model needs an API key that is not set (code `missing_key`).

    The message leads with "No key for <provider>." so it survives the Mac
    overlay's 40 characters."""

    def __init__(self, vendor: str, env: str):
        self.vendor, self.env = vendor, env
        name = VENDOR_NAMES.get(vendor, vendor)
        super().__init__(f"Heffy has no {name} key yet. Add it in Settings > Models.")


SCRIPTED_VENDORS = {"fake"}


def scripted(spec: str | None) -> bool:
    """True for providers that replay a fixed script instead of looking at the screen."""
    return (spec or "").partition(":")[0].strip().lower() in SCRIPTED_VENDORS


class WireSink(Executor):
    def __init__(self, session, scripted=False):
        super().__init__(DryRunBackend(), session.clock)
        self.s = session
        # Set when a scripted planner drives this sink: its lines never leave dry-run.
        self.scripted = scripted
        self.clipboard_said = False
        # The current task's words and whether its question back opened a
        # follow-up window that ends the turn (026-B5 review round 2).
        self.request_text = ""
        self.awaiting_answer = False
        # The brain's stop check (SessionBrain sets it): asked again after the
        # last await before a line is posted.
        self.stopping = lambda: False
        self.releasing = lambda: False
        # The launch step (Session.start_instant): the person's own `open`
        # goes out with `launch` and the client opens it for real.
        self.launch = False
        # A launch started early from a held push-to-talk recording: its number goes on the open (`recording`).
        self.recording = None
        # A shortcut the person said for the app in front (Session.run_instant): the picture's age says nothing.
        self.unseen = False
        # The exactly-once ledger of task actions (issue #11). Each action
        # command sent through the wire carries the task's durable, globally
        # unique id and a step id bound to that one Command object (never to
        # moves, releases or safety cleanup). The same action re-emitted while
        # the planner is on it is the same step and is answered, not run
        # twice; an explicit retry of a failed step keeps its ids and sets
        # `retry: true`; an uncertain step keeps its id until a fresh capture.
        self.step_task = None
        self.step_key = None
        self.step_id = None
        # step id -> "planned" (not sent yet), "sent" (on its way),
        # "applied", "failed" or "uncertain".
        self.steps: dict[str, str] = {}
        self.step_turns: dict[str, int] = {}
        self.held_step_id = None  # answered already_applied: keep its id for a continuation
        self.uncertain_after_seq = None  # the frame an uncertain step was sent on
        self.uncertain_task = None  # task id of the uncertain step
        self.uncertain_step = None  # step id whose outcome is uncertain
        self.uncertain_attempt = None  # latest dispatched attempt of that step
        self.step_attempts: dict[str, int] = {}  # step id -> deliveries sent so far
        self.lost_ack_steps = set()  # uncertain steps whose acknowledgement was lost
        self.current_turn = 0
        self.in_turn = False  # False: authored steps (routines, instant raw batches)
        # Timestamps are kept for logs only, never to decide recovery: a
        # frame unlocks recovery by the client's causal stamp (`after_step`
        # and `after_attempt` of the same task), not by clocks.
        self.dispatch_t = None
        self.dispatch_client_t = None

    def _mark_uncertain(self, frame, step_id=None):
        self.uncertain_after_seq = frame.seq
        self.uncertain_task = self.ledger_task_id()
        self.uncertain_step = step_id or self.step_id
        self.uncertain_attempt = self.step_attempts.get(self.uncertain_step)

    def ledger_task_id(self):
        """The durable, globally unique id of the task this step belongs to:
        its session id (a fresh UUID per connection, never reused across brain
        restarts) and the task number. None for direct Live/MCP/Insert calls
        outside any task, which the ledger never receives."""
        s = self.s
        current = getattr(s, "current", None)
        sid = getattr(s, "id", None)
        if current is None or not isinstance(sid, str) or not sid:
            return None
        return f"{sid}:{current}"

    def begin_turn(self, frame_seq=None):
        """A new planner turn: keep the current step identity across turns so
        a continuation after already_applied or an explicit retry of a failed
        step keeps its id; a distinct planned occurrence is allocated a fresh
        id in begin_step. A repeat after an uncertain step needs a frame the
        client stamped as captured after it had received the LATEST delivery
        attempt of that step (causal ordering, no clocks compared)."""
        self.current_turn += 1
        self.in_turn = True
        self.turn_frame_seq = frame_seq

    def begin_step(self, cmd: Command, frame_seq=None, frame=None):
        """The step id this emission of an action gets (issue #11), stored on
        this one Command (`cmd.step_id`). None when there is no task (a direct
        call: no ids are sent). A repeat after an uncertain step is unresolved
        until `frame` carries the client's causal stamp: captured after the
        client had RECEIVED the latest dispatched attempt of the uncertain
        step of the same task (`(after_step, after_attempt)` >= that step's
        latest attempt). A frame without the stamp or without its attempt,
        from another task, or captured before that attempt was received never
        unlocks a repeat (fail closed), whatever its timestamps say. After a
        lost acknowledgement
        the repeat keeps the SAME step id, so the client ledger answers
        already_applied rather than running it again; after a client-reported
        uncertain step a stamped capture makes it a new deliberate occurrence.
        `frame_seq` is kept for callers but never unlocks anything: arrival
        order is not capture order."""
        task_id = self.ledger_task_id()
        if task_id is None:
            cmd.step_id = None
            return None
        if task_id != self.step_task:
            self.step_task = task_id
            self.step_key = None
            self.step_id = None
            self.steps = {}
            self.step_turns = {}
            self.step_attempts = {}
            self.held_step_id = None
            self.uncertain_after_seq = None
            self.uncertain_task = None
            self.uncertain_step = None
            self.uncertain_attempt = None
            self.lost_ack_steps = set()
        key = action_key(cmd)
        # A repeat after an uncertain step is unresolved on the old screen;
        # only the client's causal stamp (a frame captured after it had
        # received the latest delivery attempt of this step of this task)
        # unlocks it. A frame without the stamp or without its attempt, from
        # another task, or captured before that attempt was received never
        # does (fail closed); timestamps are not compared.
        if self.step_id is not None and self.step_key == key and self.steps.get(self.step_id) == "uncertain":
            fresh = (
                frame is not None
                and self.uncertain_task == task_id
                and self.uncertain_step == self.step_id
                and self.uncertain_attempt is not None
                and frame_after_step(frame, self.uncertain_task, self.uncertain_step, self.uncertain_attempt)
            )
            if fresh and self.step_id in self.lost_ack_steps:
                # The acknowledgement was lost: the client had received this
                # step and captured the screen after it, so it may already
                # have run it under this id. Recovery proceeds with the SAME
                # step id; the client ledger answers already_applied if it
                # ran, or runs it once if it was interrupted before acting.
                self.steps[self.step_id] = "planned"
                self.lost_ack_steps.discard(self.step_id)
                self.uncertain_after_seq = None
                self.uncertain_task = None
                self.uncertain_step = None
                self.uncertain_attempt = None
                cmd.step_id = self.step_id
                return self.step_id
            if fresh:
                self.step_key = None
                self.step_id = None
                self.uncertain_after_seq = None
                self.uncertain_task = None
                self.uncertain_step = None
                self.uncertain_attempt = None
        if self.step_id is not None and self.step_key == key:
            state = self.steps.get(self.step_id)
            if state in ("planned", "sent", "failed", "uncertain"):
                cmd.step_id = self.step_id
                return self.step_id
            if state in ("applied", "done"):
                # A held already_applied id is only for a planner continuation;
                # an authored step (routine, instant batch) always gets its own.
                if self.in_turn and self.held_step_id == self.step_id:
                    cmd.step_id = self.step_id
                    return self.step_id
                if self.in_turn and self.step_turns.get(self.step_id) == self.current_turn:
                    cmd.step_id = self.step_id
                    return self.step_id
                # A new turn (distinct planned occurrence) or an authored
                # step (a saved routine repeating a scroll): a fresh id.
        serial = int(getattr(self.s, "_ledger_step_serial", 0)) + 1
        self.s._ledger_step_serial = serial
        step_id = f"s{serial}"
        self.step_key = key
        self.step_id = step_id
        self.steps[step_id] = "planned"
        self.step_turns[step_id] = self.current_turn
        self.held_step_id = None
        cmd.step_id = step_id
        return step_id

    async def _fresh_screen(self) -> bool:
        """True when the newest frame is at most FRAME_MAX_AGE_S old, waiting
        up to FRAME_WAIT_S for one (a stop ends the wait; the caller checks)."""
        s = self.s

        def fresh(f):
            return frame_age(f, s.clock.now()) <= FRAME_MAX_AGE_S

        newest = s.ring.newest()
        if newest is not None and fresh(newest):
            return True
        found = await s.ring.wait_for(lambda f: self.stopping() or fresh(f), FRAME_WAIT_S, poll=0.1)
        return found is not None and (self.stopping() or fresh(found))

    async def execute(self, cmd, frame):
        s = self.s
        if self.scripted and not s.scripted_ok(s.mode):
            return ExecResult(cmd, error="dry_run_only")
        if (
            s.mode == "guide"
            and cmd.verb not in GUIDE_VERBS
            and not (getattr(self, "launch", False) and cmd.verb == "open")
        ):
            # The brain refuses these first; this holds even if a caller skips it.
            return ExecResult(cmd, error="guide_mode: Guide never acts")
        if cmd.verb == "say":
            # 026-B5 review round 2, finding 9: the brain names what its
            # words are (progress, question or answer) in the protocol; the
            # client never infers it from punctuation. A question back in an
            # acting mode opens the one answer window, named by task_id and
            # question_id, that its follow-up recording continues.
            kind = cmd.args.get("say_kind") or "progress"
            extra = {"kind": kind}
            if isinstance(s.current, int):
                extra["task_id"] = s.current
            if kind == "question" and s.mode in ("drive", "background"):
                question_id = s.followup_begin(s.current, cmd.args["text"], getattr(self, "request_text", ""))
                if question_id is not None:
                    extra["question_id"] = question_id
                    self.awaiting_answer = True
            await s.emit("say", text=cmd.args["text"], **extra)
        if cmd.verb == "task":
            await s.publish_tasks()
        if s.local:
            s.sent_cmd_id = s.cmd_id  # runs here, in the brain: not withdrawn
            res = await super().execute(cmd, frame)
            if cmd.verb == "scroll" and res.error is None:
                s.last_scroll = (s.clock.now(), cmd.args["dx"], cmd.args["dy"])
            return res
        s.validate_mode(s.mode)
        if (
            cmd.verb in SCREEN_DEPENDENT
            and s.mode in ("background", "drive")  # real input; dry-run posts nothing
            and s.frame_hold(frame) is None
            and not self.unseen
            and not await self._fresh_screen()
        ):
            newest = s.ring.newest()
            age = frame_age(newest, s.clock.now()) if newest is not None else None
            return ExecResult(cmd, error=f"{FRAME_TOO_OLD}: {frame_too_old_reason(age)}")
        if self.stopping():
            return ExecResult(cmd, error=STOPPED_BEFORE_SEND)
        if stale(cmd, frame, s.ring.newest(), s.clock.now()):
            return ExecResult(cmd, error="stale_target")
        if cmd.verb == "inspect":
            await s.emit("ink.draw", shape="rect", params=cmd.args, color="#4285ff", ttl_ms=1200)
        item = dict(
            cmd_id=s.cmd_id,
            line=wire_line(cmd),  # canonical key names (S13)
            seq=frame.seq,
            frame_seq=frame.seq,
            mode=s.mode,
        )
        # The ids belong to this Command object only: moves, releases and
        # safety cleanup carry none and are never deduplicated.
        task_id = self.ledger_task_id()
        step_id = getattr(cmd, "step_id", None)
        if task_id is None or step_id is None or cmd.verb not in MUTATING:
            task_id = step_id = None
        retry = False
        if step_id is not None:
            retry = self.steps.get(step_id) == "failed"
            item["task_id"] = task_id
            item["step_id"] = step_id
            if retry:
                item["retry"] = True
        if point := target(cmd, frame):
            item["target"] = point
        if self.launch and cmd.verb == "open":
            item["launch"] = True
            if self.recording is not None:
                item["recording"] = self.recording
        if cmd.verb == "copy":
            # The picture is cut from the frame the model looked at, so it is
            # exactly what it asked for and nothing the client did not send.
            image = crop_png(frame, cmd.args)
            if image is None:
                return ExecResult(cmd, error="bad_command: nothing to copy in that region")
            item["image"] = image
        if cmd.verb in ELEMENT_REF_VERBS:
            if cmd.args.get("table") is None:
                return ExecResult(cmd, error="no element table")
            # The client resolves #N in this table and re-reads the element.
            item["element"] = dict(table=cmd.args["table"], n=cmd.args["el"])
            if cmd.args.get("ax_only"):
                # The line took the gate's fast path: no click or keys at the
                # element's centre if AX focus fails (ax_focus_failed).
                item["ax_only"] = True
        decided = s.clock.now()
        await s.label("Working")
        if self.stopping():
            # A stop or interrupt landed while the label went out: post nothing.
            return ExecResult(cmd, error=STOPPED_BEFORE_SEND)
        if cmd.verb != "release" and not self.releasing() and s.frame_hold(frame) is not None:
            # A hold can arrive during the gate, confirmation or label. Even
            # after recovery this line still belongs to its pre-hold frame.
            return ExecResult(cmd, error=s.held_message())
        s.sent_cmd_id = s.cmd_id
        if step_id is not None:
            # Every delivery of a ledgered step is numbered: the first
            # delivery of a step is 1, each later delivery of the same step
            # (explicit retry, same-id recovery) goes up by one. A new step
            # starts again at 1.
            attempt = self.step_attempts.get(step_id, 0) + 1
            self.step_attempts[step_id] = attempt
            item["attempt"] = attempt
            self.steps[step_id] = "sent"  # on its way; only the client's answer moves it on
            self.lost_ack_steps.discard(step_id)
        # Timestamps for logs and the settle clocks only; recovery after an
        # uncertain step never compares clocks across machines.
        self.dispatch_t = s.clock.now()
        self.dispatch_client_t = None
        traced = s.mode != "dry-run" or bool(item.get("launch"))
        if traced:
            voice_latency.mark("action_start")
        reply = await s.request(s.cmd_id, "computer.commands", 30, cmds=[item])
        if traced and reply:
            voice_latency.mark("action_done")
        at = reply.get("at") if isinstance(reply, dict) else None
        if isinstance(at, (int, float)) and not isinstance(at, bool) and math.isfinite(at):
            self.dispatch_client_t = float(at)
        if not reply or reply.get("ok") is not True:
            error = (reply or {}).get("error") or "no acknowledgement"
            if step_id is not None:
                if not reply:
                    # The acknowledgement was lost: the client may have run
                    # it. Unknown, never retried without a fresh capture.
                    self.steps[step_id] = "uncertain"
                    self.lost_ack_steps.add(step_id)
                    self._mark_uncertain(frame, step_id)
                    return ExecResult(
                        cmd, error="ledger_uncertain: no acknowledgement for this step; its outcome is unknown"
                    )
                if confirmed_no_effect(error):
                    # Confirmed no-effect refusal: an explicit retry may run.
                    self.steps[step_id] = "failed"
                else:
                    # A partial or ambiguous client error may have acted.
                    self.steps[step_id] = "uncertain"
                    self._mark_uncertain(frame, step_id)
                    return ExecResult(cmd, error=f"ledger_uncertain: {error}")
            return ExecResult(cmd, error=error)
        observed = reply.get("observed")
        status = observed.get("status") if isinstance(observed, dict) else None
        if step_id is not None:
            if status == "already_applied":
                # The client's ledger ran this step before (issue #11): the
                # step is on the screen, it is never sent again. Keep its id
                # for an explicit continuation across turns.
                self.steps[step_id] = "applied"
                self.held_step_id = step_id
            elif status == "uncertain":
                self.steps[step_id] = "uncertain"
                self._mark_uncertain(frame, step_id)
                return ExecResult(
                    cmd,
                    error="ledger_uncertain: the client was interrupted with this step and cannot say whether it ran",
                )
            elif status == "not_retried":
                self.steps[step_id] = "failed"
                return ExecResult(
                    cmd,
                    error="ledger_not_retried: the step failed earlier and the client reruns it only with the retry flag",
                )
            else:
                self.steps[step_id] = "applied"
        if cmd.verb in MUTATING:
            acked = s.clock.now()
            s.acted.append((acked, cmd.verb, cmd.raw))
            s.action_times.append(
                dict(
                    line=cmd.raw,
                    frame_t=frame.t,
                    decided_t=decided,
                    posted_t=client_to_session(reply.get("at"), s.ring.newest()),
                    acked_t=acked,
                )
            )
        if cmd.verb == "copy" and s.mode != "dry-run" and not self.clipboard_said:
            # The picture replaced whatever the user had copied: say so, once per task.
            self.clipboard_said = True
            await s.emit("say", text=CLIPBOARD_NOTICE, local=True)
        if cmd.verb == "scroll":  # "again" / "a little more" repeat it (instant.py)
            s.last_scroll = (s.clock.now(), cmd.args["dx"], cmd.args["dy"])
        client_t = self.dispatch_client_t
        result = ExecResult(cmd, posted_t=s.clock.now(), posted_client_t=client_t)
        observed = reply.get("observed")
        # What the client saw the `open` open (upstream 0.3.0): the brain tells
        # the model when a Background open stays behind the window in front.
        if cmd.verb == "open" and isinstance(observed, dict) and observed.get("open") in OPEN_KINDS:
            result.opened_kind = observed["open"]
        if cmd.verb == "open" and s.mode == "drive" and isinstance(observed, dict):
            display = observed.get("opened_app")
            if isinstance(display, str) and display.isprintable() and len(display) <= 256:
                result.opened_app = display
        return result


# What a client's `observed.open` may say an `open` opened (docs/PROTOCOL.md).
OPEN_KINDS = frozenset({"app", "folder", "url", "draft"})

# Client refusals the planner can work around. Nothing was posted for any of
# them, so another turn is safe. A safety denial, a failed post or anything
# unknown still stops the task, and so does every refusal in Drive mode, where
# the real pointer and keyboard are in play.
RECOVERY_HINTS = {
    "no_target_app": 'no app is receiving input yet. Write open "App name" for the app you need, or click '
    "inside one of its windows first; system-wide shortcuts such as Spotlight do not work here.",
    "open_not_found": "no app or folder has that name on this computer. Use the exact app name, or do the job "
    "in an app that is already open.",
    "off_target_app": "this session is limited to one app, so another app or a folder cannot be opened. Do the "
    "task inside the shared app, or tell the user with say what you need them to share.",
    "element_disabled": "that element is disabled right now. Look at the screenshot for what must happen first.",
    "off_target_element": "that element is not in the app you are working in. Use the elements listed this turn.",
    "background_focus": "focusing that element would bring its app to the front, which Background mode never "
    "does. Click it by its position, or type into it with type #N; if it really needs focus, say so with say "
    "and ask the user to switch to Drive mode.",
    "ledger_uncertain": "the client cannot say whether that step ran (it was interrupted or the outcome was partial or "
    "its acknowledgement was lost). Read the newest screenshot: the step's effect visible means it ran, go on; "
    "otherwise it is safe to repeat it once (a lost acknowledgement keeps its step id, so the client runs it only "
    "if it never did; a client-reported uncertain step is a new step after a fresh capture).",
    "ledger_not_retried": "this step failed earlier without taking effect and the client reruns it only as an "
    "explicit retry. Read the screen and do the step another way, or repeat it once with retry so it may run.",
}
# Client errors that are confirmed to have posted nothing: only these make a
# failed step retryable. Anything else (a partial input, an ambiguous failure)
# leaves the outcome Uncertain and is never retried without a fresh capture.
NO_EFFECT_ERRORS = frozenset(
    {
        "bad_command",
        "no_target_app",
        "stale_target",
        "no_frame_mapping",
        "off_target_app",
        "element_disabled",
        "off_target_element",
        "background_focus",
        "ax_focus_failed",
        "open_not_found",
        "open_scheme_refused",
        "open_invalid_url",
        "open_launch_refused",
        "clipboard_busy",
        "ledger_storage_failed",
        "ledger_bad_ids",
        "ledger_conflict",
    }
)
NO_EFFECT_PREFIXES = ("scroll distance exceeds", "drive mode was not set up", "the X server lacks XInput")


def confirmed_no_effect(error):
    """True only for a client error that is a confirmed no-effect refusal."""
    if not isinstance(error, str):
        return False
    code = error.split(":")[0].strip()
    return code in NO_EFFECT_ERRORS or error.startswith(NO_EFFECT_PREFIXES)


MAX_RECOVERIES = 2  # refusals in a row before the task stops
FOCUS_REPORT_LAG_S = 1.2  # a client.state this long after a focus move reflects it


def _cmd_serial(cmd_id) -> int:
    """c_000000000012 -> 12; 0 for anything else (no command run yet)."""
    if isinstance(cmd_id, str) and cmd_id.startswith("c_") and cmd_id[2:].isdigit() and len(cmd_id) <= 24:
        return int(cmd_id[2:])
    return 0


def recoverable(error, mode):
    """The planner hint for a client refusal it may recover from, else None.
    The ledger's uncertain/not-retried answers recover in every acting mode:
    an unknown outcome is never a reason to stop the task outright."""
    if not isinstance(error, str):
        return None
    code = error.split(":")[0].strip()
    if code in ("ledger_uncertain", "ledger_not_retried"):
        return RECOVERY_HINTS[code]
    if mode not in ("background", "dry-run"):
        return None
    return RECOVERY_HINTS.get(code)


def client_to_session(at, frame):
    """A client-clock time on the session clock, offset by the newest frame
    (its client timestamp vs when it reached the brain; on loopback the
    upload time, a few ms, is the error). None without both."""
    client_ts = frame.meta.get("client_ts") if frame is not None else None
    if not isinstance(at, (int, float)) or not isinstance(client_ts, (int, float)):
        return None
    return at + (frame.t - client_ts)


# 026-B5: how soon after a question back to the person the next request
# counts as the answer that continues the same task.
FOLLOWUP_TTL_S = 60.0


class SessionBrain(Brain):
    recording: Recording | None = None
    _recoveries = 0
    stops_on_refused_line = False  # _dispatch below stops or recovers on each line

    # An instant command ("click", "scroll down"): no model wrote its lines,
    # and its click lands where the person pointed. A control the client
    # names there still floors; an unnamed one does not ask (S12).
    user_pointed = False

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        if isinstance(self.executor, WireSink):
            self.executor.stopping = self._stopping
            self.executor.releasing = lambda: self._releasing

    # The sentence early_act.py puts in the private hint of a continuation run: that run's request is the person's
    # whole spoken request.
    SPOKEN_HINT = "The person's whole spoken request was"

    def is_spoken(self) -> bool:
        """Was this request started from speech (a push to talk run that began on a partial transcript, or its
        continuation)? Once true it stays true: the act that says so is cleared when the final transcript comes."""
        if not self._spoken:
            act = getattr(self.executor.s, "early_act", None) if isinstance(self.executor, WireSink) else None
            if (act is not None and getattr(act, "brain", None) is self) or any(
                self.SPOKEN_HINT in h for h in self.private_hints
            ):
                self._spoken = True
        return self._spoken

    def amend_request(self, request: str, note: str) -> None:
        super().amend_request(request, note)
        if isinstance(self.executor, WireSink):
            self.executor.request_text = request

    def frontmost_app(self):
        """The client's last report (client.state); None in Private mode when
        another app is in front, or before the first report."""
        name = self.executor.s.state.get("frontmost_app")
        return name if isinstance(name, str) else None

    def notes_app(self):
        """The target app when the session has one (input goes only there),
        else the app the client reports in front."""
        return self.executor.s.target_app or self.frontmost_app()

    def clicks_keep_app(self):
        """Keys go to the target's process whatever a click hits: Background
        mode with a target app, or Private capture (Drive posts keys to the
        target's pid there). In Drive with Screen capture, or without a
        target, keys follow the app in front or the app last pointed at, and a
        click on a covered part of a window moves them."""
        s = self.executor.s
        return bool(s.target_app) and (s.mode == "background" or bool(s.private_capture))

    async def front_bundle(self):
        """The bundle id the client reports for the app input goes to
        (client.state `frontmost_bundle`: in Private mode the target's, only
        while it is in front). Trusted only from a report whose focus was read
        after the last command this session sent finished (`after_cmd` is that
        command): an older one may name Notes while a scroll since sent keys
        to Slack (a move or scroll does not mark focus as moved). No report
        that fresh: None, and Return asks."""
        s = self.executor.s
        bundle = s.state.get("frontmost_bundle")
        if not isinstance(bundle, str) or len(bundle) > 255 or self.client_focus() is None:
            return None
        focus = s.state.get("ax_focus")
        if not isinstance(focus, dict) or _cmd_serial(focus.get("after_cmd")) != s.serial:
            return None
        return bundle

    def _note_focus_moved(self):
        # Kept on the session, not this brain: each task (and each Insert)
        # gets a new brain, and the client's report may predate any of them.
        super()._note_focus_moved()
        s = self.executor.s
        s.focus_moved_t = self._focus_moved_t
        s.focus_moved_serial = s.serial

    def client_focus(self):
        """The focused element of the target app (the frontmost app without
        one) from the client's last client.state `ax_focus`: {role, title,
        context?, program?}, where context is the title and text of the
        dialog around it and program the file name of the app it belongs to.
        Untrusted app text, read only by the safety gate.

        None when the report may predate the last line that moved focus.
        `after_cmd` names the last command the client had run when it started
        reading focus; a focus-moving line with a later id makes the report
        stale however recently it arrived (a slow read reports old focus).
        A report without `after_cmd` counts only before any line moved focus.
        Also, a report counts only once it arrived FOCUS_REPORT_LAG_S after
        that line ran."""
        s = self.executor.s
        if getattr(s, "state_t", 0.0) < getattr(s, "focus_moved_t", 0.0) + FOCUS_REPORT_LAG_S:
            return None
        f = s.state.get("ax_focus")
        if not isinstance(f, dict):
            return None
        after = _cmd_serial(f.get("after_cmd"))
        if after < getattr(s, "focus_moved_serial", 0) or after > s.serial:
            # Older than the last focus move, or naming a command this
            # session never sent (c_999999999999): not a report to trust.
            return None
        role, title, context = (_clean_text(f.get(k)) for k in ("role", "title", "context"))
        if not role:
            return None
        el = {"role": role[:64]}
        if title:
            el["title"] = title
        if context:
            el["dialog"] = context
        # Windows can name the program (e.g. WindowsTerminal.exe) to help
        # identify terminals and launchers and track each one's typed line.
        # This optional hint must never cancel a confirmation.
        program = _clean_text(f.get("program"))
        if program:
            el["program"] = program[:64]
        return el

    async def _dispatch(self, cmd, timing, frame, assessment=None, plan=None, rev=None):
        if cmd.verb == "point" or self.refuses(cmd):
            # Not sent to the client: the pointer lane returns lines, and each
            # one comes back through this method (cmd id, gate, client ack).
            # Guide mode refuses acting lines before they get a command id.
            return await Brain._dispatch(self, cmd, timing, frame, assessment, plan, rev)
        s = self.executor.s
        if (self.interrupted.is_set() or self.killswitch.stopped) and not self._releasing:
            self._not_run(cmd)
            if assessment:
                assessment.cancel()
            return
        if self.refuses_draw(cmd, timing, assessment):
            return  # over a limit or not drawable on this client: no command id, the run goes on
        if self.skips_past_stroke_limit(cmd, timing, assessment):
            return  # past this turn's mouse-drawing limit: no command id, the run goes on next turn
        if self.refuses_long_type(cmd, timing, assessment):
            return  # too long for Windows Drive: no command id, the model splits it next turn
        if not s.local:
            self.executor.held.keys = list(s.state.get("held", []))
        s.serial += 1
        s.cmd_id = f"c_{s.serial:012d}"
        # Where the line will act, so the overlay can fly there while the gate
        # decides (feedback only: nothing is posted before the gate allows it,
        # and a denied or stopped line never reaches the client).
        preview = target(cmd, frame) if cmd.verb in MUTATING and cmd.verb != "copy" and s.mode != "guide" else None
        cmd_id = s.cmd_id
        # computer.safety.started goes out when the gate decided, with the
        # point only for a line it allowed unasked (WireGate.finalize, S14a).
        s.preview = (cmd_id, preview, frame.seq)
        s.preview_shown = None
        # S12: where a pixel click lands and what this turn's table saw there
        # (WireGate.check_pointer).
        s.pointing = (cmd_id, *self._pointing(cmd, frame))
        try:
            await super()._dispatch(cmd, timing, frame, assessment, plan, rev)
        finally:
            if s.preview_shown == cmd_id and s.sent_cmd_id != cmd_id:
                # It showed where it would act but never went out (blocked,
                # declined, stale target, repeat guard, stopped): the client
                # takes the overlay back instead of leaving it on that target.
                with suppress(Exception):
                    await s.emit("computer.safety.finished", cmd_id=cmd_id, withdrawn=True)
        timing.extra["cmd_id"] = s.cmd_id
        await self.report(timing)
        if timing.extra.get("repeat_skipped") or timing.extra.get("skipped") or timing.extra.get("ledger_skipped"):
            # The repeat guard skipped it, or a stop landed while it was gated
            # and it was never sent: the stop or interrupt already in force
            # decides what happens next.
            return
        error = timing.extra.get("error")
        if error and (cmd.verb in draw.ALL_DRAW_VERBS or cmd.verb in READS_ITS_FRAME):
            # A drawing the client could not show (over a password field, too
            # many on screen, drawing paused), or an inspect the client failed:
            # the model gets the feedback line, nothing was acted on, the run
            # goes on. Interrupting here dropped the turn's `done` (public #938).
            return
        if error or timing.extra.get("verdict") == "deny":
            self._done_summary = None
            # A previous click may have succeeded. Its screen cannot verify the refused step.
            self._refused_turn = True
            self.interrupt("command rejected")
            if error == "stale_target":
                if not await s.ring.wait_for(lambda f: f.seq > frame.seq, 5):
                    self.killswitch.trigger("no fresh frame")
            elif error and error.startswith(FRAME_TOO_OLD):
                # Waited FRAME_WAIT_S already: the run stops and says why.
                self.print(f"  NOT SENT {cmd.raw}: the newest screenshot is too old")
                self.killswitch.trigger(error.split(": ", 1)[1])
            elif error and error.startswith("ledger_uncertain"):
                # The step may have run. A fresh capture is required before
                # the planner may repeat it, in every mode (Drive included).
                # It is causal ordering, never a clock comparison across
                # machines: the client stamps every frame with the highest
                # (step, attempt) it had RECEIVED before the capture started
                # (`after_step`, `after_attempt`, same task id). Only a frame
                # whose stamp is at least this uncertain step and its latest
                # dispatched attempt unlocks recovery; a frame without the
                # stamp or without its attempt, from another task, or
                # captured before that attempt was received never does (fail
                # closed), whatever its timestamps say. The wait runs to its
                # deadline and the step stays uncertain.
                wait = min(5.0, max(1.0, self.cfg.app_response_timeout_s))
                ex = self.executor
                task_id = getattr(ex, "uncertain_task", None)
                step_id = getattr(ex, "uncertain_step", None)
                attempt = getattr(ex, "uncertain_attempt", None)
                fresh = (
                    await s.ring.wait_after_step(task_id, step_id, attempt, wait)
                    if task_id and step_id and attempt is not None
                    else None
                )
                if fresh is None:
                    self.killswitch.trigger("no fresh frame after an uncertain step")
                elif self._recoveries < MAX_RECOVERIES:
                    self._recoveries += 1
                    self.feedback.append(
                        f"{cmd.raw} has an unknown outcome ({error.split(':')[0]}): {RECOVERY_HINTS['ledger_uncertain']}"
                    )
                else:
                    self.killswitch.trigger("command outcome unknown")
            elif (hint := recoverable(error, s.mode)) and self._recoveries < MAX_RECOVERIES:
                # The client refused the line and posted nothing: tell the
                # planner why and let it try another way on the next turn.
                self._recoveries += 1
                what = "was not retried" if error and error.startswith("ledger_not_retried") else "did not run"
                self.feedback.append(f"{cmd.raw} {what} ({error.split(':')[0]}): {hint}")
            else:
                self.killswitch.trigger("command failed or denied")
        elif cmd.verb == "note":
            await s.publish_tasks()
        elif cmd.verb in MUTATING:
            self._recoveries = 0
            if self.recording is not None and timing.extra.get("verdict") in ("allow", "confirm"):
                hit = None
                if cmd.verb in COORD_VERBS:
                    x, y = ("x1", "y1") if cmd.verb == "drag" else ("x", "y")
                    hit = self._hit(cmd.args[x], cmd.args[y])
                self.recording.acknowledge(cmd, hit)

    def _pointing(self, cmd, frame):
        """(point, frame seq, what this turn's table saw there) for a pixel
        click, double click, drag, mouse press or release: "hit" (an entry is
        under it), "miss" (a complete table has none), "cut" (a truncated
        table has none) or "none" (no table); "pointed" instead of the last
        two for an instant command, whose click lands where the person
        pointed; (None, seq, "unknown") for a mouse press or release where
        the pointer is unknown. (None, seq, "") for any other line."""
        point = pointer_point(cmd)
        if point is None:
            mouse, point = self.mouse_point(cmd)
            if not mouse:
                return None, frame.seq, ""
            if point is None:
                return None, frame.seq, "pointed" if self.user_pointed else "unknown"
        table = self.table
        if table is not None and self._hit(*point) is not None:
            return point, frame.seq, "hit"
        if table is not None and not table.truncated:
            return point, frame.seq, "miss"
        if self.user_pointed:
            return point, frame.seq, "pointed"
        return point, frame.seq, "none" if table is None else "cut"

    def refuses_long_type(self, cmd, timing, assessment) -> bool:
        """A Windows Drive `type` line over WINDOWS_DRIVE_TYPE_CHARS is refused
        before it gets a command id or reaches the gate. The rest of the turn
        is skipped (a Return after it must not submit half a text) and the
        model is told to split the line; refused too often in a row, the task
        stops, as for a client refusal."""
        s = self.executor.s
        why = type_too_long(cmd, s.mode, s.platform)
        if why is None:
            return False
        self._not_run(cmd)
        if assessment is not None:
            assessment.cancel()
        timing.dispatched_t = self.clock.now()
        timing.extra["verdict"] = "deny"
        timing.extra["type_too_long"] = True
        self.confirmed.append(f"type ({len(cmd.args['text'])} characters) (refused: too long for Windows Drive)")
        self.print(f"  REFUSED type of {len(cmd.args['text'])} characters: over {WINDOWS_DRIVE_TYPE_CHARS}")
        self._log("type_too_long", chars=len(cmd.args["text"]))
        self._finish_timing(timing)
        self._done_summary = None
        self._refused_turn = True
        self.interrupt("command rejected")
        if self._recoveries < MAX_RECOVERIES:
            self._recoveries += 1
            self.feedback.append(why)
        else:
            self.killswitch.trigger("command failed or denied")
        return True

    async def report(self, timing):
        cmd_id = timing.extra.get("cmd_id")
        if cmd_id is None:
            # Refused in the brain before it got a command id (a system
            # shortcut in Background mode, guide mode, a drawing past its
            # limit): the client never ran it, so there is nothing to time.
            # Outside dry-run such a line still gets an app-response watcher,
            # and report_updates used to crash the task here (public #1226).
            return
        c = timing.clocks()
        await self.executor.s.emit(
            "clock.report",
            cmd_id=cmd_id,
            obs=c["observation"],
            net=c["transport"],
            inf=c["inference"],
            line=c["line"],
            disp=c["dispatch"],
            app=c["app_response"],
            fb=c["feedback"],
        )

    async def report_updates(self):
        """Re-send clocks that gained app response or feedback since."""
        for t in self.timings:
            if t.app_response_t is not None and t.extra.get("reported") != (
                t.app_response_t,
                t.feedback_t,
            ):
                await self.report(t)
                t.extra["reported"] = (t.app_response_t, t.feedback_t)

    async def run(self, task):
        """026-B5 review round 2: a question back keeps the conversation
        going. WireSink emitted the question with its question_id and opened
        the one binding window; the task stays active (not done) until the
        person answers through that exact follow-up recording, which starts
        the same task again with origin follow_up."""
        sink = self.executor
        sink.request_text = task
        sink.awaiting_answer = False
        result = await super().run(task)
        self.awaiting_answer = result.status == "asked" and bool(sink.awaiting_answer)
        if sink.awaiting_answer and not self.awaiting_answer:
            # A question line went out but the turn did not end as asked:
            # nothing may claim that window.
            sink.s.followup_cancel_all("the question did not end the turn")
        await self.report_updates()
        return result

    async def _turn(self, turn):
        result = await super()._turn(turn)
        await self.report_updates()
        return result

    async def raw(self, lines, *, task="Direct commands"):
        frame = self.ring.newest()
        if not frame or not lines:
            raise ValueError("need a frame and at least one command")
        if any("\n" in line or "\r" in line for line in lines):
            raise ValueError("invalid command batch")
        # The table read for this frame, as a planner turn waits for it
        # (BrainLoop._turn): the client sends it just after the frame.
        table = await self.elements.wait_for(frame.seq, frame.width, frame.height) if self.elements else None
        commands = [parse_line(line, width=frame.width, height=frame.height, elements=table) for line in lines]
        if any(not isinstance(c, Command) for c in commands):
            raise ValueError("invalid command batch")
        self.task = task
        # Keys an earlier act holds down turn these lines into chords, as in a turn.
        self._planned_held = set(self.gate.held)
        async with self.acting():
            try:
                for i, line in enumerate(lines, 1):
                    # One frame and one table for this line's parsing, safety
                    # check and dispatch: an earlier line of the batch may have
                    # opened a dialog or resized the screen, and the newest
                    # frame and its matching table must describe the same
                    # controls the line is assessed and sent against.
                    current = self.ring.newest() or frame
                    self.table = (
                        await self.elements.wait_for(current.seq, current.width, current.height)
                        if self.elements
                        else None
                    )
                    # The gate names what a pixel click lands on from this
                    # table (`_plan`, then the name and dialog floors). A
                    # direct command has no task words for the offline
                    # decider to score, so without it a click on Send ran as
                    # an ordinary click (public #1573).
                    cmd = parse_line(line, width=current.width, height=current.height, elements=self.table)
                    if not isinstance(cmd, Command):
                        raise ValueError("invalid command batch")
                    t = self.clock.now()
                    await self._dispatch(cmd, ActionTiming(1, i, cmd.raw, current.t, t, t, t, t), current)
                    last = self.timings[-1].extra
                    if self.interrupted.is_set() or last["verdict"] == "deny" and not last.get("soft"):
                        break
            finally:
                # MCP act, Live act and Insert end here, and the caller then goes
                # back to Listening: never leave the mouse button down.
                await self._let_go_bounded("direct commands ended")
        return self.confirmed

    async def _release_after_stalled_move(self):
        """The move back stalled: send `release mouse` without waiting for
        its acknowledgement. The client runs lines in order, so the button
        goes up after the move, where it went down."""
        s = self.executor.s
        frame = self.ring.newest()
        if s.local or frame is None:
            return
        s.serial += 1
        s.cmd_id = f"c_{s.serial:012d}"
        item = dict(cmd_id=s.cmd_id, line="release mouse", seq=frame.seq, frame_seq=frame.seq, mode=s.mode)
        await s.emit("computer.commands", cmds=[item])
