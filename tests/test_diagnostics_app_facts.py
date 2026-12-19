"""The desktop app's facts in the diagnostics bundle (026-L6): the app adds
its version, the Windows build, the architecture, the install mode and
structured update check facts through one environment entry, and the CLI
accepts only those expected fields (bounded) and redacts them like every
setting.

The Rust side of this is `clients/windows-app/src/diag_export.rs`; its own
tests run the same fake keys through the finished zip.
"""

from __future__ import annotations

import json

import pytest

from heffy import __version__, cli

from test_diagnostics_export import FAKE_OPENAI, block_network, zip_text

# `fake_home` is a pytest fixture this module's tests use; importing it
# puts it where the collector looks it up.
from test_diagnostics_export import fake_home  # noqa: F401

APP_FACTS = {
    "app": {
        "version": "0.2.6",
        "windows_build": "10.0.26100.4652",
        "arch": "x86_64",
        "install_mode": "installed",
        "update": {
            "status": "idle",
            "error": False,
            "version": "",
            "last_check": 1766000000.0,
            "refusal_code": "",
        },
    }
}


@pytest.fixture
def app_facts_env(monkeypatch):
    monkeypatch.setenv("HEFFY_APP_FACTS", json.dumps(APP_FACTS))


def test_the_apps_facts_reach_facts_json(fake_home, monkeypatch, app_facts_env, capsys):  # noqa: F811
    local, tmp = fake_home
    block_network(monkeypatch)
    (local / "logs" / "app.log").write_text("app started\n", encoding="utf-8")
    out = tmp / "with-app.zip"

    assert cli.main(["diagnostics", "export", "--out", str(out)]) == 0

    facts = json.loads(zip_text(out)["facts.json"])
    app = facts["app"]
    assert app["version"] == "0.2.6"
    assert app["windows_build"] == "10.0.26100.4652"
    assert app["arch"] == "x86_64"
    assert app["install_mode"] == "installed"
    assert app["update"] == {
        "status": "idle",
        "error": False,
        "version": "",
        "last_check": 1766000000.0,
        "refusal_code": "",
    }
    # The brain's built-in facts are still there beside the app's.
    assert facts["app_version"] == __version__


def test_a_fake_key_in_the_apps_facts_is_masked(fake_home, monkeypatch, capsys):  # noqa: F811
    local, tmp = fake_home
    block_network(monkeypatch)
    facts = json.loads(json.dumps(APP_FACTS))
    facts["app"]["version"] = f"0.2.6 {FAKE_OPENAI}"
    facts["app"]["update"]["refusal_code"] = f"refused {FAKE_OPENAI}"
    monkeypatch.setenv("HEFFY_APP_FACTS", json.dumps(facts))
    out = tmp / "redacted-app.zip"

    assert cli.main(["diagnostics", "export", "--out", str(out)]) == 0

    text = "\n".join(zip_text(out).values())
    assert FAKE_OPENAI not in text
    assert "[redacted]" in text
    app = json.loads(zip_text(out)["facts.json"])["app"]
    assert app["version"].startswith("0.2.6 ") and FAKE_OPENAI not in app["version"]
    assert FAKE_OPENAI not in app["update"]["refusal_code"]


def test_broken_or_oversized_app_facts_are_dropped_not_fatal(fake_home, monkeypatch, capsys):  # noqa: F811
    local, tmp = fake_home
    block_network(monkeypatch)
    (local / "logs" / "app.log").write_text("app started\n", encoding="utf-8")
    nested = json.dumps(APP_FACTS)
    deep_lists = "[" * 4000 + "]" * 4000
    assert len(deep_lists) < 8192
    deep_objects = "1"
    for _ in range(1200):
        deep_objects = '{"a":' + deep_objects + "}"
    invalid = [
        "{not json",
        "a plain string",
        json.dumps(APP_FACTS)[:-1],
        "x" * 9000,
        "[]",
        deep_lists,
        deep_objects,
        # Top-level keys cannot replace the built-in diagnostic facts.
        json.dumps({**json.loads(nested), "app_version": "9.9.9", "os": "Plan9"}),
        # Only the expected app fields are accepted.
        json.dumps({"app": {**APP_FACTS["app"], "extra": "not allowed"}}),
        json.dumps({"app": {**APP_FACTS["app"], "version": "0" * 65}}),
        json.dumps({"app": {**APP_FACTS["app"], "windows_build": 26100}}),
        json.dumps({"app": {**APP_FACTS["app"], "arch": None}}),
        json.dumps({"app": {**APP_FACTS["app"], "install_mode": "source"}}),
        json.dumps({"app": {**APP_FACTS["app"], "update": {"status": "idle", "last_check": "soon"}}}),
        json.dumps({"app": {**APP_FACTS["app"], "update": {"status": "idle", "error": "no", "last_check": 1.0}}}),
        json.dumps({"app": {**APP_FACTS["app"], "update": {"status": "idle", "error": False, "last_check": True}}}),
        json.dumps({"app": {**APP_FACTS["app"], "update": {"status": "idle", "error": False, "last_check": -1.0}}}),
        json.dumps({"app": {**APP_FACTS["app"], "update": {"status": "idle", "last_check": float("nan")}}}),
        json.dumps({"app": {**APP_FACTS["app"], "update": {"status": "idle", "last_check": float("inf")}}}),
        '{"app":{"version":"0.2.6","windows_build":"","arch":"x86_64","install_mode":"installed",'
        '"update":{"status":"idle","last_check":' + "9" * 500 + "}}}",
        json.dumps({"app": {**APP_FACTS["app"], "update": {"status": "idle", "last_check": 1.0, "extra": 1}}}),
        json.dumps({"app": {**APP_FACTS["app"], "update": {"status": "x" * 40, "last_check": 1.0}}}),
    ]
    for raw in invalid:
        monkeypatch.setenv("HEFFY_APP_FACTS", raw)
        out = tmp / "plain.zip"
        assert cli.main(["diagnostics", "export", "--out", str(out)]) == 0, raw[:80]
        facts = json.loads(zip_text(out)["facts.json"])
        assert "app" not in facts, raw[:80]
        assert facts["app_version"] == __version__, raw[:80]
        out.unlink()
    # Nothing set at all: the brain's facts only, as before 026-L6.
    monkeypatch.delenv("HEFFY_APP_FACTS", raising=False)
    out = tmp / "no-app.zip"
    assert cli.main(["diagnostics", "export", "--out", str(out)]) == 0
    assert "app" not in json.loads(zip_text(out)["facts.json"])
