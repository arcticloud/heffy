"""`doctor --json`: one JSON object a person or a coding agent can read.

The schema (version 1) is documented in skills/heffy/SKILL.md and stays
stable: fields may be added, none are renamed or removed without a new
`schema` number.

    {
      "schema": 1,
      "name": "heffy",
      "version": "0.2.0",          # this brain package
      "ok": true,                  # every check with "required": true is ok
      "checks": {
        "brain":       {...},      # the brain answers on 127.0.0.1:<port>
        "app":         {...},      # the Heffy app is connected to that brain
        "screen":      {...},      # a screen frame is there and the app does not hold it
        "model":       {...},      # the provider takes the key and offers the selected model
        "speech":      {...},      # speech-to-text can run (optional)
        "permissions": {...},      # microphone and input limits (optional)
        "safety":      {...},      # confirmations and Drive, as the app set them (information)
        "compatibility": {...}     # this PC can run Heffy (stable preflight reason codes)
      },
      "fixes": ["..."]             # what to do, in order, each once
    }

Every check is {"ok", "required", "status", "detail", "fix"}. `status` is a
short fixed word (listed per check below), `detail` and `fix` are plain
sentences, `fix` is null when there is nothing to do.

What the app uses (its model, its keys, its speech model) is known only to
the brain the app started, so the screen, model, speech and safety checks ask
that brain over its owner-only control channel (op "health", read only).
Keys are never read or printed here: the brain says "present" or "missing".
The model check is the brain's last check of the selected model with its
provider (op "check_model": the provider's free model list, no tokens),
made again when it is older than health.MODEL_CHECK_FRESH_S.
"""

from __future__ import annotations

import asyncio
import json
import sys
import time
from pathlib import Path

from . import __version__
from .config import split_spec

SCHEMA = 1
START_APP = "Start Heffy from the Start menu and leave it running, then run this check again."


def check(ok: bool, status: str, detail: str, fix: str | None = None, *, required: bool = True) -> dict:
    return {"ok": ok, "required": required, "status": status, "detail": detail, "fix": None if ok else fix}


async def _request(path: Path, payload: dict, timeout: float = 5.0) -> dict | None:
    """One control request; None when nothing answers at `path`. Reads the
    Windows endpoint file as heffy.mcp.Bridge does, without importing the
    MCP server (seconds of start-up for a check)."""
    if sys.platform == "win32":
        try:
            endpoint = json.loads(Path(path).read_text(encoding="utf-8"))
            port, token = int(endpoint["port"]), endpoint["token"]
            if not isinstance(token, str):
                return None
            async with asyncio.timeout(timeout):
                reader, writer = await asyncio.open_connection("127.0.0.1", port, limit=1 << 20)
        except (OSError, ValueError, KeyError, TypeError, TimeoutError):
            return None
        payload = {**payload, "token": token}
    else:
        try:
            async with asyncio.timeout(timeout):
                reader, writer = await asyncio.open_unix_connection(str(path), limit=1 << 20)
        except (OSError, TimeoutError):
            return None
    try:
        writer.write(json.dumps(payload).encode() + b"\n")
        await writer.drain()
        async with asyncio.timeout(timeout):
            line = await reader.readline()
        answer = json.loads(line)
        return answer if isinstance(answer, dict) else {"error": "malformed answer"}
    except (OSError, ValueError, TimeoutError):
        return {"error": "no answer"}
    finally:
        writer.close()


def _ask(port: int, op: str, timeout: float) -> dict | None:
    from .server import socket_path

    try:
        path = socket_path(port)
    except OSError as exc:  # ~/.heffy is not private (POSIX)
        return {"error": str(exc)}
    return asyncio.run(_request(path, {"op": op}, timeout))


def ask_brain(port: int) -> dict | None:
    """The brain's answer to op "health", or None when no brain listens."""
    return _ask(port, "health", 5.0)


def ask_model_check(port: int) -> dict | None:
    """The brain checks its model with the provider now (op "check_model")."""
    return _ask(port, "check_model", 60.0)


def _port_open(port: int) -> bool:
    import socket

    with socket.socket() as s:
        s.settimeout(0.3)
        return s.connect_ex(("127.0.0.1", port)) == 0


_KNOWN_ERRORS = ("unauthorized", "unknown operation", "connect only one app for MCP control")


