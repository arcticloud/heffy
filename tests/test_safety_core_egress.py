"""Provider egress allowlist: caller choices, local servers, host forms."""

from __future__ import annotations

import os

import pytest

from heffy.config import Config
from heffy.safety import egress


def _cfg(**kw):
    base = dict(provider="fake:demo", decider="local", live_provider="fake:fixture")
    base.update(kw)
    return Config(**base)


@pytest.fixture(autouse=True)
def _clear_heffy_base_url_env(monkeypatch):
    for name in list(os.environ):
        upper = name.upper()
        if upper.startswith("HEFFY_") and upper.endswith("_BASE_URL"):
            monkeypatch.delenv(name, raising=False)


# ---------------------------------------------------------------- local servers and hosts
@pytest.mark.parametrize(
    "url",
    [
        "http://127.0.0.1:11434/v1",
        "http://127.0.0.1/v1",
        "http://127.8.9.10:9999/v1",
        "http://localhost:11434/v1",
        "http://LOCALHOST.:11434/v1",
        "http://[::1]:11434/v1",
        "http://[::ffff:127.0.0.1]:11434/v1",
        "http://127.0.0.1:11434/v1/",
    ],
)
def test_self_hosted_server_on_a_loopback_host_is_allowed(url):
    cfg = _cfg(base_urls={"ollama": url})  # configured provider stays fake, so only the loopback rule allows it
    assert egress.is_local("provider", "ollama:llama3", cfg)
    assert egress.check("provider", "ollama:llama3", cfg) == "ollama:llama3"


@pytest.mark.parametrize(
    "url",
    [
        "https://gpu.example.test:11434/v1",
        "https://10.0.0.5:11434/v1",
        "https://192.168.1.20:11434/v1",
        "https://[2001:db8::5]:11434/v1",
        "https://localhost.example.test/v1",
        "https://xn--bcher-kva.example/v1",
        "https://bücher.example/v1",
        "not a url",
        "http://localhost:notaport/v1",
    ],
)
def test_self_hosted_server_on_a_remote_or_bad_host_is_refused(url):
    cfg = _cfg(base_urls={"ollama": url})
    assert not egress.is_local("provider", "ollama:llama3", cfg)
    with pytest.raises(ValueError, match="not allowed"):
        egress.check("provider", "ollama:llama3", cfg)


def test_nemotron_uses_its_own_loopback_default_until_configured():
    assert egress.is_local("decider", "nemotron", _cfg())
    cfg = _cfg(base_urls={"nemotron": "https://decide.example.test/v1"})
    assert not egress.is_local("decider", "nemotron", cfg)
    with pytest.raises(ValueError, match="not allowed"):
        egress.check("decider", "nemotron", cfg)


def test_self_hosted_providers_all_follow_the_base_url_rule():
    for vendor in sorted(egress.SELF_HOSTED - {"nemotron"}):
        local = _cfg(base_urls={vendor: "http://127.0.0.1:8080/v1"})
        remote = _cfg(base_urls={vendor: "https://remote.example.test/v1"})
        assert egress.is_local("provider", f"{vendor}:m", local), vendor
        assert not egress.is_local("provider", f"{vendor}:m", remote), vendor
        assert egress.is_local("decider", f"{vendor}:m", local), vendor
        assert not egress.is_local("decider", f"{vendor}:m", remote), vendor


# ---------------------------------------------------------------- provider and decider kinds
@pytest.mark.parametrize(
    "kind, spec, local",
    [
        ("provider", "fake:x", True),
        ("provider", "local:qwen3-vl-2b", True),
        ("provider", "openrouter:x/y", False),
        ("provider", "openai:gpt-5", False),
        ("decider", "local", True),
        ("decider", "heuristic", True),
        ("decider", "none", True),
        ("decider", "fake", True),
        ("decider", "structured:fake:x", True),
        ("decider", "structured:local:qwen3-vl-2b", True),
        ("decider", "structured:", False),
        ("decider", "structured:openrouter:x/y", False),
        ("decider", "ollama:llama3", True),
        ("decider", "openai:gpt-6", False),
    ],
)
def test_is_local_for_each_kind(kind, spec, local):
    cfg = _cfg(base_urls={"ollama": "http://127.0.0.1:11434/v1"})
    assert egress.is_local(kind, spec, cfg) is local


# ---------------------------------------------------------------- speech to text
def test_stt_local_choices_and_loopback_servers():
    cfg = _cfg(stt_base_url="http://127.0.0.1:9999/v1")
    for spec in ("fake", "off", "whisper-local:base", "parakeet:v3", "gigaam:v4"):
        assert egress.stt_is_local(spec, cfg), spec
    assert egress.stt_is_local("custom-stt:whisper-1", cfg)
    assert not egress.stt_is_local("custom-stt:whisper-1", _cfg(stt_base_url="https://speech.example.test/v1"))
    assert not egress.stt_is_local("custom-stt:whisper-1", _cfg(stt_base_url=""))
    assert egress.stt_is_local(
        "openai-compatible:whisper-1", _cfg(base_urls={"openai-compatible": "http://127.0.0.1:9000/v1"})
    )
    assert not egress.stt_is_local("openai:whisper-1", cfg)
    assert not egress.stt_is_local(
        "openai-compatible:whisper-1", _cfg(base_urls={"openai-compatible": "https://remote.example.test/v1"})
    )


