"""`heffy connect`: the app's model step checks a key, lists models and
finds local servers, against fake servers only (no network, no key)."""

from __future__ import annotations

import json

import httpx
import pytest

from heffy import connect
from heffy.config import Config
from heffy.providers import ProviderError

KEY = "sk-test-0123456789abcdef"


def transport(routes: dict[str, tuple[int, object]], seen: list | None = None) -> httpx.MockTransport:
    def handle(req: httpx.Request) -> httpx.Response:
        if seen is not None:
            seen.append(req)
        for prefix, (status, body) in routes.items():
            if str(req.url).startswith(prefix):
                return httpx.Response(status, json=body)
        raise httpx.ConnectError("refused", request=req)

    return httpx.MockTransport(handle)


def no_ping(vendor, model, cfg):  # pragma: no cover - replaced per test
    raise AssertionError("no ping expected")


def test_openai_key_is_checked_and_chat_models_listed():
    seen: list[httpx.Request] = []
    t = transport(
        {
            "https://api.openai.com/v1/models": (
                200,
                {
                    "data": [
                        {"id": "gpt-6-luna"},
                        {"id": "text-embedding-3-small"},
                        {"id": "whisper-1"},
                        {"id": "gpt-6"},
                    ]
                },
            )
        },
        seen,
    )
    pinged = []
    r = connect.check(
        "openai", Config(), model="gpt-6-luna", key=KEY, transport=t, pinger=lambda v, m, c: pinged.append((v, m))
    )
    assert r["ok"] is True and r["problem"] is None
    assert [m["id"] for m in r["models"]] == ["gpt-6", "gpt-6-luna"]
    assert pinged == [("openai", "gpt-6-luna")]
    assert seen[0].headers["authorization"] == f"Bearer {KEY}"
    assert KEY not in str(seen[0].url), "the key never goes into a URL"


def test_a_wrong_key_says_so_in_plain_words():
    t = transport({"https://api.openai.com/v1/models": (401, {"error": {"message": "Incorrect API key provided"}})})
    r = connect.check("openai", Config(), model="gpt-6-luna", key=KEY, transport=t, pinger=no_ping)
    assert r["ok"] is False and r["problem"] == "key"
    assert "did not accept this key" in r["message"] and "platform.openai.com" in r["message"]
    assert KEY not in json.dumps(r)


def test_no_key_at_all_is_a_key_problem_without_a_request():
    r = connect.check("anthropic", Config(), key=None, transport=transport({}), pinger=no_ping)
    assert r["problem"] == "key"


@pytest.mark.parametrize(
    ("vendor", "status", "text", "kind"),
    [
        ("openrouter", 402, "HTTP 402 from openrouter.ai: Insufficient credits", "credit"),
        ("deepseek", 402, "HTTP 402 from api.deepseek.com: Insufficient Balance", "credit"),
        (
            "anthropic",
            400,
            "HTTP 400 from api.anthropic.com: Your credit balance is too low to access the API",
            "credit",
        ),
        ("openai", 429, "HTTP 429 from api.openai.com: You exceeded your current quota (insufficient_quota)", "credit"),
        ("openai", 429, "HTTP 429 from api.openai.com: Rate limit reached", "rate"),
        (
            "gemini",
            400,
            "HTTP 400 from generativelanguage.googleapis.com: API key not valid. Please pass a valid API key.",
            "key",
        ),
        (
            "gemini",
            400,
            "HTTP 400 from generativelanguage.googleapis.com: User location is not supported for the API use.",
            "region",
        ),
        ("openai", 404, "HTTP 404 from api.openai.com: The model `gpt-x` does not exist", "model"),
        ("anthropic", 404, "HTTP 404 from api.anthropic.com: model: claude-x (not_found_error)", "model"),
        ("groq", 403, "HTTP 403 from api.groq.com: Forbidden", "key"),
        ("openai", 500, "HTTP 500 from api.openai.com: server error", "other"),
    ],
)
def test_errors_from_the_model_request_are_classified(vendor, status, text, kind):
    def pinger(v, m, c):
        raise connect.classify(status, text, v, m)

    lists = {
        "openrouter": ("https://openrouter.ai/api/v1/", (200, {"data": []})),
        "deepseek": ("https://api.deepseek.com/models", (200, {"data": [{"id": "deepseek-flash"}]})),
        "anthropic": ("https://api.anthropic.com/v1/models", (200, {"data": [{"id": "claude-haiku-5-5"}]})),
        "openai": ("https://api.openai.com/v1/models", (200, {"data": [{"id": "gpt-6-luna"}]})),
        "gemini": ("https://generativelanguage.googleapis.com/v1beta/models", (200, {"models": []})),
        "groq": ("https://api.groq.com/openai/v1/models", (200, {"data": [{"id": "llama"}]})),
    }
    prefix, answer = lists[vendor]
    r = connect.check(vendor, Config(), model="m", key=KEY, transport=transport({prefix: answer}), pinger=pinger)
    assert r["ok"] is False and r["problem"] == kind, r