def brain_and_app(answer: dict | None, port: int, port_open: bool) -> tuple[dict, dict, dict | None]:
    """(brain check, app check, the brain's health or None).

    brain status: running | not_running | not_heffy | stale | unresponsive
    app status:   connected | not_connected | several"""
    where = f"127.0.0.1:{port}"
    not_connected = check(False, "not_connected", "The Heffy app is not connected to a brain.", START_APP)
    if answer is None:
        if port_open:
            brain = check(
                False,
                "not_heffy",
                f"Something listens on {where}, but it is not a Heffy brain this user started.",
                f"Close the program that uses port {port}, then start Heffy from the Start menu.",
            )
        else:
            brain = check(False, "not_running", f"No brain is running on {where}.", START_APP)
        return brain, not_connected, None
    if answer.get("error") == "unauthorized":
        brain = check(
            False,
            "stale",
            f"The brain on {where} did not accept this user's control token.",
            "Quit Heffy from its tray icon and start it again from the Start menu.",
        )
        return brain, not_connected, None
    error = answer.get("error")
    if error is not None and error not in _KNOWN_ERRORS:
        # Not an answer: the socket timed out, closed or sent nonsense, or the
        # folder is not private. Only an older brain's "unknown operation" is
        # a running brain without op "health".
        brain = check(
            False,
            "unresponsive",
            f"The brain on {where} did not give a usable answer ({error}).",
            "Quit Heffy from its tray icon and start it again from the Start menu.",
        )
        return brain, not_connected, None
    running = check(True, "running", f"The brain is running on {where}.")
    if answer.get("offline"):
        app = check(
            False,
            "not_connected",
            "A brain is running, but no app is connected to it, so nothing is shared and nothing can act.",
            START_APP,
        )
        return running, app, None
    if error == "connect only one app for MCP control":
        app = check(
            False,
            "several",
            "More than one app is connected to this brain, so it cannot tell which one to report on.",
            "Close the other Heffy windows or clients and keep one app running.",
        )
        return running, app, None
    app = check(True, "connected", "The Heffy app is connected to the brain.")
    value = answer.get("value")
    if error is not None or not isinstance(value, dict):
        # An older brain without op "health": running and connected, the rest unknown.
        return running, app, None
    return running, app, value


def screen_check(health: dict | None) -> dict:
    """status: ready | held | no_frames | stale | unknown. heffy_observe fails
    in every case but ready, so the check is required."""
    if health is None or not isinstance(health.get("screen"), dict):
        return check(False, "unknown", "The screen is unknown until the app is connected.", START_APP)
    screen = health["screen"]
    if screen.get("held"):
        return check(
            False,
            "held",
            f"The app is not showing Heffy the screen right now ({screen['held']}), so Heffy can neither see nor act.",
            "Close the Heffy panel or the window you hid from Heffy, or wait until the app shows the screen again.",
        )
    if not screen.get("frames"):
        return check(
            False,
            "no_frames",
            "The app is connected, but it has not sent a picture of the screen yet, so Heffy cannot see it.",
            "Wait a few seconds after Heffy starts. If it stays like this, quit Heffy from its tray icon and start it again.",
        )
    if screen.get("stale"):
        return check(
            False,
            "stale",
            "Heffy was just stopped, and the app has not sent a new picture of the screen since, so Heffy would be looking at an old one.",
            "Wait a few seconds and run doctor again. If it stays like this, quit Heffy from its tray icon and start it again.",
        )
    return check(True, "ready", "The app is sending the screen, so Heffy can see it.")


_UNREACHABLE = {"network", "timeout", "not-running"}


def _fresh(result, spec: str) -> bool:
    from .health import MODEL_CHECK_FRESH_S

    from .cli import LOCAL_SERVERS

    # A failure is asked again (the person has just fixed it), and so is a
    # local server (it may have stopped since): only a pass of a hosted
    # provider is kept.
    return (
        isinstance(result, dict)
        and result.get("spec") == spec
        and result.get("ok") is True
        and result.get("listed") is not False
        and split_spec(spec)[0] not in LOCAL_SERVERS
        and isinstance(result.get("at"), (int, float))
        and 0 <= time.time() - result["at"] <= MODEL_CHECK_FRESH_S
    )


