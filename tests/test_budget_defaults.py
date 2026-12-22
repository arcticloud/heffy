"""0.2.7 runtime budgets: the defaults a brain runs with when the user set
nothing — config.py's numbers, the turn limit every mode picks, the env
overrides on top, and the budget the planner stream is actually called
with."""

import asyncio
import os

import pytest

from heffy import config
from heffy.brain import BrainConfig
from heffy.config import DEFAULT_MAX_TURNS, DRIVE_MAX_TURNS
from heffy.providers.fake import FakeProvider
from test_brain import make


@pytest.fixture
def isolated(monkeypatch, tmp_path):
    """No config file, no HEFFY_* variable: only the defaults and what the
    test sets itself."""
    absent = tmp_path / "absent.toml"
    monkeypatch.setattr(config, "CWD_CONFIG", absent)
    monkeypatch.setattr(config, "CONFIG_PATHS", [absent])
    for name in list(os.environ):
        if name.upper().startswith("HEFFY_"):
            monkeypatch.delenv(name)
    return monkeypatch


def test_the_budget_defaults(isolated):
    cfg = config.load_config()
    assert cfg.max_tokens == 1800
    assert cfg.max_seconds == 300.0
    assert cfg.live_silence_ms == 700
    assert cfg.max_turns == 0  # 0: the mode's own default


def test_every_mode_gets_ten_turns(isolated):
    cfg = config.load_config()
    assert (DEFAULT_MAX_TURNS, DRIVE_MAX_TURNS) == (10, 10)
    for mode in ("drive", "dry-run", "background", "guide"):
        assert cfg.turns_for(mode) == 10


def test_the_brain_defaults_match_the_config(isolated):
    """The fallback budgets of a brain built without a config are the ones
    config.py picks for a run (no drift between the two)."""
    brain_cfg, cfg = BrainConfig(), config.load_config()
    assert brain_cfg.max_turns == cfg.turns_for("dry-run")
    assert brain_cfg.max_seconds == cfg.max_seconds
    assert brain_cfg.max_tokens == cfg.max_tokens


def test_env_overrides_still_reach_the_config(isolated):
    isolated.setenv("HEFFY_MAX_TOKENS", "2000")
    isolated.setenv("HEFFY_MAX_SECONDS", "60")
    isolated.setenv("HEFFY_LIVE_SILENCE_MS", "900")
    cfg = config.load_config()
    assert cfg.max_tokens == 2000
    assert cfg.max_seconds == 60.0
    assert cfg.live_silence_ms == 900


def test_live_silence_stays_a_setting_the_app_may_pass(isolated):
    """The silence gap flows to the live backend the session builds
    (server/session.py: make_backend(..., silence_ms=cfg.live_silence_ms)),
    so an app-owned brain must keep the field."""
    assert "live_silence_ms" in config.APP_CONFIG_ALLOWED


class BudgetRecording(FakeProvider):
    """Records the max_tokens budget of every planner call."""

    def __init__(self, script):
        super().__init__(script=script)
        self.budgets: list[int] = []

    async def stream(self, messages, *, images=(), tools=(), max_tokens=800):
        self.budgets.append(max_tokens)
        async for piece in super().stream(messages, images=images, tools=tools, max_tokens=max_tokens):
            yield piece


def test_the_default_token_budget_reaches_the_planner_stream():
    brain, _, _, _ = make('done "ok"\n')
    provider = BudgetRecording('done "ok"\n')
    brain.provider = provider
    result = asyncio.run(brain.run("test"))
    assert result.status == "done"
    assert provider.budgets == [BrainConfig().max_tokens] == [1800]


def test_the_seconds_budget_bounds_the_run():
    brain, _, _, _ = make('say "working"\n', max_seconds=0.0)
    result = asyncio.run(brain.run("test"))
    assert result.status == "timeout"