@pytest.mark.parametrize(
    "spec, own",
    [
        ("off", True),
        ("fake", True),
        ("parakeet:v3", True),
        ("whisper-local:base", False),  # a loopback server, not Heffy's own process
        ("custom-stt:whisper-1", False),
        ("openai:whisper-1", False),
    ],
)
def test_heffys_own_stt(spec, own):
    assert egress._heffys_own_stt(spec) is own


# ---------------------------------------------------------------- strict "keep it on this PC"
@pytest.mark.parametrize(
    "kind, spec, own",
    [
        ("provider", "local:qwen3-vl-2b", True),
        ("provider", "fake:x", True),
        ("provider", "ollama:llama3", False),
        ("decider", "local", True),
        ("decider", "heuristic", True),
        ("decider", "structured:fake:x", True),
        ("decider", "structured:local:qwen3-vl-2b", True),
        ("decider", "structured:", False),
        ("decider", "structured:ollama:llama3", False),
        ("decider", "openai:gpt-6", False),
    ],
)
def test_heffys_own_choices(kind, spec, own):
    assert egress._heffys_own(kind, spec) is own


def test_strict_offline_mode_refuses_servers_even_when_allowlisted():
    cfg = _cfg(provider="local:qwen3-vl-2b", allowed_providers=["*"], allowed_deciders=["*"])
    assert egress.strict_offline(cfg)
    assert egress.check("provider", "local:qwen3-vl-2b", cfg) == "local:qwen3-vl-2b"
    assert egress.check("provider", "fake:x", cfg) == "fake:x"
    with pytest.raises(ValueError, match="on this PC"):
        egress.check("provider", "openai:gpt-5", cfg)
    with pytest.raises(ValueError, match="on this PC"):
        egress.check("provider", "ollama:llama3", cfg)
    with pytest.raises(ValueError, match="on this PC"):
        egress.check("decider", "structured:ollama:llama3", cfg)
    with pytest.raises(ValueError, match="on this PC"):
        egress.check("live provider", "openai-realtime:x", cfg)
    assert not egress.strict_offline(_cfg(provider="ollama:llama3"))


def test_keep_local_keeps_named_jobs_when_only_servers_are_local():
    cfg = _cfg(provider="ollama:llama3", decider="openai:gpt-6", stt="openai:whisper-1")
    cfg.named = {"decider"}
    notes = egress.keep_local(cfg)
    assert cfg.decider == "openai:gpt-6" and cfg.stt == "off" and len(notes) == 1

    cfg = _cfg(provider="openai:gpt-5")
    assert egress.keep_local(cfg) == []


def test_keep_local_strict_mode_ignores_named_hosted_jobs():
    cfg = _cfg(provider="local:qwen3-vl-2b", decider="openai:gpt-6", stt="openai:whisper-1")
    cfg.named = {"decider", "stt"}
    notes = egress.keep_local(cfg)
    assert cfg.decider == "local" and cfg.stt == "off" and len(notes) == 2

    cfg = _cfg(provider="local:qwen3-vl-2b", decider="structured:fake:x", stt="parakeet:v3")
    assert egress.keep_local(cfg) == []


# ---------------------------------------------------------------- allowlist matching and errors
def test_configured_lists_include_the_current_choice_and_allowlists():
    cfg = _cfg(
        provider="fake:demo",
        decider="local",
        live_provider="fake:fixture",
        allowed_providers=["openrouter", "anthropic:claude-x"],
        allowed_deciders=["jev"],
    )
    assert egress.configured("provider", cfg)[0] == "fake:demo"
    assert egress.configured("live provider", cfg)[0] == "fake:fixture"
    assert egress.configured("decider", cfg)[0] == "local"


def test_allowlist_matching_rules():
    assert egress._same("openai:gpt-5", " * ")
    assert not egress._same("openai:gpt-5", ":gpt-5")
    assert not egress._same("openai:gpt-5", "anthropic")
    assert egress._same("openai:gpt-5", "openai")
    assert egress._same("openai:gpt-5", "openai:gpt-5")
    assert not egress._same("openai:gpt-5", "openai:gpt-6")
    cfg = _cfg(allowed_providers=["anthropic"], allowed_deciders=["jev:typesafe/jev-1.14"])
    assert egress.check("provider", "anthropic:any-model", cfg)
    assert egress.check("decider", "jev:typesafe/jev-1.14", cfg)
    with pytest.raises(ValueError, match="allowed_deciders") as e:
        egress.check("decider", "jev:other", cfg)
    assert "allowed_deciders" in str(e.value)


@pytest.mark.parametrize("bad", [None, 3, "", "   ", "x" * 257, ["fake"]])
def test_malformed_caller_choices_raise(bad):
    with pytest.raises(ValueError, match="invalid provider"):
        egress.check("provider", bad, _cfg())


def test_unknown_kind_still_matches_allowed_lists():
    cfg = _cfg(allowed_providers=["openai:x"])
    assert egress.check("something", " openai:x ", cfg) == "openai:x"
    with pytest.raises(ValueError, match="allowed_providers"):
        egress.check("something", "openai:y", cfg)