def model_check(health: dict | None, cfg, port: int = 8765, check_now=None, plan=None) -> dict:
    """status: ready | not_set | key_missing | key_rejected | no_credit |
    model_missing | server_down | unreachable | check_failed | not_signed_in |
    unchecked | unknown"""
    if health is None:
        return check(False, "unknown", "The model is unknown until the app is connected.", START_APP)
    spec = str(health.get("provider") or "")
    vendor, model = split_spec(spec)
    if vendor in ("", "none", "off"):
        return check(
            False,
            "not_set",
            "No model is chosen, so Heffy cannot plan anything.",
            "Open Heffy, go to Settings > Models and connect a model.",
        )
    if health.get("provider_key") == "missing":
        return check(
            False,
            "key_missing",
            f"Heffy uses {spec}, but its key is not saved, so every request fails.",
            "Open Heffy, go to Settings > API keys and paste the key, or pick another model in Settings > Models.",
        )
    if vendor in ("chatgpt", "codex"):
        signed_in = plan(cfg) if plan else _chatgpt_signed_in(cfg)
        if not signed_in:
            return check(
                False,
                "not_signed_in",
                f"Heffy uses your ChatGPT plan ({spec}), but the Codex CLI is not signed in with ChatGPT.",
                "Run codex login in a terminal, then try again.",
            )
        return check(True, "ready", f"Heffy plans with {spec}.")
    if vendor == "fake":
        return check(True, "ready", f"Heffy plans with {spec}.")
    from .connect import LISTABLE

    if vendor not in LISTABLE:
        return check(
            False,
            "unchecked",
            f"Heffy plans with {spec}, but doctor has no model list of this provider to check it against, so it cannot say the model is ready.",
            "Open Heffy, go to Settings > Models and pick a model of a provider it can check.",
        )
    result = health.get("model_check")
    if not _fresh(result, spec):
        answer = (check_now or ask_model_check)(port)
        result = answer.get("value") if isinstance(answer, dict) else None
    if not isinstance(result, dict) or not result.get("checked"):
        return check(
            False,
            "check_failed",
            f"Heffy uses {spec}, but the brain could not check it with the provider.",
            "Open Heffy, go to Settings > Models and press Check connection.",
        )
    if result.get("ok") and result.get("listed") is not False:
        return check(True, "ready", f"Heffy plans with {spec}. The provider took the key and offers this model.")
    problem = result.get("problem")
    message = str(result.get("message") or "").strip()
    from .cli import LOCAL_SERVERS

    if problem == "key":
        status, fix = "key_rejected", "Open Heffy, go to Settings > API keys and paste a working key."
    elif problem == "credit":
        status, fix = "no_credit", "Add credit or a payment method with the provider, then run this check again."
    elif problem == "model" or result.get("listed") is False:
        status, fix = "model_missing", "Open Heffy, go to Settings > Models and pick a model from the provider's list."
        message = message or f"The provider does not offer {model} to this key."
    elif problem == "vision":
        status, fix = "no_vision", "Open Heffy, go to Settings > Models and pick a model that sees images."
        message = message or f"The provider says {model} takes no images, and Heffy has to see the screen."
    elif problem == "url":
        status, fix = (
            "check_failed",
            "Open Heffy, go to Settings > Models and check the server address you gave for this model.",
        )
    elif problem in _UNREACHABLE and vendor in LOCAL_SERVERS:
        name, start = LOCAL_SERVERS[vendor]
        status, fix = "server_down", f"Start {name} ({start}) and load {model}."
    elif problem in _UNREACHABLE:
        status, fix = "unreachable", "Check the internet connection, then run this check again."
    else:
        status, fix = "check_failed", "Open Heffy, go to Settings > Models and press Check connection."
    detail = f"Heffy uses {spec}, and the last check with the provider failed." + (f" {message}" if message else "")
    return check(False, status, detail, fix)


def _chatgpt_signed_in(cfg) -> bool:
    from .cli import chatgpt_plan_check

    line, _ = chatgpt_plan_check(cfg)
    return "signed in with ChatGPT" in line


def speech_check(health: dict | None) -> dict:
    """status: ready | off | not_ready | unknown (never required: typing works)"""
    if health is None or not isinstance(health.get("speech"), dict):
        return check(False, "unknown", "Speech is unknown until the app is connected.", START_APP, required=False)
    s = health["speech"]
    spec = s.get("stt")
    if s.get("where") == "off":
        return check(
            False,
            "off",
            "Voice is off. Typing works.",
            "To talk to Heffy, pick a speech model in Settings > Voice.",
            required=False,
        )
    if s.get("ready"):
        where = {
            "device": "on this computer, so your voice never leaves it",
            "hosted": "by a speech service, so your voice is sent there",
            "scripted": "by a test script",
        }.get(s.get("where"), "")
        return check(True, "ready", f"Voice uses {spec}. Speech is turned into text {where}.", required=False)
    return check(
        False,
        "not_ready",
        f"Voice is set to {spec}, but it cannot run yet.",
        s.get("problem") or "Open Settings > Voice and pick a speech model again.",
        required=False,
    )


