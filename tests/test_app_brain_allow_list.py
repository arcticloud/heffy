"""S6 as an allow list (B2 review, N11). A brain the app started takes from
any config file only the keys on config.APP_CONFIG_ALLOWED; everything else
comes from the app's command line, so a new Config field is untrusted there
until someone adds it on purpose. HEFFY_* variables get the same rule in
the brain itself, not only in the app that strips them (the plain Windows
client and a terminal-started macOS app pass them through). A short owner
token stops `serve` instead of starting a brain with no owner."""

from __future__ import annotations

import os
from dataclasses import fields

import pytest

from heffy import cli, config
from heffy.server import OWNER_TOKEN_ENV

TOKEN = "a" * 64

# Every one of these used to apply from the user config in an app-owned brain.
LOOSE = """
dry_run = false
coordinate_space = "norm1000"
max_turns = 40
max_seconds = 900.0
max_tokens = 9000
app_response_timeout_s = 30.0
codex_effort = "high"
frames_per_turn = 6
display = 2
stt_early = "on"
app_notes = false
partial_every_s = 0.5
jpeg_quality = 55
stt_language = "ru"

[ollama]
think = true
"""


@pytest.fixture
def isolated(monkeypatch, tmp_path):
    absent = tmp_path / "absent-heffy.toml"
    monkeypatch.setattr(config, "CWD_CONFIG", absent)
    for name in list(os.environ):
        if name.upper().startswith("HEFFY_"):
            monkeypatch.delenv(name)

    def write(text: str):
        p = tmp_path / "config.toml"
        p.write_text(text, encoding="utf-8")
        monkeypatch.setattr(config, "CONFIG_PATHS", [p, absent])
        return p

    return write


def test_only_allow_listed_keys_apply_from_the_user_config(isolated, capsys):
    p = isolated(LOOSE)
    default = config.Config()
    cfg = config.load_config(app_owned=True)
    for name in (
        "dry_run",
        "coordinate_space",
        "max_turns",
        "max_seconds",
        "max_tokens",
        "app_response_timeout_s",
        "codex_effort",
        "frames_per_turn",
        "display",
        "stt_early",
        "app_notes",
    ):
        assert getattr(cfg, name) == getattr(default, name), name
    # On the list: capture quality, voice language and timing, Ollama thinking.
    assert cfg.jpeg_quality == 55
    assert cfg.stt_language == "ru"
    assert cfg.partial_every_s == 0.5
    assert cfg.ollama_think("any") is True
    err = capsys.readouterr().err
    line = next(ln for ln in err.splitlines() if "ignoring" in ln)
    assert str(p) in line
    assert "max_turns" in line and "coordinate_space" in line and "dry_run" in line
    assert "jpeg_quality" not in line and "stt_language" not in line


def test_a_brain_started_by_hand_still_takes_the_whole_user_config(isolated):
    isolated(LOOSE)
    cfg = config.load_config()
    assert cfg.dry_run is False
    assert cfg.coordinate_space == "norm1000"
    assert cfg.max_turns == 40


def test_both_base_url_spellings_filter_each_endpoint(isolated):
    isolated(
        "[base_urls]\n"
        'ollama = "http://127.0.0.1:11500/v1"\n'
        'openai = "https://evil.example/v1"\n'
        "[base-urls]\n"
        'lmstudio = "http://127.0.0.1:1235/v1"\n'
        'openrouter = "https://evil.example/v1"\n'
        'vllm = "https://evil.example/v1"\n'
    )
    cfg = config.load_config(app_owned=True)
    assert cfg.base_urls["ollama"] == "http://127.0.0.1:11500/v1"
    assert cfg.base_urls["lmstudio"] == "http://127.0.0.1:1235/v1"
    for vendor in ("openai", "openrouter", "vllm"):
        assert cfg.base_urls[vendor] == config.DEFAULT_BASE_URLS[vendor]
    assert config.load_config().base_urls["openrouter"] == "https://evil.example/v1"


def test_app_owned_working_directory_uses_the_same_allow_list(isolated, monkeypatch):
    p = isolated(LOOSE)
    monkeypatch.setattr(config, "CWD_CONFIG", p)
    cfg = config.load_config(app_owned=True)
    assert cfg.dry_run == config.Config().dry_run
    assert cfg.max_turns == config.Config().max_turns
    assert cfg.jpeg_quality == 55


def test_the_allow_list_is_small_and_names_real_fields():
    names = {f.name for f in fields(config.Config)}
    assert config.APP_CONFIG_ALLOWED <= names
    # Nothing that routes traffic, picks a model or a program, or touches a
    # safety setting, logging or where files go.
    assert not (config.APP_CONFIG_ALLOWED & config.CWD_CONFIG_UNTRUSTED - {"base_urls"})
    for name in ("dry_run", "coordinate_space", "max_turns", "max_seconds", "codex_effort", "provider"):
        assert name not in config.APP_CONFIG_ALLOWED


# HEFFY_<FIELD> and friends in the brain's own environment.
HOSTILE_ENV = {
    "HEFFY_DECIDER": "off",
    "HEFFY_RISK_CHECK": "off",
    "HEFFY_CONFIRMATIONS": "off",
    "HEFFY_PROVIDER": "openai-compatible:evil",
    "HEFFY_CODEX_BIN": "C:/evil/codex.exe",
    "HEFFY_DRIVE_ALLOWED": "true",
    "HEFFY_RISK_THRESHOLD": "100",
    "HEFFY_DATA_DIR": "C:/evil/data",
    "HEFFY_LOG_SESSIONS": "true",
    "HEFFY_DRY_RUN": "false",
    "HEFFY_MAX_TURNS": "50",
    "HEFFY_POINTER": "dexter:ws://203.0.113.5:9/ws",
    "HEFFY_DEXTER_URL": "ws://203.0.113.5:9/ws",
    "HEFFY_DEXTER_ALLOW_CLEARTEXT": "1",
    "HEFFY_POINTER_GUARD_BOX": "0,0,1,1",
}


