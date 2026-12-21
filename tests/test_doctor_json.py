"""`doctor --json`: the schema skills/heffy/SKILL.md documents, built from
the running brain's read-only health answer. No network, no real brain."""

from __future__ import annotations

import json
from types import SimpleNamespace

import pytest

from heffy import __version__, cli, doctor_report
from heffy.config import Config

CHECKS = ["brain", "app", "screen", "model", "speech", "permissions", "safety", "compatibility"]
FIELDS = {"ok", "required", "status", "detail", "fix"}
READY_PREFLIGHT = SimpleNamespace(
    platform="win32",
    windows_version=lambda: (10, 22_631),
    machine=lambda: "AMD64",
    s_mode=lambda: False,
    disk=lambda: (8 * 1024 * 1024 * 1024, True),
    webview2=lambda: True,
    writable=lambda: True,
    writable_local=lambda: True,
    first_run=lambda: True,
)


def health(**over):
    value = {
        "version": __version__,
        "provider": "openrouter:google/gemini-3.1-flash-lite",
        "provider_key": "present",
        "speech": {"stt": "parakeet:v3", "where": "device", "ready": True, "problem": None},
        "mode": "background",
        "modes": ["background", "dry-run", "guide"],
        "confirmations": True,
        "drive_consent": False,
        "screen": {"frames": True, "held": None},
        "model_check": None,
    }
    value.update(over)
    return {"value": value}


def checked(ok=True, problem=None, listed=True, spec="openrouter:google/gemini-3.1-flash-lite", age=0.0):
    import time

    return {"spec": spec, "checked": True, "ok": ok, "problem": problem, "listed": listed, "at": time.time() - age}


def build(answer, **kw):
    kw.setdefault("port_open", lambda _p: False)
    kw.setdefault("microphone", lambda: "allowed")
    kw.setdefault("elevated", lambda: False)
    kw.setdefault("plan", lambda _cfg: False)
    kw.setdefault("check", lambda _port: {"value": checked()})
    kw.setdefault("preflight_probes", READY_PREFLIGHT)
    return doctor_report.report(Config(), 8765, ask=lambda _port: answer, **kw)


def test_the_schema_is_stable():
    r = build(health())
    assert set(r) == {"schema", "name", "version", "ok", "checks", "fixes"}
    assert r["schema"] == 1 and r["name"] == "heffy" and r["version"] == __version__
    assert list(r["checks"]) == CHECKS
    for name, c in r["checks"].items():
        assert set(c) == FIELDS, name
        assert isinstance(c["ok"], bool) and isinstance(c["required"], bool)
        assert c["status"].replace("_", "").isalpha() and c["detail"].endswith(".")
    assert [n for n, c in r["checks"].items() if c["required"]] == ["brain", "app", "screen", "model", "compatibility"]
    json.dumps(r)  # plain JSON


def test_a_ready_app_is_ok_with_nothing_to_fix(monkeypatch):
    monkeypatch.setattr(doctor_report.sys, "platform", "win32")
    r = build(health())
    assert r["ok"] is True and r["fixes"] == []
    assert {n: c["status"] for n, c in r["checks"].items()} == {
        "brain": "running",
        "app": "connected",
        "screen": "ready",
        "model": "ready",
        "speech": "ready",
        "permissions": "ok",
        "safety": "confirmations_on",
        "compatibility": "ready",
    }
    assert "never leaves" in r["checks"]["speech"]["detail"]


def test_no_brain_says_start_the_app_once(monkeypatch):
    monkeypatch.setattr(doctor_report.sys, "platform", "win32")
    r = build(None)
    assert r["ok"] is False
    assert r["checks"]["brain"]["status"] == "not_running"
    assert r["checks"]["app"]["status"] == "not_connected"
    assert r["checks"]["model"]["status"] == "unknown"
    assert r["fixes"] == [doctor_report.START_APP]  # one fix, not one per check


def test_another_program_on_the_port_is_named():
    r = build(None, port_open=lambda _p: True)
    assert r["checks"]["brain"]["status"] == "not_heffy"
    assert "port 8765" in r["checks"]["brain"]["fix"]


@pytest.mark.parametrize(
    "answer, brain, app",
    [
        ({"error": "unauthorized"}, "stale", "not_connected"),
        ({"offline": True}, "running", "not_connected"),
        ({"error": "connect only one app for MCP control"}, "running", "several"),
        ({"error": "unknown operation"}, "running", "connected"),  # an older brain
    ],
)
def test_what_the_brain_answers(answer, brain, app):
    r = build(answer)
    assert r["checks"]["brain"]["status"] == brain
    assert r["checks"]["app"]["status"] == app
    assert r["ok"] is False