def test_ping_reads_the_status_out_of_a_provider_error(monkeypatch):
    def fake(spec, cfg):
        raise ProviderError("HTTP 402 from openrouter.ai: Insufficient credits")

    monkeypatch.setattr(connect, "_ping", fake)
    with pytest.raises(connect.ConnectError) as e:
        connect.ping("openrouter", "x/y", Config())
    assert e.value.kind == "credit"


def test_no_network_and_a_stopped_local_server_are_told_apart():
    r = connect.check("openai", Config(), key=KEY, transport=transport({}), pinger=no_ping)
    assert r["problem"] == "network" and "internet connection" in r["message"]
    r = connect.check("ollama", Config(), transport=transport({}), pinger=no_ping)
    assert r["problem"] == "not-running" and "not running on this PC" in r["message"]


def test_openrouter_checks_the_key_then_lists_with_prices_and_images():
    seen: list[httpx.Request] = []
    models = {
        "data": [
            {
                "id": "google/gemini-3.1-flash-lite",
                "name": "Gemini Flash Lite",
                "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
                "pricing": {"prompt": "0.0000001", "completion": "0.0000004"},
                "context_length": 1000000,
            },
            {
                "id": "a/text-only",
                "architecture": {"input_modalities": ["text"], "output_modalities": ["text"]},
                "pricing": {"prompt": "0", "completion": "0"},
            },
            {"id": "b/image-maker", "architecture": {"output_modalities": ["image"]}},
        ]
    }
    t = transport(
        {
            "https://openrouter.ai/api/v1/key": (200, {"data": {"label": "x"}}),
            "https://openrouter.ai/api/v1/models": (200, models),
        },
        seen,
    )
    r = connect.check("openrouter", Config(), key=KEY, do_ping=False, transport=t, pinger=no_ping)
    assert r["ok"], r
    first = r["models"][0]
    assert first["id"] == "google/gemini-3.1-flash-lite" and first["vision"] is True
    assert first["price_in"] == pytest.approx(0.1) and first["price_out"] == pytest.approx(0.4)
    assert [m["id"] for m in r["models"]] == ["google/gemini-3.1-flash-lite", "a/text-only"]
    assert seen[0].url.path.endswith("/key") and seen[0].headers["authorization"] == f"Bearer {KEY}"
    assert "authorization" not in seen[1].headers, "the public list goes without the key"


def test_openrouter_bad_key_stops_at_the_key_page():
    t = transport({"https://openrouter.ai/api/v1/key": (401, {"error": {"message": "No auth credentials found"}})})
    r = connect.check("openrouter", Config(), key=KEY, transport=t, pinger=no_ping)
    assert r["problem"] == "key"


def test_anthropic_and_gemini_send_their_own_key_headers():
    seen: list[httpx.Request] = []
    t = transport(
        {
            "https://api.anthropic.com/v1/models": (
                200,
                {"data": [{"id": "claude-haiku-5-5", "display_name": "Claude Haiku"}]},
            ),
            "https://generativelanguage.googleapis.com/v1beta/models": (
                200,
                {
                    "models": [
                        {
                            "name": "models/gemini-3.1-flash-lite",
                            "displayName": "Flash Lite",
                            "supportedGenerationMethods": ["generateContent"],
                        },
                        {"name": "models/text-embedding-004", "supportedGenerationMethods": ["embedContent"]},
                        {"name": "models/gemini-4-live", "supportedGenerationMethods": ["bidiGenerateContent"]},
                    ]
                },
            ),
        },
        seen,
    )
    a = connect.check("anthropic", Config(), key=KEY, do_ping=False, transport=t)
    g = connect.check("gemini", Config(), key=KEY, do_ping=False, transport=t)
    assert [m["name"] for m in a["models"]] == ["Claude Haiku"]
    assert [m["id"] for m in g["models"]] == ["gemini-3.1-flash-lite"]
    assert seen[0].headers["x-api-key"] == KEY and seen[0].headers["anthropic-version"]
    assert seen[1].headers["x-goog-api-key"] == KEY
    assert all(KEY not in str(r.url) for r in seen)


