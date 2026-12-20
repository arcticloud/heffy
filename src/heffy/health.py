"""What a running brain says about itself, for `doctor --json` (op "health").

Read only: the model it plans with and whether that model's key reached it
(present or missing, never the key), the last check of that model with its
provider, whether a screen frame is there for heffy_observe, the speech
model and whether it can run, the input mode and the safety switches.
Nothing here changes a setting, and nothing names a key's value or where it
came from.

Op "check_model" asks the provider for its model list with the key the app
gave the brain (free: no tokens are spent) and keeps the answer, so the next
doctor run within MODEL_CHECK_FRESH_S reuses it.
"""

from __future__ import annotations

import asyncio
import time

from . import __version__
from .config import split_spec

MODEL_CHECK_FRESH_S = 300.0


def key_state(cfg, spec: str) -> str:
    """ "not_needed", "present" or "missing" for the key `spec` runs on."""
    from .cli import _key_vendor

    vendor = _key_vendor(spec)
    if vendor is None:
        return "not_needed"
    return "present" if cfg.api_key(vendor) is not None else "missing"


def speech_state(cfg) -> dict:
    """{"stt", "where", "ready", "problem"}: where the audio goes and whether
    speech-to-text can run now. Sends no audio."""
    from .audio import local_speech

    spec = cfg.stt or "off"
    vendor, _ = split_spec(spec)
    if vendor == "off":
        return {"stt": spec, "where": "off", "ready": False, "problem": None}
    if vendor == "fake":
        return {"stt": spec, "where": "scripted", "ready": True, "problem": None}
    if local_speech.is_local(spec):
        problem = local_speech.problem(spec)
        return {"stt": spec, "where": "device", "ready": problem is None, "problem": problem}
    key = key_state(cfg, spec)
    problem = "The speech service's key did not reach the brain." if key == "missing" else None
    return {"stt": spec, "where": "hosted", "ready": key != "missing", "problem": problem}


def screen_state(session) -> dict:
    """{"frames", "held", "stale"}: heffy_observe needs a frame, no hold (the
    app holds frames while it may not show the screen, and until a new frame
    arrives after that) and, after Stop, a frame shown after it. `held` is the
    app's own short reason; `stale` is true when the newest frame is older than
    the last Stop, the same test heffy_observe waits on."""
    from .server.session import shown_at

    newest = session.ring.newest()
    hold = session.frame_hold(newest)
    after = session.fresh_after
    stale = newest is not None and hold is None and after is not None and shown_at(newest) <= after
    return {"frames": newest is not None, "held": hold[0] if hold else None, "stale": stale}


def listed(model: str, models: list[dict], vendor: str = "") -> bool:
    """The selected model is in the provider's list. Only Ollama adds
    ":latest" to a name without a tag; for every other provider the id must
    match exactly."""
    ids = {str(m.get("id")) for m in models}
    return model in ids or (vendor == "ollama" and ":" not in model and f"{model}:latest" in ids)


def blind(model: str, models: list[dict], vendor: str = "") -> bool:
    """The provider's own list says the selected model takes no images
    (`vision` false; unknown is not blind)."""
    for m in models:
        mid = str(m.get("id"))
        if mid == model or (vendor == "ollama" and ":" not in model and mid == f"{model}:latest"):
            return m.get("vision") is False
    return False


def _check_now(cfg, spec: str, transport=None) -> dict:
    from . import connect
    from .cli import _key_vendor

    vendor, model = split_spec(spec)
    key_vendor = _key_vendor(spec)
    key = cfg.api_key(key_vendor) if key_vendor else None
    base_url = None
    if vendor == "openai-compatible":
        # The address the planner uses (the app's setting); connect checks it again.
        key = cfg.api_key("openai-compatible")
        try:
            base_url = cfg.base_url("openai-compatible") or None
        except ValueError as exc:
            return {"vendor": vendor, "model": model, "ok": False, "problem": "url", "message": str(exc)}
    return connect.check(vendor, cfg, model=model, key=key, base_url=base_url, do_ping=False, transport=transport)


async def check_model(session, run=None) -> dict:
    """Ask the provider whether it takes the key and offers the selected
    model; keep the result on the session. Providers without a model list
    (the test provider, the ChatGPT plan) are reported as not checked."""
    from . import connect

    cfg = session.cfg
    spec = str(cfg.provider or "")
    vendor, model = split_spec(spec)
    result = {
        "spec": spec,
        "checked": False,
        "ok": None,
        "problem": None,
        "message": "",
        "listed": None,
        "at": time.time(),
    }
    if vendor in connect.LISTABLE and model:
        answer = await asyncio.to_thread(run or _check_now, cfg, spec)
        models = answer.get("models") or []
        found = listed(model, models, vendor) if answer.get("ok") else None
        problem = answer.get("problem")
        if answer.get("ok") and not found:
            problem = "model"
        elif found and blind(model, models, vendor):
            problem = "vision"  # the list says it takes no images, and Heffy sends the screen
        result.update(
            checked=True,
            ok=bool(answer.get("ok")) and bool(found) and problem != "vision",
            problem=problem,
            message=str(answer.get("message") or ""),
            listed=found,
            at=time.time(),
        )
    session.model_check = result
    return result


def brain_health(session) -> dict:
    cfg = session.cfg
    return {
        "version": __version__,
        "provider": cfg.provider,
        "provider_key": key_state(cfg, cfg.provider),
        "model_check": getattr(session, "model_check", None),
        "screen": screen_state(session),
        "speech": speech_state(cfg),
        "mode": session.mode,
        "modes": sorted(session.modes),
        "confirmations": bool(session.confirmations),
        "drive_consent": bool(session.consent),
    }