def test_a_missing_key_points_to_the_api_keys_page():
    r = build(health(provider_key="missing"))
    model = r["checks"]["model"]
    assert model["status"] == "key_missing" and not model["ok"]
    assert "Settings > API keys" in model["fix"]
    assert r["ok"] is False


def test_a_local_model_needs_its_server():
    down = {"value": checked(ok=False, problem="not-running", listed=None, spec="ollama:qwen3-vl")}
    r = build(health(provider="ollama:qwen3-vl", provider_key="not_needed"), check=lambda _p: down)
    assert r["checks"]["model"]["status"] == "server_down"
    up = {"value": checked(spec="ollama:qwen3-vl")}
    ok = build(health(provider="ollama:qwen3-vl", provider_key="not_needed"), check=lambda _p: up)
    assert ok["checks"]["model"]["status"] == "ready"


def test_the_chatgpt_plan_needs_a_signed_in_codex():
    r = build(health(provider="chatgpt:gpt-6.2-sol", provider_key="not_needed"))
    assert r["checks"]["model"]["status"] == "not_signed_in"
    ok = build(health(provider="chatgpt:gpt-6.2-sol", provider_key="not_needed"), plan=lambda _c: True)
    assert ok["checks"]["model"]["ok"]


def test_speech_is_optional():
    off = build(health(speech={"stt": "off", "where": "off", "ready": False, "problem": None}))
    assert off["checks"]["speech"]["status"] == "off" and off["ok"] is True
    assert "Settings > Voice" in off["checks"]["speech"]["fix"]
    missing = {"stt": "parakeet:v3", "where": "device", "ready": False, "problem": "Download it in Settings > Voice."}
    r = build(health(speech=missing))
    assert r["checks"]["speech"]["status"] == "not_ready" and r["checks"]["speech"]["fix"] == missing["problem"]
    assert r["ok"] is True


def test_a_blocked_microphone_and_confirmations_off(monkeypatch):
    monkeypatch.setattr(doctor_report.sys, "platform", "win32")
    r = build(health(confirmations=False), microphone=lambda: "blocked")
    assert r["checks"]["permissions"]["status"] == "microphone_blocked"
    assert "Privacy & security > Microphone" in r["checks"]["permissions"]["fix"]
    assert "administrator" in r["checks"]["permissions"]["detail"]
    assert r["checks"]["safety"]["status"] == "confirmations_off" and r["checks"]["safety"]["ok"]
    assert r["ok"] is True


def test_cli_prints_json_and_exits_1_when_not_ready(monkeypatch, capsys):
    # The compatibility check is injected through the same entry point the
    # CLI reaches it by (preflight_codes.live_probes), so this test never
    # reads this PC's live Windows state (Sol review round 2).
    import heffy.preflight_codes as pc
    from heffy import home

    monkeypatch.setattr(pc, "live_probes", lambda: READY_PREFLIGHT)
    monkeypatch.setattr(home, "require_normal_user", lambda: None)
    monkeypatch.setattr(doctor_report, "ask_brain", lambda _port: None)
    monkeypatch.setattr(doctor_report, "_port_open", lambda _port: False)
    monkeypatch.setattr(doctor_report, "_windows_microphone", lambda: "allowed")
    monkeypatch.setattr(doctor_report, "_perm_checks", lambda: [], raising=False)
    monkeypatch.setattr(cli, "_perm_checks", lambda: [])
    assert cli.main(["doctor", "--json", "--port", "8799"]) == 1
    out = json.loads(capsys.readouterr().out)
    assert out["checks"]["brain"]["detail"] == "No brain is running on 127.0.0.1:8799."
    assert out["checks"]["compatibility"]["status"] == "ready"
    monkeypatch.setattr(doctor_report, "ask_brain", lambda _port: health())
    monkeypatch.setattr(doctor_report, "ask_model_check", lambda _port: {"value": checked()})
    assert cli.main(["doctor", "--json"]) == 0
    assert json.loads(capsys.readouterr().out)["ok"] is True
    assert cli.main(["doctor", "--json", "--port", "70000"]) == 2


@pytest.mark.parametrize(
    "held, frames, status",
    [("the panel is open over the shared app", True, "held"), (None, False, "no_frames")],
)
def test_a_held_or_missing_screen_is_not_ready(held, frames, status):
    """heffy_observe would fail now, so the doctor must not say ready (Sol review 4)."""
    r = build(health(screen={"frames": frames, "held": held}))
    screen = r["checks"]["screen"]
    assert screen["status"] == status and not screen["ok"] and screen["required"]
    assert r["ok"] is False and screen["fix"] in r["fixes"]
    if held:
        assert held in screen["detail"]