def test_custom_endpoint_url_rules():
    for bad, words in [
        ("http://api.example.com/v1", "https://"),
        ("https://user:pw@api.example.com/v1", "no name or password"),
        ("https://api.example.com/v1?key=abc", "? or #"),
        ("ftp://api.example.com", "address like"),
        ("", "base URL"),
    ]:
        r = connect.check("openai-compatible", Config(), base_url=bad, transport=transport({}), pinger=no_ping)
        assert r["problem"] == "url" and words in r["message"], (bad, r)
    ok = connect.check(
        "openai-compatible",
        Config(),
        base_url="http://127.0.0.1:9000/v1/",
        do_ping=False,
        transport=transport({"http://127.0.0.1:9000/v1/models": (200, {"data": [{"id": "my-model"}]})}),
    )
    assert ok["ok"] and [m["id"] for m in ok["models"]] == ["my-model"]


def test_custom_endpoint_ping_uses_the_checked_address(monkeypatch):
    monkeypatch.setenv("HEFFY_OPENAI_COMPATIBLE_BASE_URL", "https://elsewhere.example/v1")
    cfg = Config()
    got = []
    t = transport({"https://api.example.com/v1/models": (200, {"data": [{"id": "m1"}]})})
    r = connect.check(
        "openai-compatible",
        cfg,
        model="m1",
        key=KEY,
        base_url="https://api.example.com/v1",
        transport=t,
        pinger=lambda v, m, c: got.append(c.base_url("openai-compatible")),
    )
    assert r["ok"] and got == ["https://api.example.com/v1"]


def test_custom_endpoint_without_a_model_list_says_check_the_url():
    t = transport({"https://api.example.com/v1/models": (404, {"error": "not found"})})
    r = connect.check("openai-compatible", Config(), base_url="https://api.example.com/v1", transport=t, pinger=no_ping)
    assert r["problem"] == "url" and "/v1" in r["message"]


def test_local_servers_and_their_vision_models():
    t = transport(
        {
            "http://localhost:11434/api/tags": (
                200,
                {"models": [{"name": "qwen2.5vl:7b"}, {"name": "llama3:8b"}, {"name": "nomic-embed-text"}]},
            ),
            "http://localhost:11434/api/show": (200, {"capabilities": ["completion", "vision"]}),
            "http://localhost:1234/api/v1/models": (404, {"error": "unknown"}),
            "http://localhost:1234/api/v0/models": (
                200,
                {
                    "data": [
                        {"id": "qwen2.5-vl-7b-instruct", "type": "vlm"},
                        {"id": "text-embedding-nomic", "type": "embeddings"},
                        {"id": "llama-3", "type": "llm"},
                    ]
                },
            ),
        }
    )
    out = connect.local(Config(), transport=t)
    assert out["ollama"]["running"] and [m["id"] for m in out["ollama"]["models"]] == ["llama3:8b", "qwen2.5vl:7b"]
    assert all(m["vision"] for m in out["ollama"]["models"])
    lm = out["lmstudio"]
    assert [m["id"] for m in lm["models"]] == ["qwen2.5-vl-7b-instruct", "llama-3"]
    assert lm["models"][0]["vision"] is True and lm["models"][1]["vision"] is False
    stopped = connect.local(Config(), transport=transport({}))
    assert stopped["ollama"] == {"running": False, "models": [], "message": stopped["ollama"]["message"]}


def test_a_local_server_with_no_models_is_not_connected():
    t = transport({"http://localhost:1234/api/v1/models": (200, {"models": []})})
    r = connect.check("lmstudio", Config(), transport=t, pinger=no_ping)
    assert r["ok"] is False and r["problem"] == "model" and "no models yet" in r["message"]


