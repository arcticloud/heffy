"""Config provenance versus owner authentication, and the brain's resolved
recipients.

An owner token (HEFFY_OWNER_TOKEN) authenticates the client and makes the
brain serve only that client. It is not the desktop app's config trust mode:
the command-line client's own auto-started brain carries a token without
HEFFY_APP_KEYS, and must keep the user's configured planner, decider and
speech service. The desktop app always sets HEFFY_APP_KEYS (even empty), so
its allow-list still applies there. And the brain reports the recipients its
resolved config (including a TOML-only remote endpoint) sends data to.
"""

from __future__ import annotations

import asyncio
import json
import os
from pathlib import Path

import pytest

from heffy import cli, config, disclosure
from heffy.config import Config, load_config
from heffy.server import OWNER_TOKEN_ENV
from heffy.server.session import Session

TOKEN = "a" * 64


@pytest.fixture
def isolated(monkeypatch, tmp_path):
    def write(text: str):
        p = tmp_path / "config.toml"
        p.write_text(text, encoding="utf-8")
        monkeypatch.setattr(config, "CONFIG_PATHS", [p, tmp_path / "absent-heffy.toml"])
        monkeypatch.setattr(config, "CWD_CONFIG", tmp_path / "absent-heffy.toml")
        for name in list(os.environ):
            if name.upper().startswith("HEFFY_"):
                monkeypatch.delenv(name)
        return p

    return write


def serve_cfg(monkeypatch, *argv: str) -> Config:
    seen = {}

    async def fake_serve(host, port, cfg):
        seen["cfg"] = cfg

    monkeypatch.setattr("heffy.server.serve", fake_serve)
    monkeypatch.setattr("heffy.home.check_writable", lambda: None)
    monkeypatch.setattr("heffy.audio.local_speech.problem", lambda spec: "not downloaded in tests")
    args = cli.build_parser().parse_args(["serve", "--port", "0", *argv])
    assert args.func(args) in (None, 0)
    return seen["cfg"]


USER_CONFIG = """
provider = "ollama:qwen2.5vl:7b"
decider = "local"
stt = "parakeet:v3"
"""


def test_cli_auto_started_brain_keeps_the_user_config_with_only_an_owner_token(isolated, monkeypatch):
    isolated(USER_CONFIG)
    monkeypatch.setenv(OWNER_TOKEN_ENV, TOKEN)  # CLI auto-start passes the token ...
    monkeypatch.delenv("HEFFY_APP_KEYS", raising=False)  # ... and never the app's marker
    cfg = serve_cfg(monkeypatch, "--only-named-hosted")
    assert (cfg.provider, cfg.decider, cfg.stt) == ("ollama:qwen2.5vl:7b", "local", "parakeet:v3")


def test_the_desktop_apps_brain_still_limits_config_files(isolated, monkeypatch):
    isolated('provider = "openai:gpt-6-luna"\ndecider = "none"\nstt = "groq:whisper-large-v3"\n')
    monkeypatch.setenv(OWNER_TOKEN_ENV, TOKEN)
    monkeypatch.setenv("HEFFY_APP_KEYS", "")  # the desktop app sets this, even empty
    cfg = serve_cfg(monkeypatch)
    assert cfg.provider == Config().provider != "openai:gpt-6-luna"
    assert cfg.decider != "none"
    assert cfg.stt != "groq:whisper-large-v3"


def test_a_remote_endpoint_set_only_in_the_brains_toml_is_disclosed(isolated):
    isolated(
        'provider = "ollama:qwen2.5vl:7b"\ndecider = "local"\nstt = "off"\n'
        '[base_urls]\nollama = "https://gpu-box.lan:11434/v1"\n'
    )
    cfg = load_config()
    assert disclosure.recipients(cfg) == ["the Ollama server at gpu-box.lan"]

    class WS:
        def __init__(self):
            self.sent = []

        async def send(self, msg):
            self.sent.append(json.loads(msg))

    async def created():
        ws = WS()
        await Session(cfg, ws=ws).create({"mode": "dry-run", "modes": ["dry-run"]})
        return next(e for e in ws.sent if e["type"] == "session.created")

    ev = asyncio.run(created())
    assert ev["data"]["recipients"] == ["the Ollama server at gpu-box.lan"]
    spec = json.loads(
        (Path(__file__).resolve().parents[1] / "protocol" / "heffy-protocol.v1.json").read_text(encoding="utf-8")
    )
    from jsonschema import Draft202012Validator

    assert not list(Draft202012Validator(spec).iter_errors(ev)), ev


def test_a_remote_openai_compatible_server_in_toml_names_its_host(isolated):
    isolated(
        'provider = "openai-compatible:my-model"\ndecider = "local"\nstt = "off"\n'
        '[base_urls]\nopenai-compatible = "https://203.0.113.20/v1"\n'
    )
    assert disclosure.recipients(load_config()) == ["the OpenAI-compatible server at 203.0.113.20"]


def test_a_local_planner_with_a_remote_decider_names_only_the_decider(isolated):
    isolated(
        'provider = "ollama:qwen2.5vl:7b"\ndecider = "openai:gpt-6-luna"\nstt = "off"\n'
        '[base_urls]\nollama = "http://127.0.0.1:11434/v1"\n'
    )
    assert disclosure.recipients(load_config()) == ["OpenAI"]


def test_a_toml_base_url_override_for_openai_names_the_other_server(isolated):
    isolated(
        'provider = "openai:gpt-6-luna"\ndecider = "local"\nstt = "off"\n'
        '[base_urls]\nopenai = "https://other.example/v1"\n'
    )
    assert disclosure.recipient("openai:gpt-6-luna", load_config()) == "the OpenAI-compatible server at other.example"


def test_an_openai_base_url_equal_to_the_official_one_is_still_openai(isolated):
    isolated(
        'provider = "openai:gpt-6-luna"\ndecider = "local"\nstt = "off"\n'
        '[base_urls]\nopenai = "https://api.openai.com/v1"\n'
    )
    assert disclosure.recipients(load_config()) == ["OpenAI"]


def test_a_loopback_base_url_override_for_openai_stays_on_this_computer(isolated):
    isolated(
        'provider = "openai:gpt-6-luna"\ndecider = "local"\nstt = "off"\n'
        '[base_urls]\nopenai = "http://127.0.0.1:1234/v1"\n'
    )
    assert disclosure.recipient("openai:gpt-6-luna", load_config()) is None


def test_an_env_base_url_override_for_openai_behaves_like_toml(isolated, monkeypatch):
    isolated('provider = "openai:gpt-6-luna"\ndecider = "local"\nstt = "off"\n')
    monkeypatch.setenv("HEFFY_OPENAI_BASE_URL", "https://other.example/v1")
    assert disclosure.recipient("openai:gpt-6-luna", load_config()) == "the OpenAI-compatible server at other.example"
    monkeypatch.setenv("HEFFY_OPENAI_BASE_URL", "https://api.openai.com/v1")
    assert disclosure.recipient("openai:gpt-6-luna", load_config()) == "OpenAI"
    monkeypatch.setenv("HEFFY_OPENAI_BASE_URL", "http://127.0.0.1:1234/v1")
    assert disclosure.recipient("openai:gpt-6-luna", load_config()) is None