@pytest.mark.parametrize(
    "result, status",
    [
        (checked(ok=False, problem="key"), "key_rejected"),
        (checked(ok=False, problem="credit"), "no_credit"),
        (checked(ok=False, problem="model", listed=False), "model_missing"),
        (checked(ok=True, listed=False), "model_missing"),
        (checked(ok=False, problem="network"), "unreachable"),
        (checked(ok=False, problem="other"), "check_failed"),
    ],
)
def test_a_present_key_is_not_enough(result, status):
    """The model is ready only when the provider took the key and lists the
    selected model in the last connection check (Sol review 5)."""
    r = build(health(), check=lambda _p: {"value": result})
    model = r["checks"]["model"]
    assert model["status"] == status and not model["ok"] and model["fix"]
    assert r["ok"] is False


def test_a_recent_check_is_reused_and_an_old_one_is_redone():
    asked = []

    def check(_port):
        asked.append(1)
        return {"value": checked()}

    r = build(health(model_check=checked(age=30)), check=check)
    assert r["checks"]["model"]["status"] == "ready" and asked == []
    build(health(model_check=checked(age=3600)), check=check)
    assert asked == [1]
    # A check of another model does not count for this one.
    build(health(model_check=checked(spec="openai:gpt-6-luna")), check=check)
    assert asked == [1, 1]


def test_an_unanswered_check_is_not_ready():
    r = build(health(), check=lambda _p: {"error": "no answer"})
    assert r["checks"]["model"]["status"] == "check_failed" and r["ok"] is False


SPEC = "openai-compatible:my-model"


class Stub:
    """Just what health.check_model reads and writes on a session."""

    def __init__(self, cfg):
        self.cfg = cfg
        self.model_check = None


def compatible(monkeypatch, url):
    monkeypatch.delenv("HEFFY_OPENAI_COMPATIBLE_BASE_URL", raising=False)
    monkeypatch.setenv("OPENAI_COMPATIBLE_API_KEY", "sk-compat-" + "5" * 30)
    cfg = Config(provider=SPEC)
    cfg.base_urls["openai-compatible"] = url
    return cfg


def run_check(cfg, handler):
    import asyncio
    import functools

    import httpx

    from heffy import health

    session = Stub(cfg)
    run = functools.partial(health._check_now, transport=httpx.MockTransport(handler))
    result = asyncio.run(health.check_model(session, run=run))
    report = build(health_answer(result), check=lambda _p: {"value": result})
    return result, report["checks"]["model"]


def health_answer(result):
    return health(provider=SPEC, provider_key="present", model_check=result)


def test_an_openai_compatible_model_is_checked_at_its_own_address(monkeypatch):
    """The check asks the address the person gave the app, the same one the
    planner uses, with the app's key (Opus re-review 1)."""
    cfg = compatible(monkeypatch, "https://api.example.com/v1")
    asked = []

    def handler(request):
        asked.append((str(request.url), request.headers.get("authorization", "").startswith("Bearer sk-compat-")))
        return __import__("httpx").Response(200, json={"data": [{"id": "my-model"}, {"id": "other"}]})

    result, model = run_check(cfg, handler)
    assert asked == [("https://api.example.com/v1/models", True)]
    assert result["ok"] is True and model["status"] == "ready", (result, model)


def test_an_openai_compatible_model_without_an_address_says_so(monkeypatch):
    cfg = compatible(monkeypatch, "")

    def handler(request):
        pytest.fail("nothing is asked without an address")

    result, model = run_check(cfg, handler)
    assert result["problem"] == "url"
    assert model["status"] == "check_failed" and "address" in model["fix"], model
    assert "internet" not in model["fix"]


def test_a_latest_tag_is_matched_only_for_ollama():
    """Ollama adds ":latest" to a name without a tag; another server that
    lists only "my-model:latest" does not offer "my-model" (Sol review 2, 6)."""
    from heffy import health

    rows = [{"id": "my-model:latest"}]
    assert health.listed("my-model", rows, "ollama") is True
    assert health.listed("my-model", rows, "openai-compatible") is False
    assert health.listed("my-model", rows, "lmstudio") is False
    assert health.listed("my-model:latest", rows, "openai-compatible") is True
    assert health.listed("my-model", [{"id": "my-model"}], "openai-compatible") is True


def vllm_check(monkeypatch, handler):
    import asyncio
    import functools

    import httpx

    from heffy import health as brain

    monkeypatch.delenv("HEFFY_VLLM_BASE_URL", raising=False)
    session = Stub(Config(provider="vllm:qwen3-vl"))
    run = functools.partial(brain._check_now, transport=httpx.MockTransport(handler))
    result = asyncio.run(brain.check_model(session, run=run))
    spec = {"provider": "vllm:qwen3-vl", "provider_key": "not_needed", "model_check": result}
    report = build(health(**spec), check=lambda _p: {"value": result})
    return result, report["checks"]["model"]