def test_tested_models_come_first(tmp_path):
    f = tmp_path / "tested.json"
    f.write_text(json.dumps({"models": {"openai": ["b"]}}), encoding="utf-8")
    ms = [connect.Model("a"), connect.Model("c", vision=True), connect.Model("b")]
    assert [m.id for m in connect.ranked(ms, "openai", f)] == ["b", "c", "a"]


def test_the_cli_prints_one_json_line_and_never_the_key(monkeypatch, capsys):
    from heffy.cli import build_parser

    monkeypatch.setenv("OPENAI_API_KEY", KEY)
    seen = {}

    def fake_check(vendor, cfg, **kw):
        seen.update(kw, vendor=vendor)
        return {"ok": True, "models": []}

    monkeypatch.setattr(connect, "check", fake_check)
    args = build_parser().parse_args(["connect", "check", "--vendor", "openai", "--model", "gpt-6-luna"])
    assert args.func(args) == 0
    out = capsys.readouterr().out
    assert json.loads(out) == {"ok": True, "models": []}
    assert seen["key"] == KEY and seen["vendor"] == "openai" and seen["model"] == "gpt-6-luna"
    assert KEY not in out


def test_the_cli_reads_a_custom_key_from_its_own_variable(monkeypatch, capsys):
    from heffy.cli import build_parser

    monkeypatch.delenv("OPENAI_API_KEY", raising=False)
    monkeypatch.setenv("OPENAI_COMPATIBLE_API_KEY", KEY)
    seen = {}
    monkeypatch.setattr(connect, "check", lambda vendor, cfg, **kw: seen.update(kw) or {"ok": True})
    args = build_parser().parse_args(
        ["connect", "check", "--vendor", "openai-compatible", "--base-url", "https://api.example.com/v1"]
    )
    args.func(args)
    assert seen["key"] == KEY and seen["base_url"] == "https://api.example.com/v1"


def test_groq_is_an_openai_compatible_planner():
    from heffy.providers import get_provider

    import os

    cfg = Config()
    os.environ.pop("GROQ_API_KEY", None)
    p = get_provider("groq:meta-llama/llama-4-scout-17b-16e-instruct", cfg)
    assert p.base_url == "https://api.groq.com/openai/v1" and p.vendor == "groq"


def test_serve_base_url_is_for_the_custom_provider_only(monkeypatch):
    from heffy.cli import _serve_base_url

    cfg = Config(provider="openai-compatible:m")
    monkeypatch.setenv("HEFFY_OPENAI_COMPATIBLE_BASE_URL", "http://127.0.0.1:1/v1")
    assert _serve_base_url(cfg, "https://api.example.com/v1/") is None
    assert cfg.base_url("openai-compatible") == "https://api.example.com/v1"
    assert "http" in _serve_base_url(cfg, "http://api.example.com/v1")
    assert "only for an openai-compatible" in _serve_base_url(
        Config(provider="openai:gpt-6-luna"), "https://x.example/v1"
    )


def test_lm_studio_v1_anthropic_and_deepseek_say_which_models_see_images():
    t = transport(
        {
            "http://localhost:1234/api/v1/models": (
                200,
                {
                    "models": [
                        {
                            "key": "qwen3-vl-8b",
                            "display_name": "Qwen3 VL 8B",
                            "type": "llm",
                            "capabilities": {"vision": True},
                        },
                        {"key": "nomic-embed", "type": "embedding"},
                        {"key": "llama-3", "type": "llm", "capabilities": {"vision": False}},
                    ]
                },
            ),
            "https://api.anthropic.com/v1/models": (
                200,
                {
                    "data": [
                        {
                            "id": "claude-haiku-5-5",
                            "display_name": "Claude Haiku 5.5",
                            "capabilities": {"image_input": {"supported": True}},
                        }
                    ]
                },
            ),
            "https://api.deepseek.com/models": (
                200,
                {
                    "data": [
                        {"id": "deepseek-flash", "name": "DeepSeek Flash", "input_modalities": ["text", "image"]},
                        {"id": "deepseek-v4-pro", "input_modalities": ["text"]},
                    ]
                },
            ),
        }
    )
    lm = connect.local(Config(), transport=t)["lmstudio"]["models"]
    assert [(m["id"], m["vision"]) for m in lm] == [("qwen3-vl-8b", True), ("llama-3", False)]
    a = connect.check("anthropic", Config(), key=KEY, do_ping=False, transport=t)["models"]
    assert a[0]["vision"] is True
    d = connect.check("deepseek", Config(), key=KEY, do_ping=False, transport=t)["models"]
    assert [(m["id"], m["vision"]) for m in d] == [("deepseek-flash", True), ("deepseek-v4-pro", False)]