def _windows_microphone() -> str:
    """ "allowed", "blocked" or "unknown": the Windows privacy switches for
    the microphone (the whole device, this user, and desktop apps)."""
    try:
        import winreg
    except ImportError:
        return "unknown"
    base = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone"
    places = [
        (winreg.HKEY_LOCAL_MACHINE, base),
        (winreg.HKEY_CURRENT_USER, base),
        (winreg.HKEY_CURRENT_USER, base + r"\NonPackaged"),
    ]
    seen = False
    for root, key in places:
        try:
            with winreg.OpenKey(root, key) as k:
                value, _ = winreg.QueryValueEx(k, "Value")
        except OSError:
            continue
        seen = True
        if str(value).lower() == "deny":
            return "blocked"
    return "allowed" if seen else "unknown"


def _elevated() -> bool:
    try:
        import ctypes

        return bool(ctypes.windll.shell32.IsUserAnAdmin())
    except Exception:
        return False


def permissions_check(microphone=None, elevated=None) -> dict:
    """status: ok | microphone_blocked | needs_permissions (macOS)"""
    if sys.platform == "win32":
        mic = (microphone or _windows_microphone)()
        admin = (elevated or _elevated)()
        limit = (
            ""
            if admin
            else " Heffy cannot click or type into windows that run as administrator; Windows keeps them apart."
        )
        if mic == "blocked":
            return check(
                False,
                "microphone_blocked",
                "Windows blocks the microphone for desktop apps, so Heffy cannot hear you." + limit,
                "Open Windows Settings > Privacy & security > Microphone and turn on Microphone access "
                "and Let desktop apps access your microphone.",
                required=False,
            )
        return check(
            True,
            "ok",
            "Screen capture needs no permission on Windows. The microphone is not blocked." + limit,
            required=False,
        )
    from .cli import _perm_checks

    missing = [name for name, status, _ in _perm_checks() if status != "ok" and name != "Microphone"]
    if missing:
        return check(
            False,
            "needs_permissions",
            "Not granted yet: " + ", ".join(missing) + ".",
            "Run the doctor without --json to see how to grant them.",
            required=False,
        )
    return check(True, "ok", "Every permission Heffy needs is granted.", required=False)


def safety_check(health: dict | None) -> dict:
    """status: confirmations_on | confirmations_off | unknown. Information
    only: an agent cannot change these, only the person in the app can."""
    if health is None:
        return check(False, "unknown", "The safety settings are unknown until the app is connected.", required=False)
    on = bool(health.get("confirmations"))
    drive = "allowed" if health.get("drive_consent") else "not allowed"
    words = "Heffy asks you" if on else "Confirmations are off in the app, so Heffy does not ask"
    return check(
        True,
        "confirmations_on" if on else "confirmations_off",
        f"{words} before it sends, deletes, pays or enters a password. Drive mode (moving your mouse) is {drive}.",
        required=False,
    )


def preflight_check(probes=None) -> dict:
    """status: ready | blocked | not_applicable. Uses the shared preflight
    codes; blocked carries the stable code in detail and one action in fix."""
    from .preflight_codes import blocker, inspect, message

    current = inspect(probes)
    if current is None:
        return check(
            True,
            "not_applicable",
            "This Windows compatibility check does not apply on this system.",
            required=False,
        )
    code = blocker(current)
    if code is None:
        return check(True, "ready", "This PC meets Heffy's requirements.")
    sentence, action = message(code)
    return check(False, "blocked", f"{code}: {sentence}", action)


def report(
    cfg,
    port: int = 8765,
    *,
    ask=None,
    port_open=None,
    check=None,
    plan=None,
    microphone=None,
    elevated=None,
    preflight_probes=None,
) -> dict:
    answer = (ask or ask_brain)(port)
    is_open = (port_open or _port_open)(port) if answer is None else True
    brain, app, health = brain_and_app(answer, port, is_open)
    checks = {
        "brain": brain,
        "app": app,
        "screen": screen_check(health),
        "model": model_check(health, cfg, port, check, plan),
        "speech": speech_check(health),
        "permissions": permissions_check(microphone, elevated),
        "safety": safety_check(health),
        "compatibility": preflight_check(preflight_probes),
    }
    if health and health.get("version") and health["version"] != __version__:
        brain["detail"] += f" It is version {health['version']}."
    fixes: list[str] = []
    for c in checks.values():
        if c["fix"] and c["fix"] not in fixes:
            fixes.append(c["fix"])
    return {
        "schema": SCHEMA,
        "name": "heffy",
        "version": __version__,
        "ok": all(c["ok"] for c in checks.values() if c["required"]),
        "checks": checks,
        "fixes": fixes,
    }