def test_a_vllm_model_is_checked_against_its_server(monkeypatch):
    """vLLM is a supported provider, so a stopped server is not ready (Sol review 2, 3)."""
    import httpx

    asked = []

    def up(request):
        asked.append((str(request.url), "authorization" in request.headers))
        return httpx.Response(200, json={"data": [{"id": "qwen3-vl"}]})

    result, model = vllm_check(monkeypatch, up)
    assert asked == [("http://localhost:8000/v1/models", False)]
    assert result["checked"] and model["status"] == "ready" and model["ok"]

    def down(request):
        raise httpx.ConnectError("refused", request=request)

    result, model = vllm_check(monkeypatch, down)
    assert model["status"] == "server_down" and not model["ok"] and "vllm serve" in model["fix"], model

    result, model = vllm_check(monkeypatch, lambda r: httpx.Response(200, json={"data": [{"id": "other"}]}))
    assert model["status"] == "model_missing" and not model["ok"]


def test_a_provider_that_cannot_be_checked_is_not_ready():
    """A provider with no model list to ask is not reported as ready (Sol review 2, 3)."""
    r = build(health(provider="heuristic:x", provider_key="not_needed"), check=lambda _p: pytest.fail("no list to ask"))
    model = r["checks"]["model"]
    assert model["status"] == "unchecked" and model["ok"] is False and model["fix"]
    assert r["ok"] is False


# ----------------------------------------------------------------- G1 review round
@pytest.mark.parametrize("error", ["no answer", "malformed answer", "~/.heffy is not private"])
def test_a_brain_that_cannot_answer_is_not_called_running_and_connected(error):
    """Only an older brain without op "health" says "unknown operation"; any
    other error is not "running" and "connected" (G4)."""
    r = build({"error": error})
    assert r["checks"]["brain"]["ok"] is False and r["checks"]["brain"]["status"] == "unresponsive"
    assert error in r["checks"]["brain"]["detail"]
    assert r["checks"]["app"]["status"] == "not_connected" and r["ok"] is False


def test_a_failed_check_is_never_reused_and_a_local_server_is_always_asked_live():
    """A failure or a local server's pass is not kept for five minutes: the
    fix is run again and doctor must see it (G3)."""
    asked = []

    def check(_port):
        asked.append(1)
        return {"value": checked()}

    build(health(model_check=checked(ok=False, problem="credit")), check=check)
    assert asked == [1], "a failed check is asked again"
    ollama = "ollama:qwen3-vl"
    build(health(provider=ollama, provider_key="not_needed", model_check=checked(spec=ollama)), check=check)
    assert asked == [1, 1], "a local server is asked live"
    build(health(model_check=checked(age=30)), check=check)
    assert asked == [1, 1], "a recent pass of a hosted provider is still reused"


def test_vllm_model_names_with_image_or_audio_in_them_are_listed(monkeypatch):
    """vLLM serves whatever the person loaded: no chat-name filter (G5)."""
    import httpx

    def up(request):
        return httpx.Response(200, json={"data": [{"id": "/models/qwen3-vl-image-v2"}]})

    monkeypatch.delenv("HEFFY_VLLM_BASE_URL", raising=False)
    from heffy import connect

    models = connect.list_models("vllm", Config(), transport=httpx.MockTransport(up))
    assert [m.id for m in models] == ["/models/qwen3-vl-image-v2"]


def test_a_model_that_cannot_see_images_is_not_ready():
    """The list says the selected model takes no images: Heffy sends the screen (G6)."""
    import asyncio

    import httpx

    from heffy import health as brain

    cfg = Config(provider="deepseek:deepseek-chat")
    cfg.keys = getattr(cfg, "keys", {})

    def handler(request):
        if request.url.path.endswith("/models"):
            return httpx.Response(200, json={"data": [{"id": "deepseek-chat", "input_modalities": ["text"]}]})
        return httpx.Response(404)

    answer = {"ok": True, "models": [{"id": "deepseek-chat", "vision": False}, {"id": "seeing", "vision": True}]}
    for model, want in (("deepseek-chat", "no_vision"), ("seeing", "ready"), ("unknown-vision", "ready")):
        spec = f"deepseek:{model}"
        answer["models"].append({"id": "unknown-vision", "vision": None})
        session = Stub(Config(provider=spec))
        result = asyncio.run(brain.check_model(session, run=lambda _c, _s: dict(answer, models=list(answer["models"]))))
        report = build(
            health(provider=spec, provider_key="present", model_check=result),
            check=lambda _p, _result=result: {"value": _result},
        )
        assert report["checks"]["model"]["status"] == want, (model, report["checks"]["model"])