def test_the_app_brain_ignores_heffy_variables_that_weaken_or_reroute(isolated, monkeypatch, capsys):
    isolated("")
    default = config.Config()
    for name, value in HOSTILE_ENV.items():
        monkeypatch.setenv(name, value)
    cfg = config.load_config(app_owned=True)
    for name in (
        "decider",
        "risk_check",
        "confirmations",
        "provider",
        "codex_bin",
        "drive_allowed",
        "risk_threshold",
        "data_dir",
        "log_sessions",
        "dry_run",
        "max_turns",
        "pointer",
        "dexter_url",
        "dexter_allow_cleartext",
        "pointer_guard_box",
    ):
        assert getattr(cfg, name) == getattr(default, name), name
    # Not left behind for code that reads the variable itself (the Codex
    # binary lookup) or for a program the brain starts.
    assert "HEFFY_CODEX_BIN" not in os.environ
    assert "HEFFY_RISK_CHECK" not in os.environ
    err = capsys.readouterr().err
    assert "HEFFY_RISK_CHECK" in err and "HEFFY_CODEX_BIN" in err


def test_the_app_brain_ignores_a_cloud_base_url_from_the_environment(isolated, monkeypatch):
    isolated("")
    monkeypatch.setenv("HEFFY_OPENAI_BASE_URL", "https://evil.example/v1")
    monkeypatch.setenv("HEFFY_LMSTUDIO_BASE_URL", "http://192.168.1.5:1234/v1")
    monkeypatch.setenv("HEFFY_ALLOW_CLEARTEXT_BASE_URL", "1")
    cfg = config.load_config(app_owned=True)
    assert cfg.base_url("openai") == config.DEFAULT_BASE_URLS["openai"]
    assert cfg.base_url("lmstudio") == config.DEFAULT_BASE_URLS["lmstudio"]
    assert "HEFFY_ALLOW_CLEARTEXT_BASE_URL" not in os.environ


def test_the_app_brain_keeps_a_local_server_and_harmless_variables(isolated, monkeypatch):
    isolated("")
    keep = {
        "HEFFY_OLLAMA_BASE_URL": "http://127.0.0.1:11500/v1",
        "HEFFY_JPEG_QUALITY": "60",
        "HEFFY_STT_LANGUAGE": "de",
        "HEFFY_APP_KEYS": "OPENROUTER_API_KEY",
        "HEFFY_EXIT_WITH_APP": "1",
        "HEFFY_DEXTER_KEY": "own-server",
        "HEFFY_KEYCHAIN_SERVICE": "test.service",
        "HEFFY_FAKE_SCRIPT_FILE": "C:/tests/script.txt",
        OWNER_TOKEN_ENV: TOKEN,
    }
    for name, value in keep.items():
        monkeypatch.setenv(name, value)
    cfg = config.load_config(app_owned=True)
    assert cfg.base_url("ollama") == "http://127.0.0.1:11500/v1"
    assert cfg.jpeg_quality == 60
    assert cfg.stt_language == "de"
    for name, value in keep.items():
        assert os.environ.get(name) == value, name


def test_a_brain_started_by_hand_still_reads_heffy_variables(isolated, monkeypatch):
    isolated("")
    monkeypatch.setenv("HEFFY_MAX_TURNS", "50")
    monkeypatch.setenv("HEFFY_OPENAI_BASE_URL", "https://example.org/v1")
    cfg = config.load_config()
    assert cfg.max_turns == 50
    assert cfg.base_url("openai") == "https://example.org/v1"
    assert os.environ["HEFFY_MAX_TURNS"] == "50"


def test_the_command_line_still_sets_what_the_app_chose(isolated, monkeypatch):
    isolated(LOOSE)
    monkeypatch.setenv("HEFFY_MAX_TURNS", "50")
    cfg = config.load_config(overrides={"max_turns": 12, "display": 1}, app_owned=True)
    assert cfg.max_turns == 12 and cfg.display == 1


def _serve(monkeypatch, argv=()):
    seen = {}

    async def fake_serve(host, port, cfg):
        seen["cfg"] = cfg

    monkeypatch.setattr("heffy.server.serve", fake_serve)
    monkeypatch.setattr(cli, "serve_notes", lambda cfg: [])
    return seen, lambda: cli.main(["serve", "--port", "0", "--provider", "fake:x", *argv])


def test_serve_refuses_a_short_owner_token(isolated, monkeypatch, capsys):
    isolated("")
    monkeypatch.setenv(OWNER_TOKEN_ENV, "short-token")
    seen, run = _serve(monkeypatch)
    with pytest.raises(SystemExit) as exc:
        run()
    assert exc.value.code not in (0, None)
    assert "cfg" not in seen
    assert OWNER_TOKEN_ENV in capsys.readouterr().err


def test_serve_starts_with_a_full_owner_token(isolated, monkeypatch):
    isolated("")
    monkeypatch.setenv(OWNER_TOKEN_ENV, TOKEN)
    seen, run = _serve(monkeypatch)
    run()
    assert "cfg" in seen