@pytest.mark.parametrize(
    "data",
    [
        {"limit": 5, "limit_remaining": 0},
        {"limit": 5, "limit_remaining": -0.2},
        {"limit_remaining": None, "effective_budget": {"remaining_usd": 0, "limit_usd": 10}},
    ],
)
def test_openrouter_key_with_its_limit_spent_has_no_credit(data):
    """OpenRouter answers 200 on /key and /models for a key whose spending
    limit is used up; the free /key page says so (limit_remaining,
    effective_budget.remaining_usd), and doctor must not call it ready (Sol review 2, 4)."""
    seen: list[httpx.Request] = []
    t = transport(
        {
            "https://openrouter.ai/api/v1/key": (200, {"data": data}),
            "https://openrouter.ai/api/v1/models": (200, {"data": []}),
        },
        seen,
    )
    r = connect.check("openrouter", Config(), key=KEY, do_ping=False, transport=t, pinger=no_ping)
    assert r["ok"] is False and r["problem"] == "credit", r
    assert [x.url.path for x in seen] == ["/api/v1/key"]


@pytest.mark.parametrize(
    "data",
    [
        {"label": "x"},
        {"limit": None, "limit_remaining": None},
        {"limit": 5, "limit_remaining": 2.5},
        {"effective_budget": {"remaining_usd": 1.0}},
    ],
)
def test_openrouter_key_with_room_left_or_no_limit_is_fine(data):
    t = transport(
        {
            "https://openrouter.ai/api/v1/key": (200, {"data": data}),
            "https://openrouter.ai/api/v1/models": (200, {"data": []}),
        }
    )
    r = connect.check("openrouter", Config(), key=KEY, do_ping=False, transport=t, pinger=no_ping)
    assert r["ok"], r


def test_ready_model_choices_cover_every_provider_and_pick_one_recommended():
    out = connect.choices(Config(), codex_models=[])
    for vendor in (
        "openrouter",
        "openai",
        "anthropic",
        "gemini",
        "deepseek",
        "groq",
        "ollama",
        "lmstudio",
        "local",
        "chatgpt",
    ):
        rows = out[vendor]
        assert rows, vendor
        recommended = [row for row in rows if row["recommended"]]
        assert len(recommended) == 1, vendor
        assert recommended[0]["id"] == rows[0]["id"], f"{vendor}: the recommended model is offered first"
        assert all(row["name"] for row in rows)
    assert out["openai"][0]["id"] == connect.choices(Config(), codex_models=[])["openai"][0]["id"]
    assert out["openai"][0]["id"] == "gpt-6-luna"
    assert out["anthropic"][0]["id"] == "claude-haiku-5-5"
    assert out["gemini"][0]["id"] == "gemini-3.1-flash-lite"
    # A provider's list comes from the one table in providers/__init__.py.
    from heffy.providers import MODEL_CHOICES

    assert set(MODEL_CHOICES) >= set(out)


def test_choices_use_the_signed_in_codex_list_when_given():
    out = connect.choices(
        Config(),
        codex_models=[
            {"id": "gpt-x", "name": "GPT X", "vision": True},
            {"id": "gpt-y", "name": "GPT Y", "isDefault": True},
        ],
    )
    assert [row["id"] for row in out["chatgpt"]] == ["gpt-y", "gpt-x"]
    assert out["chatgpt"][0]["recommended"] is True
    assert out["chatgpt"][1]["recommended"] is False
    assert out["codex"] == out["chatgpt"]


def test_the_cli_prints_ready_models_for_the_dropdown(monkeypatch, capsys):
    from heffy.cli import build_parser

    monkeypatch.setattr(connect, "choices", lambda cfg: {"openai": [{"id": "gpt-6-luna", "recommended": True}]})
    args = build_parser().parse_args(["connect", "models"])
    assert args.func(args) == 0
    assert json.loads(capsys.readouterr().out) == {"models": {"openai": [{"id": "gpt-6-luna", "recommended": True}]}}
