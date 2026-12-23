"""Diagnostics export: offline zip with redacted settings, doctor and logs."""

from __future__ import annotations

import ctypes
import errno
import json
import os
import shutil
import socket
import subprocess
import sys
import time
import urllib.request
import zipfile
from pathlib import Path

import pytest

from heffy import __version__, cli, diagnostics_export
from heffy.config import Config
from heffy.diagnostics_export import export_bundle

FAKE_OPENAI = "s" + "k-" + "Ab1Cd2Ef3Gh4Ij5Kl6Mn7"
FAKE_ANTHROPIC = "s" + "k-" + "ant-api03-" + "Zx9Yw8Vu7Ts6Rq5Po4Nm3"
FAKE_GOOGLE = "AIza" + "Sy0123456789abcdefghijklmnopqrstu"
FAKE_BEARER = "tok" + "en1234567890abcdefABCDEF"
FAKE_PASSWORD = "S3cr3tPassw0rd"
FAKE_CARD = "4111111111111111"
FAKE_CARD_GROUPED = "4111 1111 1111 1111"
FAKE_VERCEL = "v" + "ck_" + "AbCdEfGhIjKlMnOpQrStUvWx"
FAKE_GROQ = "g" + "sk_" + "AbCdEfGhIjKlMnOpQrStUvWxYz012345"
FAKE_OPENROUTER = "s" + "k-or-v1-" + "QrStUvWxYz0123456789AbCd"
FAKE_JWT = "ey" + "JhbGciOiJIUzI1NiJ9." + "eyJzdWIiOiIxMjM0NTY3ODkwIn0." + "AbCdEfGhIjKlMnOpQrStUv"
FAKE_SLACK = "xox" + "b-" + "AbCdEfGhIjKlMnOpQrStUvWx"


def protected_settings(**overrides):
    value = {
        "confirm_risky": True,
        "drive_consent": False,
        "mode": "dry-run",
        "provider": "fake:protected",
        "decider": "local",
        "live_provider": "gemini-live:gemini-4-live",
        "brain_url": "ws://127.0.0.1:8765/v1/session",
        "auto_start_brain": True,
        "see_heffy": False,
        "capture_mode": "full",
        "private_app": None,
        "disclosure_accepted": False,
        "stt": "off",
        "voice_local": False,
        "speech_model": None,
        "memory_enabled": True,
        "voice_on": False,
        "voice_engine": "system",
        "show_buddy": True,
        "countdown": 12.0,
        "talk_shortcut": {"ctrl": True, "shift": False, "alt": False, "win": False, "vk": 32},
        "open_shortcut": {"ctrl": False, "shift": True, "alt": True, "win": False, "vk": 32},
        "microphone_id": None,
        "drawing_on": True,
    }
    value.update(overrides)
    return value


def _is_redaction_env(name: str) -> bool:
    upper = name.upper()
    return (
        upper.startswith("HEFFY_")
        or upper.endswith(("_API_KEY", "_KEY", "_TOKEN", "_SECRET"))
        or "PROXY" in upper
        or upper in {"SSL_CERT_FILE", "SSL_CERT_DIR", "SSLKEYLOGFILE"}
    )


@pytest.fixture(autouse=True)
def isolate_owner_secrets(monkeypatch):
    """No test in this file may depend on the owner's keys or proxy secrets."""
    from heffy import net
    from heffy import redact as redact_module

    registered = redact_module._secret_env_names()
    for name in list(os.environ):
        if _is_redaction_env(name) or name in registered:
            monkeypatch.delenv(name, raising=False)
    monkeypatch.setattr(net, "_proxy", "")
    monkeypatch.setattr(urllib.request, "getproxies", lambda: {})


@pytest.fixture
def fake_home(tmp_path, monkeypatch):
    from heffy import config as config_module
    from heffy import home as home_module

    home = tmp_path / "home"
    home.mkdir(parents=True, exist_ok=True)
    local = tmp_path / "local"
    (local / "Heffy" / "logs").mkdir(parents=True)
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setenv("USERPROFILE", str(home))
    monkeypatch.setenv("LOCALAPPDATA", str(local))
    monkeypatch.setenv("APPDATA", str(tmp_path / "appdata"))
    monkeypatch.setenv("XDG_DATA_HOME", str(tmp_path / "xdg"))
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "xdg-config"))
    monkeypatch.setenv("HEFFY_DATA_DIR", str(home / ".heffy"))
    monkeypatch.setenv("HEFFY_KEYCHAIN_SERVICE", f"dev.heffy.test-{tmp_path.name}")
    cwd_config = tmp_path / "heffy.toml"
    user_config = home / ".config" / "heffy" / "config.toml"
    monkeypatch.setattr(config_module, "CWD_CONFIG", cwd_config)
    monkeypatch.setattr(config_module, "CONFIG_PATHS", [user_config, cwd_config])
    monkeypatch.setattr(diagnostics_export, "_read_protected_settings", lambda: None)
    monkeypatch.setattr(diagnostics_export, "_windows_home_private", lambda _home: True)
    monkeypatch.setattr(home_module, "require_normal_user", lambda: None)
    return local / "Heffy", tmp_path


def block_network(monkeypatch):
    def refuse(*args, **kwargs):
        raise OSError("network blocked in test")

    monkeypatch.setattr(socket, "socket", refuse)
    monkeypatch.setattr(socket, "create_connection", refuse)


def make_directory_link(link: Path, target: Path) -> None:
    if os.name == "nt":
        result = subprocess.run(
            ["cmd", "/c", "mklink", "/J", str(link), str(target)],
            capture_output=True,
            text=True,
            check=False,
        )
        if result.returncode != 0:
            raise AssertionError(f"could not create Windows junction: {result.stdout} {result.stderr}")
    else:
        try:
            link.symlink_to(target, target_is_directory=True)
        except OSError as exc:
            raise AssertionError(f"could not create directory symlink: {exc}") from exc


def zip_text(path: Path) -> dict[str, str]:
    with zipfile.ZipFile(path) as z:
        return {name: z.read(name).decode("utf-8", errors="replace") for name in z.namelist()}


def test_export_bundle_writes_facts_settings_doctor_and_logs(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    (local / "logs" / "app.log").write_text("app started\nhello world\n", encoding="utf-8")
    (local / "logs" / "brain.log").write_text("brain listening\n", encoding="utf-8")
    (local / "updates").mkdir()
    (local / "updates" / "update.log").write_text("update checked\n", encoding="utf-8")
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "bundle.zip", {"app_build": "test-build", "install_mode": "installer"}, cfg=cfg)

    assert out == tmp / "bundle.zip" and out.is_file()
    files = zip_text(out)
    assert {"facts.json", "settings-redacted.json", "doctor.txt"} <= set(files)
    assert {"logs/app.txt", "logs/brain.txt", "logs/update.txt"} <= set(files)
    facts = json.loads(files["facts.json"])
    assert facts["app_version"] == __version__
    assert facts["os"] and facts["arch"] and facts["install_mode"] == "installer"
    assert facts["app_build"] == "test-build"
    settings = json.loads(files["settings-redacted.json"])
    assert settings["provider"] == "fake:demo" and settings["stt"] == "off"
    assert "schema" in json.loads(files["doctor.txt"])
    assert "hello world" in files["logs/app.txt"]
    assert "brain listening" in files["logs/brain.txt"]
    assert "update checked" in files["logs/update.txt"]


def test_no_fake_secret_of_any_provider_format_appears_in_the_zip(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    from heffy import net

    monkeypatch.setattr(net, "_proxy", "")
    for name in list(os.environ):
        if name.endswith(("_API_KEY", "_KEY", "_TOKEN", "_SECRET")) or name.lower().endswith("_proxy"):
            monkeypatch.delenv(name, raising=False)
    fake_secrets = [
        FAKE_OPENAI,
        FAKE_ANTHROPIC,
        FAKE_GOOGLE,
        FAKE_GROQ,
        FAKE_VERCEL,
        FAKE_OPENROUTER,
        FAKE_JWT,
        FAKE_BEARER,
        FAKE_PASSWORD,
        FAKE_CARD,
        FAKE_CARD_GROUPED,
    ]
    for secret in fake_secrets:
        assert all(secret not in value for value in os.environ.values()), secret
    log_text = "\n".join(
        [
            "app started",
            f"openai key {FAKE_OPENAI}",
            f"anthropic key {FAKE_ANTHROPIC}",
            f"google key {FAKE_GOOGLE}",
            f"groq key {FAKE_GROQ}",
            f"vercel gateway {FAKE_VERCEL}",
            f"openrouter gateway {FAKE_OPENROUTER}",
            f"session jwt {FAKE_JWT}",
            f"Authorization: Bearer {FAKE_BEARER}",
            f"login password{chr(61)}{FAKE_PASSWORD}",
            f'quoted password{chr(61)}"abc\\"tail"',
            f"paid with card {FAKE_CARD}",
            f"grouped card {FAKE_CARD_GROUPED}",
            f'broken password{chr(61)}"unclosed-fragment',
            "",
        ]
    )
    (local / "logs" / "app.log").write_text(log_text, encoding="utf-8")
    (local / "logs" / "brain.log").write_text(log_text, encoding="utf-8")
    (local / "updates").mkdir()
    (local / "updates" / "update.log").write_text(log_text, encoding="utf-8")
    (local / "update-result.json").write_text(
        json.dumps({"status": "ok", "note": f"Bearer {FAKE_BEARER}", "password": FAKE_PASSWORD}),
        encoding="utf-8",
    )
    cfg = Config(
        provider="fake:demo",
        decider="local",
        stt="off",
        proxy=f"http://user:{FAKE_PASSWORD}@127.0.0.1:3128",
        base_urls={"openai": f"https://api.example/v1?key={FAKE_OPENAI}"},
        data_dir=str(tmp / "home" / ".heffy"),
    )

    out = export_bundle(tmp / "secrets.zip", {"note": f"Bearer {FAKE_BEARER}"}, cfg=cfg)

    files = zip_text(out)
    secrets = [
        FAKE_OPENAI,
        FAKE_ANTHROPIC,
        FAKE_GOOGLE,
        FAKE_GROQ,
        FAKE_BEARER,
        FAKE_VERCEL,
        FAKE_OPENROUTER,
        FAKE_JWT,
        FAKE_PASSWORD,
        'abc\\"tail',
        "unclosed-fragment",
        FAKE_CARD,
        FAKE_CARD_GROUPED,
        FAKE_CARD_GROUPED.replace(" ", "-"),
    ]
    for name, content in files.items():
        for secret in secrets:
            assert secret not in content, f"{secret} leaked into {name}"
    labels = [
        "app started",
        "openai key",
        "anthropic key",
        "google key",
        "groq key",
        "vercel gateway",
        "openrouter gateway",
        "session jwt",
        "Authorization: Bearer",
        "login password",
        "quoted password",
        "paid with card",
        "grouped card",
    ]
    for kind in ("app", "brain", "update"):
        content = files[f"logs/{kind}.txt"]
        for label in labels:
            assert label in content, f"{label} missing from logs/{kind}.txt"
    assert "[redacted]" in files["logs/app.txt"]
    json.loads(files["settings-redacted.json"])
    json.loads(files["facts.json"])


def test_redact_matches_bare_groq_key_without_environment_value():
    from heffy.redact import redact

    assert FAKE_GROQ not in redact(f"groq key {FAKE_GROQ} rejected")
    assert "groq key" in redact(f"groq key {FAKE_GROQ} rejected")


def test_settings_mask_secret_fields_even_without_a_known_shape():
    redacted = diagnostics_export.redact_settings(
        {
            "provider": "fake:demo",
            "api_key": "plain-value-without-a-known-shape",
            "token": "opaque-token",
            "password": "hunter",
            "card_number": "1234",
            "paid": int(FAKE_CARD),
            "nested": {"refresh_token": "abc", "max_tokens": 600},
            FAKE_OPENAI: "value under a secret-shaped key",
        }
    )
    assert redacted["provider"] == "fake:demo"
    assert redacted["api_key"] == "[redacted]"
    assert redacted["token"] == "[redacted]"
    assert redacted["password"] == "[redacted]"
    assert redacted["card_number"] == "[redacted]"
    assert redacted["paid"] == "[redacted]"
    assert redacted["nested"]["refresh_token"] == "[redacted]"
    assert redacted["nested"]["max_tokens"] == 600
    assert "[redacted]" in redacted
    assert FAKE_OPENAI not in json.dumps(redacted)


def test_plural_credentials_are_masked_and_numeric_token_budgets_survive():
    redacted = diagnostics_export.redact_settings(
        {
            "tokens": ["opaque-token"],
            "refreshTokens": {"value": "refresh-secret"},
            "cards": [{"number": "4111111111111111"}],
            "passcodes": ["1234"],
            "apiKeys": {"openai": "plain-key"},
            "max_tokens": 600,
            "token_limit": 2048,
            "max_completion_tokens": 4096,
            "nested": {"tokens": "short", "token_limit": 999},
        }
    )
    assert redacted["tokens"] == "[redacted]"
    assert redacted["refreshTokens"] == "[redacted]"
    assert redacted["cards"] == "[redacted]"
    assert redacted["passcodes"] == "[redacted]"
    assert redacted["apiKeys"] == "[redacted]"
    assert redacted["max_tokens"] == 600
    assert redacted["token_limit"] == 2048
    assert redacted["max_completion_tokens"] == 4096
    assert redacted["nested"]["tokens"] == "[redacted]"
    assert redacted["nested"]["token_limit"] == 999


def test_settings_urls_are_exported_as_origins_only():
    redacted = diagnostics_export.redact_settings(
        {
            "brain_url": "ws://user:pass@127.0.0.1:8799/v1/session?token=secret",
            "stt_base_url": "https://speech.example/private/path?key=secret",
            "provider_base_url": "https://gateway.example/openai/secret-path",
            "base_urls": {"openai": "https://api.example/v1?key=" + FAKE_OPENAI},
            "proxy": "http://user:secret@proxy.example:3128/",
            "webhook": "https://user:secret@hook.example/private?token=secret",
            "custom_providers": [
                {"name": "mine", "base_url": "https://custom.example/v1/secret?token=abc", "model": "m"}
            ],
        }
    )
    assert redacted["brain_url"] == "ws://127.0.0.1:8799"
    assert redacted["stt_base_url"] == "https://speech.example"
    assert redacted["provider_base_url"] == "https://gateway.example"
    assert redacted["base_urls"]["openai"] == "https://api.example"
    assert redacted["proxy"] == "http://proxy.example:3128"
    assert redacted["webhook"] == "https://hook.example"
    assert redacted["custom_providers"][0]["base_url"] == "https://custom.example"
    assert FAKE_OPENAI not in json.dumps(redacted)
    for value in redacted.values():
        if isinstance(value, str):
            assert "secret" not in value and "?" not in value


def test_provider_key_embedded_in_a_url_hostname_is_redacted_archive_wide(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    app_folder = tmp / "appdata" / "Heffy"
    app_folder.mkdir(parents=True)
    (app_folder / "settings.json").write_text(
        json.dumps(
            {
                "provider": "fake:demo",
                "brain_url": f"https://{FAKE_OPENAI}.example.com:9443/v1/session?token=secret",
                "provider_base_url": f"https://gateway.{FAKE_OPENAI}.example.com/private/path?key=secret",
            }
        ),
        encoding="utf-8",
    )
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(
        tmp / "hostname-key.zip",
        {"support_link": f"https://{FAKE_OPENAI}.example.com/upload?key=secret"},
        cfg=cfg,
    )

    files = zip_text(out)
    for name, content in files.items():
        assert FAKE_OPENAI not in content, f"hostname key leaked into {name}"
    snapshot = json.loads(files["settings-redacted.json"])
    assert "example.com" in snapshot["brain_url"]
    assert snapshot["brain_url"].startswith("https://")
    facts = json.loads(files["facts.json"])
    assert "example.com" in facts["support_link"]


def test_every_provider_key_shape_in_url_hostnames_is_redacted_archive_wide(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    # Fake configured bearer secret (mixed case) checks pre-normalization scrubbing.
    monkeypatch.setenv("TEST_BEARER_TOKEN", FAKE_BEARER)
    shapes = {
        "openai": FAKE_OPENAI,
        "anthropic": FAKE_ANTHROPIC,
        "google": FAKE_GOOGLE,
        "groq": FAKE_GROQ,
        "openrouter": FAKE_OPENROUTER,
        "vercel": FAKE_VERCEL,
        "jwt": FAKE_JWT,
        "slack": FAKE_SLACK,
        "bearer": FAKE_BEARER,
    }
    app_folder = tmp / "appdata" / "Heffy"
    app_folder.mkdir(parents=True)
    settings = {
        "provider": "fake:demo",
        "brain_url": f"https://{FAKE_GOOGLE}.example.com:9443/v1/session",
        "provider_base_url": f"https://gateway.{FAKE_OPENAI}.example.com/v1",
        "custom_providers": [
            {
                "name": name,
                "base_url": f"https://{secret}.example.com/private/{name}?token=hidden",
                "model": "m",
            }
            for name, secret in shapes.items()
        ],
    }
    (app_folder / "settings.json").write_text(json.dumps(settings), encoding="utf-8")
    facts = {f"{name}_url": f"https://{secret}.example.com/{name}?key=hidden" for name, secret in shapes.items()}
    log_text = "\n".join(f"{name} URL https://{secret}.example.com/{name}" for name, secret in shapes.items())
    (local / "logs" / "app.log").write_text(log_text + "\n", encoding="utf-8")
    (local / "update-result.json").write_text(
        json.dumps({f"{name}_url": f"https://{secret}.example.com/" for name, secret in shapes.items()}),
        encoding="utf-8",
    )
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "all-hostnames.zip", facts, cfg=cfg)

    files = zip_text(out)
    for name, content in files.items():
        for label, secret in shapes.items():
            assert secret not in content, f"{label} hostname key leaked into {name}"
        assert "[url]" not in content, name
    for name in ("settings-redacted.json", "facts.json", "update-result.json"):
        assert "example.com" in files[name], name


def test_protected_settings_reader_uses_the_label_as_dpapi_entropy(monkeypatch):
    import sys
    import types

    calls = {}

    cred_module = types.ModuleType("win32cred")
    cred_module.CRED_TYPE_GENERIC = 1

    def cred_read(target, kind):
        calls["target"] = target
        calls["kind"] = kind
        return {"CredentialBlob": b"protected-blob"}

    cred_module.CredRead = cred_read

    crypt_module = types.ModuleType("win32crypt")

    def unprotect(blob, entropy, reserved, prompt, flags):
        calls.update(blob=blob, entropy=entropy, reserved=reserved, prompt=prompt, flags=flags)
        return None, json.dumps({"provider": "fake:protected"}).encode("utf-8")

    crypt_module.CryptUnprotectData = unprotect
    monkeypatch.setitem(sys.modules, "win32cred", cred_module)
    monkeypatch.setitem(sys.modules, "win32crypt", crypt_module)
    monkeypatch.setattr(sys, "platform", "win32")
    monkeypatch.setenv("HEFFY_KEYCHAIN_SERVICE", "dev.heffy.test")

    result = diagnostics_export._read_protected_settings()

    assert result == {"provider": "fake:protected"}
    assert calls["target"] == "dev.heffy.test/SETTINGS_SAFETY"
    assert calls["kind"] == 1
    assert calls["blob"] == b"protected-blob"
    assert calls["entropy"] == b"heffy settings safety v1"
    assert calls["flags"] == 1


def test_update_result_accepts_utf8_bom_and_masks_structured_fields(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    payload = json.dumps({"status": "ok", "password": FAKE_PASSWORD, "note": f"Bearer {FAKE_BEARER}"})
    (local / "update-result.json").write_bytes(b"\xef\xbb\xbf" + payload.encode("utf-8"))
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "bom-update.zip", {}, cfg=cfg)

    files = zip_text(out)
    result = json.loads(files["update-result.json"])
    assert result["status"] == "ok"
    assert result["password"] == "[redacted]"
    for name, content in files.items():
        assert FAKE_PASSWORD not in content, name
        assert FAKE_BEARER not in content, name


def test_malformed_update_result_emits_fixed_status_without_raw_text(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    (local / "update-result.json").write_text(
        '{"status":"ok","password":"' + FAKE_PASSWORD + '","broken":',
        encoding="utf-8",
    )
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "bad-update.zip", {}, cfg=cfg)

    files = zip_text(out)
    result = json.loads(files["update-result.json"])
    assert result == {"status": "invalid_json"}
    for name, content in files.items():
        assert FAKE_PASSWORD not in content, name


def test_missing_logs_folder_and_missing_update_result_still_work(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    shutil.rmtree(local / "logs", ignore_errors=True)
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "empty.zip", {}, cfg=cfg)

    files = zip_text(out)
    assert {"facts.json", "settings-redacted.json", "doctor.txt"} <= set(files)
    assert not any(name.startswith("logs/") for name in files)
    assert "update-result.json" not in files
    settings = json.loads(files["settings-redacted.json"])
    assert settings["settings_source"] == "standalone_python"


def test_each_log_keeps_only_its_last_2000_redacted_lines(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    lines = [f"line {i:04d} {FAKE_OPENAI if i == 2504 else 'plain'}" for i in range(2505)]
    (local / "logs" / "app.log").write_text("\n".join(lines) + "\n", encoding="utf-8")
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "tail.zip", {}, cfg=cfg)
    content = zip_text(out)["logs/app.txt"]
    kept = content.splitlines()
    assert len(kept) == 2000
    assert kept[0].startswith("line 0505 ")
    assert kept[-1].startswith("line 2504 ")
    assert FAKE_OPENAI not in content


def test_total_size_is_capped_and_keeps_the_newest_log_lines(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    monkeypatch.setattr(diagnostics_export, "MAX_TOTAL_BYTES", 20_000)
    # Several logs, each larger than the whole budget together.
    for name in ("app", "brain", "update"):
        path = local / ("updates" if name == "update" else "logs") / f"{name}.log"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("".join(f"{name} line {i:04d} " + "x" * 80 + "\n" for i in range(100)), encoding="utf-8")
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "capped.zip", {}, cfg=cfg)

    assert out.stat().st_size <= 20_000
    with zipfile.ZipFile(out) as z:
        total = sum(info.file_size for info in z.infolist())
        assert total <= 20_000
        assert "brain line 0099" in z.read("logs/brain.txt").decode("utf-8")


def test_each_log_source_keeps_its_own_tail_before_the_zip_cap(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    (local / "logs" / "brain.log").write_text("first source line\n", encoding="utf-8")
    data_logs = tmp / "home" / ".heffy" / "logs"
    data_logs.mkdir(parents=True)
    (data_logs / "brain.log").write_text("".join(f"second {i:04d}\n" for i in range(2005)), encoding="utf-8")
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "per-source.zip", {}, cfg=cfg)

    content = zip_text(out)["logs/brain.txt"]
    assert "first source line" in content
    assert "second 0004" not in content
    assert "second 0005" in content and "second 2004" in content
    assert content.count("second ") == 2000


def test_brain_log_keeps_only_status_and_safe_fields_from_failure_records(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    (local / "logs" / "brain.log").write_text(
        "\n".join(
            [
                "task t1 error: Model call failed (openai:gpt): private note about user screen",
                "task t2 timeout: Task exceeded its time limit",
                "task t3 refused: acting_lock",
                "task t4 failed: ValueError: private customer name",
                "task t5 origin wake: heard after the wake word, confirmations on",
                "--- the brain listens on port 9022",
                "",
            ]
        ),
        encoding="utf-8",
    )
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "safe-brain-log.zip", {}, cfg=cfg)

    content = zip_text(out)["logs/brain.txt"]
    assert "task t1 error" in content and "private note" not in content
    assert "Model call failed" not in content
    assert "task t2 timeout" in content and "Task exceeded" not in content
    assert "task t3 refused: acting_lock" in content
    assert "task t4 failed" in content and "private customer" not in content
    assert "task t5 origin wake" in content
    assert "--- the brain listens on port 9022" in content


def test_multiline_quoted_password_records_do_not_leak_continuation_lines(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    (local / "logs" / "app.log").write_text(
        'start line\nlogin password="FIRST-LINE\nCONTINUATION-SECRET\\"tail\nMORE-SECRET"\nafter line\n',
        encoding="utf-8",
    )
    # Genuinely unterminated: no closing quote; continuation and later lines must not leak.
    (local / "logs" / "brain.log").write_text(
        'broken password="UNCLOSED-SECRET\nUNCLOSED-CONTINUATION\nafter unclosed\n',
        encoding="utf-8",
    )
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "multiline-password.zip", {}, cfg=cfg)

    files = zip_text(out)
    all_text = "\n".join(files.values())
    for secret in (
        "FIRST-LINE",
        "CONTINUATION-SECRET",
        "MORE-SECRET",
        "UNCLOSED-SECRET",
        "UNCLOSED-CONTINUATION",
        "after unclosed",
    ):
        assert secret not in all_text, secret
    assert "start line" in files["logs/app.txt"]
    assert "after line" in files["logs/app.txt"]
    assert 'login password="[redacted]"' in files["logs/app.txt"]
    assert "broken password" in files["logs/brain.txt"]


@pytest.mark.parametrize("quote", ['"', "'"])
def test_unterminated_quoted_password_masks_everything_through_eof(quote):
    text = f"before\nlogin password={quote}OPEN-SECRET\nCONTINUATION-SECRET\nafter\n"
    redacted = diagnostics_export._redact_password_records(text)
    assert "before" in redacted
    assert "OPEN-SECRET" not in redacted
    assert "CONTINUATION-SECRET" not in redacted
    assert "after" not in redacted
    assert f"login password={quote}[redacted]{quote}" in redacted


def test_preopen_chain_rejects_reparse_ancestors_and_targets(tmp_path):
    outside = tmp_path / "outside"
    outside.mkdir()
    (outside / "secret.txt").write_text("SECRET\n", encoding="utf-8")
    link = tmp_path / "linked"
    make_directory_link(link, outside)
    assert diagnostics_export._lstat_without_reparse(link / "secret.txt", want_dir=False) is None
    assert diagnostics_export._lstat_without_reparse(link, want_dir=True) is None
    assert diagnostics_export._lstat_without_reparse(outside / "secret.txt", want_dir=False) is not None


def test_bounded_config_loader_reads_a_regular_user_config(fake_home, monkeypatch):
    from heffy import config as config_module

    local, tmp = fake_home
    block_network(monkeypatch)
    user_config = config_module.CONFIG_PATHS[0]
    user_config.parent.mkdir(parents=True)
    user_config.write_text('provider = "openai:bounded-model"\n', encoding="utf-8")

    out = export_bundle(tmp / "config-regular.zip", {})

    settings = json.loads(zip_text(out)["settings-redacted.json"])
    assert settings["provider"] == "openai:bounded-model"


def test_config_symlink_escape_is_not_followed(fake_home, monkeypatch):
    from heffy import config as config_module

    local, tmp = fake_home
    block_network(monkeypatch)
    monkeypatch.delenv("HEFFY_DATA_DIR", raising=False)
    outside_data = tmp / "outside-config-data"
    (outside_data / "logs").mkdir(parents=True)
    (outside_data / "logs" / "app.log").write_text("OUTSIDE-CONFIG-SECRET " + FAKE_OPENAI + "\n", encoding="utf-8")
    outside_config = tmp / "outside-config.toml"
    outside_config.write_text(
        f'provider = "openai:outside-model"\ndata_dir = "{outside_data.as_posix()}"\n',
        encoding="utf-8",
    )
    user_config = config_module.CONFIG_PATHS[0]
    user_config.parent.mkdir(parents=True)
    try:
        user_config.symlink_to(outside_config)
    except OSError as exc:
        pytest.skip(f"could not create config symlink: {exc}")

    out = export_bundle(tmp / "config-symlink.zip", {})

    files = zip_text(out)
    settings = json.loads(files["settings-redacted.json"])
    assert settings["provider"] != "openai:outside-model"
    for name, content in files.items():
        assert "OUTSIDE-CONFIG-SECRET" not in content, name
        assert FAKE_OPENAI not in content, name


def test_cli_diagnostics_export_uses_bounded_config_loader(fake_home, monkeypatch, capsys):
    from heffy import config as config_module

    local, tmp = fake_home
    block_network(monkeypatch)
    monkeypatch.delenv("HEFFY_DATA_DIR", raising=False)
    outside_data = tmp / "outside-cli-data"
    (outside_data / "logs").mkdir(parents=True)
    (outside_data / "logs" / "app.log").write_text("OUTSIDE-CLI-CONFIG-SECRET " + FAKE_OPENAI + "\n", encoding="utf-8")
    outside_config = tmp / "outside-cli.toml"
    outside_config.write_text(
        f'provider = "openai:outside-cli-model"\ndata_dir = "{outside_data.as_posix()}"\n',
        encoding="utf-8",
    )
    user_config = config_module.CONFIG_PATHS[0]
    user_config.parent.mkdir(parents=True)
    try:
        user_config.symlink_to(outside_config)
    except OSError as exc:
        pytest.skip(f"could not create config symlink: {exc}")
    out = tmp / "cli-bounded.zip"

    assert cli.main(["diagnostics", "export", "--out", str(out)]) == 0
    assert Path(capsys.readouterr().out.strip()) == out
    files = zip_text(out)
    settings = json.loads(files["settings-redacted.json"])
    assert settings["provider"] != "openai:outside-cli-model"
    for name, content in files.items():
        assert "OUTSIDE-CLI-CONFIG-SECRET" not in content, name
        assert FAKE_OPENAI not in content, name


def test_registered_custom_credential_env_is_redacted(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    from heffy import redact as redact_module

    custom_name = "MY_CUSTOM_REGISTERED_CREDENTIAL"
    custom_secret = "custom-credential-secret-98765"
    monkeypatch.setattr(redact_module, "_extra_envs", set())
    redact_module.remember_env(custom_name)
    monkeypatch.setenv(custom_name, custom_secret)
    (local / "logs" / "app.log").write_text(f"using {custom_secret} now\n", encoding="utf-8")
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "custom-env.zip", {}, cfg=cfg)

    files = zip_text(out)
    for name, content in files.items():
        assert custom_secret not in content, name


def test_a_link_above_the_local_data_root_is_rejected(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    outside_parent = tmp / "outside-parent"
    (outside_parent / "Heffy" / "logs").mkdir(parents=True)
    (outside_parent / "Heffy" / "logs" / "app.log").write_text(
        "ABOVE-ROOT-SECRET " + FAKE_OPENAI + "\n", encoding="utf-8"
    )
    link_parent = tmp / "link-parent"
    make_directory_link(link_parent, outside_parent)
    monkeypatch.setenv("LOCALAPPDATA", str(link_parent))
    safe_logs = tmp / "home" / ".heffy" / "logs"
    safe_logs.mkdir(parents=True)
    (safe_logs / "brain.log").write_text("inside brain line\n", encoding="utf-8")
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "above-root.zip", {}, cfg=cfg)

    files = zip_text(out)
    assert "inside brain line" in files["logs/brain.txt"]
    assert not any(name == "logs/app.txt" for name in files)
    for name, content in files.items():
        assert "ABOVE-ROOT-SECRET" not in content, name


def test_a_junction_to_an_outside_folder_with_same_named_files_is_skipped(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    outside = tmp / "outside-heffy"
    (outside / "logs").mkdir(parents=True)
    (outside / "logs" / "app.log").write_text("OUTSIDE-SECRET-LINE " + FAKE_OPENAI + "\n", encoding="utf-8")
    (outside / "logs" / "brain.log").write_text("OUTSIDE-BRAIN-LINE\n", encoding="utf-8")
    (outside / "update-result.json").write_text(json.dumps({"note": "OUTSIDE-UPDATE"}), encoding="utf-8")
    safe_data = tmp / "home" / ".heffy"
    (safe_data / "logs").mkdir(parents=True)
    (safe_data / "logs" / "brain.log").write_text("inside line\n", encoding="utf-8")
    shutil.rmtree(local)
    make_directory_link(local, outside)
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(safe_data))

    out = export_bundle(tmp / "junction-root.zip", {}, cfg=cfg)

    files = zip_text(out)
    assert "inside line" in files["logs/brain.txt"]
    assert not any(name.startswith("logs/update") for name in files)
    assert "update-result.json" not in files
    for name, content in files.items():
        assert "OUTSIDE-SECRET-LINE" not in content, name
        assert "OUTSIDE-BRAIN-LINE" not in content, name
        assert "OUTSIDE-UPDATE" not in content, name
        assert FAKE_OPENAI not in content, name


def short_name(path: Path) -> str:
    """The same folder with the short names Windows may use for it (RUNNER~1); the path itself where there are none."""
    if os.name != "nt":
        return str(path)
    buf = ctypes.create_unicode_buffer(32768)
    return buf.value if ctypes.windll.kernel32.GetShortPathNameW(str(path), buf, len(buf)) else str(path)


def test_logs_under_a_short_folder_name_are_in_the_bundle(fake_home, monkeypatch):
    """%TEMP% of a person with a long name is written C:\\Users\\RUNNER~1\\AppData\\Local\\Temp."""
    local, tmp = fake_home
    block_network(monkeypatch)
    (local / "logs" / "app.log").write_text("app started\n", encoding="utf-8")
    (local / "update-result.json").write_text(json.dumps({"note": "INSIDE-UPDATE"}), encoding="utf-8")
    monkeypatch.setenv("LOCALAPPDATA", short_name(local.parent))
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    files = zip_text(export_bundle(tmp / "short-name.zip", {}, cfg=cfg))

    assert "app started" in files["logs/app.txt"]
    assert "INSIDE-UPDATE" in files["update-result.json"]


def test_a_junction_logs_folder_with_same_named_files_is_skipped(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    outside_logs = tmp / "outside-logs"
    outside_logs.mkdir()
    (outside_logs / "app.log").write_text("OUTSIDE-SECRET-LINE " + FAKE_OPENAI + "\n", encoding="utf-8")
    shutil.rmtree(local / "logs")
    make_directory_link(local / "logs", outside_logs)
    (local / "update-result.json").write_text(json.dumps({"note": "INSIDE-UPDATE"}), encoding="utf-8")
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "junction-logs.zip", {}, cfg=cfg)

    files = zip_text(out)
    assert "update-result.json" in files and "INSIDE-UPDATE" in files["update-result.json"]
    assert not any(name.startswith("logs/") for name in files)
    for name, content in files.items():
        assert "OUTSIDE-SECRET-LINE" not in content, name
        assert FAKE_OPENAI not in content, name


def test_swapping_a_root_for_a_link_after_validation_does_not_read_outside(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    (local / "logs" / "app.log").write_text("SAFE-INSIDE-ROOT\n", encoding="utf-8")
    safe_data = tmp / "home" / ".heffy"
    (safe_data / "logs").mkdir(parents=True)
    (safe_data / "logs" / "brain.log").write_text("SAFE-BRAIN\n", encoding="utf-8")
    outside = tmp / "outside-swap"
    (outside / "logs").mkdir(parents=True)
    (outside / "logs" / "app.log").write_text("OUTSIDE-AFTER-VALIDATION " + FAKE_OPENAI + "\n", encoding="utf-8")
    real_trusted = diagnostics_export._trusted_root
    swapped = {"done": False}

    def swapping_trusted(root):
        result = real_trusted(root)
        if result is not None and not swapped["done"] and Path(root).name == "Heffy":
            swapped["done"] = True
            shutil.rmtree(local)
            make_directory_link(local, outside)
        return result

    monkeypatch.setattr(diagnostics_export, "_trusted_root", swapping_trusted)
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(safe_data))

    out = export_bundle(tmp / "swapped-root.zip", {}, cfg=cfg)

    files = zip_text(out)
    assert swapped["done"] is True
    assert "SAFE-BRAIN" in files["logs/brain.txt"]
    for name, content in files.items():
        assert "OUTSIDE-AFTER-VALIDATION" not in content, name
        assert FAKE_OPENAI not in content, name


def test_fifo_log_does_not_block_and_is_not_exported(fake_home, monkeypatch):
    if not hasattr(os, "mkfifo"):
        pytest.skip("FIFOs are not available on this platform")
    local, tmp = fake_home
    block_network(monkeypatch)
    fifo = local / "logs" / "app.log"
    try:
        os.mkfifo(fifo)
    except OSError as exc:
        pytest.skip(f"could not create FIFO: {exc}")
    (local / "logs" / "brain.log").write_text("regular brain line\n", encoding="utf-8")
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "fifo.zip", {}, cfg=cfg)

    files = zip_text(out)
    assert "regular brain line" in files["logs/brain.txt"]
    assert "logs/app.txt" not in files


def test_control_endpoint_requires_a_private_windows_home_acl(fake_home, monkeypatch):
    local, tmp = fake_home
    from heffy import _win32

    heffy_home = tmp / "home" / ".heffy"
    heffy_home.mkdir(parents=True)
    (heffy_home / "control-9001.json").write_text(
        json.dumps({"port": 9002, "token": "control-token"}), encoding="utf-8"
    )
    monkeypatch.setattr(
        diagnostics_export,
        "_windows_home_private",
        lambda home: _win32.home_directory_problem(str(home)) is None,
    )
    monkeypatch.setattr(_win32, "home_directory_problem", lambda _path: "the folder grants access to everyone.")
    assert diagnostics_export._control_endpoint() is None
    monkeypatch.setattr(_win32, "home_directory_problem", lambda _path: None)
    assert diagnostics_export._control_endpoint() == (9001, 9002, "control-token")


def test_doctor_does_not_refresh_the_model_check_even_with_a_live_brain(fake_home, monkeypatch):
    local, tmp = fake_home
    from heffy import doctor_report

    health = {
        "value": {
            "version": __version__,
            "provider": "openrouter:google/gemini-3.1-flash-lite",
            "provider_key": "present",
            "speech": {"stt": "parakeet:v3", "where": "device", "ready": True, "problem": None},
            "mode": "background",
            "modes": ["background"],
            "confirmations": True,
            "drive_consent": False,
            "screen": {"frames": True, "held": None},
            "model_check": {
                "spec": "openrouter:google/gemini-3.1-flash-lite",
                "checked": True,
                "ok": True,
                "listed": True,
                "at": time.time() - 30,
            },
        }
    }
    heffy_home = tmp / "home" / ".heffy"
    heffy_home.mkdir(parents=True, exist_ok=True)
    (heffy_home / "control-8765.json").write_text(json.dumps({"port": 8766, "token": "test-token"}), encoding="utf-8")
    monkeypatch.setattr(diagnostics_export, "_sockets_available", lambda: True)
    monkeypatch.setattr(diagnostics_export, "_windows_health", lambda _port, _token: health)
    monkeypatch.setattr(doctor_report, "ask_brain", lambda _port: health)

    def refreshed(_port):
        raise AssertionError("diagnostics export refreshed the model check with the provider")

    monkeypatch.setattr(doctor_report, "ask_model_check", refreshed)
    cfg = Config(
        provider="openrouter:google/gemini-3.1-flash-lite",
        decider="local",
        stt="off",
        data_dir=str(tmp / "home" / ".heffy"),
    )

    out = export_bundle(tmp / "live.zip", {}, cfg=cfg)

    doctor = json.loads(zip_text(out)["doctor.txt"])
    assert doctor["checks"]["brain"]["status"] == "running"
    assert doctor["checks"]["model"]["status"] == "ready"


def test_oversized_metadata_and_logs_stay_valid_and_within_the_cap(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    from heffy import doctor_report

    monkeypatch.setattr(diagnostics_export, "MAX_TOTAL_BYTES", 12_000)
    monkeypatch.setattr(
        doctor_report,
        "report",
        lambda cfg, port=8765, **kw: {
            "schema": 1,
            "name": "heffy",
            "version": __version__,
            "ok": False,
            "checks": {},
            "fixes": ["x" * 50000],
        },
    )
    (local / "logs" / "app.log").write_text(
        "".join(f"app line {i:04d} " + "x" * 80 + "\n" for i in range(200)), encoding="utf-8"
    )
    (local / "update-result.json").write_text(
        json.dumps({"status": "ok", "password": FAKE_PASSWORD, "blob": "z" * 50_000}),
        encoding="utf-8",
    )
    cfg = Config(
        provider="fake:demo",
        decider="local",
        stt="off",
        base_urls={"openai": "https://api.example/v1/" + "y" * 50_000},
        data_dir=str(tmp / "home" / ".heffy"),
    )

    out = export_bundle(tmp / "oversized.zip", {"huge": "h" * 50_000, "paid": int(FAKE_CARD)}, cfg=cfg)

    assert out.stat().st_size <= 12_000
    with zipfile.ZipFile(out) as z:
        files = {name: z.read(name).decode("utf-8", errors="replace") for name in z.namelist()}
        assert sum(info.file_size for info in z.infolist()) <= 12_000
    for name in ("facts.json", "settings-redacted.json", "doctor.txt", "update-result.json"):
        parsed = json.loads(files[name])
        assert isinstance(parsed, dict), name
    assert json.loads(files["update-result.json"])["truncated"] is True
    for name, content in files.items():
        assert FAKE_CARD not in content, name
        assert FAKE_PASSWORD not in content, name


def test_structured_redaction_keeps_json_valid_and_masks_update_password(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    update = {
        "status": "ok",
        "password": FAKE_PASSWORD,
        "card_number": int(FAKE_CARD),
        "nested": {"note": int(FAKE_CARD), "token": FAKE_BEARER},
    }
    (local / "update-result.json").write_text(json.dumps(update), encoding="utf-8")
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(
        tmp / "structured.zip",
        {"paid": int(FAKE_CARD), FAKE_OPENAI: "value under a secret-shaped key"},
        cfg=cfg,
    )

    files = zip_text(out)
    for name in ("facts.json", "settings-redacted.json", "doctor.txt", "update-result.json"):
        json.loads(files[name])
    result = json.loads(files["update-result.json"])
    assert result["password"] == "[redacted]"
    assert result["card_number"] == "[redacted]"
    assert result["nested"]["note"] == "[redacted]"
    assert result["nested"]["token"] == "[redacted]"
    facts = json.loads(files["facts.json"])
    assert facts["paid"] == "[redacted]"


def test_oversized_update_result_above_the_total_cap_is_a_valid_stub(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    monkeypatch.setattr(diagnostics_export, "MAX_TOTAL_BYTES", 8_000)
    (local / "update-result.json").write_text(
        json.dumps({"status": "ok", "password": FAKE_PASSWORD, "blob": "z" * 20_000}),
        encoding="utf-8",
    )
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "big-update.zip", {}, cfg=cfg)

    files = zip_text(out)
    result = json.loads(files["update-result.json"])
    assert result["truncated"] is True
    assert result["original_bytes"] > 20_000
    assert FAKE_PASSWORD not in files["update-result.json"]


@pytest.mark.parametrize("private_name", ["history.json", "history.json.bad", "settings.json.bad"])
def test_a_hardlink_alias_to_private_history_is_skipped(fake_home, monkeypatch, private_name):
    local, tmp = fake_home
    block_network(monkeypatch)
    history = local / private_name
    history.write_text('{"private": "HARDLINK-HISTORY"}', encoding="utf-8")
    try:
        os.link(history, local / "logs" / "app.log")
    except OSError:
        pytest.skip("hardlinks are not available on this filesystem")
    (local / "logs" / "brain.log").write_text("inside line\n", encoding="utf-8")
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "hardlink.zip", {}, cfg=cfg)

    files = zip_text(out)
    assert "inside line" in files["logs/brain.txt"]
    for name, content in files.items():
        assert "HARDLINK-HISTORY" not in content, name


@pytest.mark.skipif(os.name == "nt", reason="POSIX publish fallback only")
def test_posix_publish_fallback_uses_exclusive_create_and_preserves_existing_destination(tmp_path, monkeypatch):
    temp = tmp_path / "temp.zip"
    temp.write_bytes(b"new bundle bytes")
    dest = tmp_path / "bundle.zip"
    dest.write_bytes(b"existing bundle bytes")

    def no_link(*args, **kwargs):
        raise OSError(errno.EOPNOTSUPP, "hard links unsupported")

    monkeypatch.setattr(diagnostics_export.os, "link", no_link)

    with pytest.raises(FileExistsError):
        diagnostics_export._publish_without_replacing(temp, dest)
    assert dest.read_bytes() == b"existing bundle bytes"
    assert temp.read_bytes() == b"new bundle bytes"

    dest.unlink()
    diagnostics_export._publish_without_replacing(temp, dest)
    assert dest.read_bytes() == b"new bundle bytes"


@pytest.mark.skipif(os.name == "nt", reason="POSIX publish fallback only")
def test_posix_publish_fallback_does_not_overwrite_or_delete_a_substituted_destination(tmp_path, monkeypatch):
    def no_link(*args, **kwargs):
        raise OSError(errno.EOPNOTSUPP, "hard links unsupported")

    monkeypatch.setattr(diagnostics_export.os, "link", no_link)
    real_copy = diagnostics_export.shutil.copyfileobj

    temp = tmp_path / "temp.zip"
    temp.write_bytes(b"new bundle bytes")
    dest = tmp_path / "bundle.zip"

    def substitute_then_copy(source, target):
        dest.unlink()
        dest.write_bytes(b"concurrent destination")
        real_copy(source, target)

    monkeypatch.setattr(diagnostics_export.shutil, "copyfileobj", substitute_then_copy)
    diagnostics_export._publish_without_replacing(temp, dest)
    assert dest.read_bytes() == b"concurrent destination"

    dest.unlink()
    temp2 = tmp_path / "temp2.zip"
    temp2.write_bytes(b"second bundle bytes")

    def substitute_then_fail(source, target):
        dest.unlink()
        dest.write_bytes(b"concurrent replacement")
        raise OSError("disk full")

    monkeypatch.setattr(diagnostics_export.shutil, "copyfileobj", substitute_then_fail)
    with pytest.raises(OSError):
        diagnostics_export._publish_without_replacing(temp2, dest)
    assert dest.read_bytes() == b"concurrent replacement"


def test_a_failed_write_preserves_the_existing_bundle_and_cleans_up(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    dest = tmp / "existing.zip"
    dest.write_bytes(b"old bundle bytes")
    real_zip = zipfile.ZipFile

    class FailingZip:
        def __init__(self, *args, **kwargs):
            self.inner = real_zip(*args, **kwargs)

        def __enter__(self):
            return self

        def __exit__(self, *exc):
            self.inner.close()

        def writestr(self, name, data):
            if name == "doctor.txt":
                raise OSError("disk full")
            return self.inner.writestr(name, data)

    monkeypatch.setattr(diagnostics_export.zipfile, "ZipFile", FailingZip)
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    with pytest.raises(OSError):
        export_bundle(dest, {}, cfg=cfg)

    assert dest.read_bytes() == b"old bundle bytes"
    assert [p for p in tmp.iterdir() if p.name.endswith(".tmp")] == []


def test_a_symlink_alias_to_private_history_inside_the_folder_is_skipped(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    history = local / "history.json"
    history.write_text('{"private": "HISTORY-CONTENT"}', encoding="utf-8")
    (local / "logs" / "brain.log").write_text("inside line\n", encoding="utf-8")
    try:
        (local / "logs" / "app.log").symlink_to(history)
        (local / "update-result.json").symlink_to(history)
    except OSError:
        pytest.skip("symlinks are not available to this user")
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "alias.zip", {}, cfg=cfg)

    files = zip_text(out)
    assert "inside line" in files["logs/brain.txt"]
    assert "update-result.json" not in files
    for name, content in files.items():
        assert "HISTORY-CONTENT" not in content, name


def test_cli_diagnostics_export_prints_the_saved_path(fake_home, monkeypatch, capsys):
    local, tmp = fake_home
    from heffy import home

    block_network(monkeypatch)
    monkeypatch.setattr(home, "require_normal_user", lambda: None)
    (local / "logs" / "app.log").write_text("app started\n", encoding="utf-8")
    out = tmp / "from-cli.zip"

    assert cli.main(["diagnostics", "export", "--out", str(out)]) == 0

    printed = capsys.readouterr().out.strip()
    assert Path(printed) == out
    assert out.is_file()
    assert "facts.json" in zip_text(out)


def test_cli_default_names_are_unique_and_never_replace_an_existing_file(fake_home, monkeypatch, capsys):
    local, tmp = fake_home
    block_network(monkeypatch)
    monkeypatch.setattr(cli.time, "strftime", lambda _fmt: "20260102-030405")
    out_dir = tmp / "exports"
    out_dir.mkdir()
    existing = out_dir / "manual.zip"
    existing.write_bytes(b"keep me")

    assert cli.main(["diagnostics", "export", "--out", str(out_dir)]) == 0
    first = Path(capsys.readouterr().out.strip())
    assert cli.main(["diagnostics", "export", "--out", str(out_dir)]) == 0
    second = Path(capsys.readouterr().out.strip())
    assert first != second and first.is_file() and second.is_file()

    assert cli.main(["diagnostics", "export", "--out", str(existing)]) == 1
    assert existing.read_bytes() == b"keep me"
    assert "already exists" in capsys.readouterr().err


def test_export_uses_redacted_desktop_settings_and_the_app_selected_port(fake_home, monkeypatch):
    local, tmp = fake_home
    from heffy import doctor_report

    block_network(monkeypatch)
    app_folder = tmp / "appdata" / "Heffy"
    app_folder.mkdir(parents=True)
    settings = {
        "provider": "openrouter:secret-model",
        "decider": "openai:decider",
        "brain_url": "ws://127.0.0.1:8799/v1/session",
        "voice_local": True,
        "speech_model": "parakeet:v3",
        "api_key": FAKE_OPENAI,
        "unknown_secret": FAKE_PASSWORD,
        "custom_providers": [
            {
                "name": "mine",
                "base_url": f"https://api.example/v1?key={FAKE_OPENAI}",
                "model": "m",
                "token": FAKE_BEARER,
            }
        ],
    }
    (app_folder / "settings.json").write_text(json.dumps(settings), encoding="utf-8")
    heffy_home = tmp / "home" / ".heffy"
    heffy_home.mkdir(parents=True)
    (heffy_home / "control-9001.json").write_text(json.dumps({"port": 9002, "token": "local"}), encoding="utf-8")
    seen: list[tuple[str, int]] = []
    real_report = doctor_report.report

    def spy(cfg, port=8765, **kwargs):
        seen.append((cfg.provider, port))
        return real_report(cfg, port, **kwargs)

    monkeypatch.setattr(doctor_report, "report", spy)
    cfg = Config(provider="fake:standalone", decider="local", stt="off", data_dir=str(heffy_home))

    out = export_bundle(tmp / "desktop.zip", {}, cfg=cfg)

    files = zip_text(out)
    snapshot = json.loads(files["settings-redacted.json"])
    assert snapshot["settings_source"] == "desktop_app_persisted_unverified"
    assert snapshot["settings_verified"] is False
    assert "unverified" in snapshot["note"]
    assert snapshot["provider"] == "openrouter:secret-model"
    assert snapshot["brain_url"] == "ws://127.0.0.1:8799"
    assert snapshot["effective_stt"] == "parakeet:v3"
    assert "api_key" not in snapshot and "unknown_secret" not in snapshot
    assert "countdown" not in snapshot
    assert snapshot["custom_providers"][0]["base_url"] == "https://api.example"
    assert seen and seen[0] == ("openrouter:secret-model", 9001)
    for name, content in files.items():
        assert FAKE_OPENAI not in content, name
        assert FAKE_PASSWORD not in content, name
        assert FAKE_BEARER not in content, name


def test_protected_desktop_settings_copy_wins_over_roaming_settings_file(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    app_folder = tmp / "appdata" / "Heffy"
    app_folder.mkdir(parents=True)
    (app_folder / "settings.json").write_text(
        json.dumps(
            {
                "provider": "fake:file",
                "confirm_risky": False,
                "drive_consent": True,
                "wake_on": False,
                "wake_word": "FileWord",
                "text_size": "large",
            }
        ),
        encoding="utf-8",
    )
    monkeypatch.setattr(
        diagnostics_export,
        "_read_protected_settings",
        lambda: protected_settings(
            provider="fake:protected",
            confirm_risky=True,
            drive_consent=False,
            wake_on=True,
            wake_word="ProtectedWord",
            wake_sensitivity="high",
        ),
    )
    cfg = Config(provider="fake:standalone", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "protected.zip", {}, cfg=cfg)

    snapshot = json.loads(zip_text(out)["settings-redacted.json"])
    assert snapshot["settings_source"] == "desktop_app_protected"
    assert snapshot["settings_verified"] is True
    assert snapshot["provider"] == "fake:protected"
    assert snapshot["confirm_risky"] is True
    assert snapshot["drive_consent"] is False
    assert snapshot["wake_on"] is True
    assert snapshot["wake_word"] == "ProtectedWord"
    assert snapshot["wake_sensitivity"] == "high"
    assert snapshot["text_size"] == "large"


@pytest.mark.parametrize(
    "field",
    [
        "confirm_risky",
        "drive_consent",
        "mode",
        "provider",
        "decider",
        "live_provider",
        "brain_url",
        "auto_start_brain",
        "see_heffy",
        "capture_mode",
        "disclosure_accepted",
        "stt",
        "voice_local",
        "memory_enabled",
        "voice_on",
        "voice_engine",
        "show_buddy",
        "countdown",
        "talk_shortcut",
        "open_shortcut",
        "drawing_on",
    ],
)
def test_protected_safety_schema_requires_each_required_field(field):
    value = protected_settings()
    value.pop(field)
    assert diagnostics_export._validated_protected_settings(value) is None


def test_protected_safety_schema_applies_deserialization_defaults():
    value = protected_settings()
    value.pop("private_app")
    value.pop("speech_model")
    value.pop("microphone_id")
    parsed = diagnostics_export._validated_protected_settings(value)
    assert parsed is not None
    assert parsed["private_app"] is None and parsed["speech_model"] is None and parsed["microphone_id"] is None
    assert parsed["launch_at_login"] is False
    assert parsed["installer_stamp"] is None
    assert parsed["wake_on"] is False
    assert parsed["wake_word"] == "Heffy"
    assert parsed["wake_sensitivity"] == "normal"
    assert parsed["wake_chime"] is True
    assert parsed["provider_base_url"] == ""
    assert parsed["stt_base_url"] == ""
    assert parsed["acting_default"] is False


def test_incomplete_protected_settings_are_not_verified(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    app_folder = tmp / "appdata" / "Heffy"
    app_folder.mkdir(parents=True)
    (app_folder / "settings.json").write_text(
        json.dumps({"provider": "fake:file", "confirm_risky": False, "text_size": "large"}),
        encoding="utf-8",
    )
    monkeypatch.setattr(
        diagnostics_export,
        "_read_protected_settings",
        lambda: {
            "provider": "fake:protected",
            "confirm_risky": True,
            "drive_consent": False,
            "wake_on": True,
            "wake_word": "ProtectedWord",
            "wake_sensitivity": "high",
        },
    )
    cfg = Config(provider="fake:standalone", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "incomplete-protected.zip", {}, cfg=cfg)

    snapshot = json.loads(zip_text(out)["settings-redacted.json"])
    assert snapshot["settings_source"] == "desktop_app_persisted_unverified"
    assert snapshot["settings_verified"] is False
    assert snapshot["provider"] == "fake:file"


def test_valid_legacy_protected_snapshot_applies_rust_defaults_over_persisted_file(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    app_folder = tmp / "appdata" / "Heffy"
    app_folder.mkdir(parents=True)
    (app_folder / "settings.json").write_text(
        json.dumps(
            {
                "provider": "fake:file",
                "wake_on": True,
                "wake_word": "FileWord",
                "wake_sensitivity": "high",
                "wake_chime": False,
                "launch_at_login": True,
                "provider_base_url": "https://file.example/v1",
                "stt_base_url": "https://file.example/v1",
                "text_size": "large",
            }
        ),
        encoding="utf-8",
    )
    monkeypatch.setattr(
        diagnostics_export,
        "_read_protected_settings",
        lambda: protected_settings(provider="fake:protected"),
    )
    cfg = Config(provider="fake:standalone", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "legacy-protected.zip", {}, cfg=cfg)

    snapshot = json.loads(zip_text(out)["settings-redacted.json"])
    assert snapshot["settings_source"] == "desktop_app_protected"
    assert snapshot["settings_verified"] is True
    assert snapshot["provider"] == "fake:protected"
    assert snapshot["wake_on"] is False
    assert snapshot["wake_word"] == "Heffy"
    assert snapshot["wake_sensitivity"] == "normal"
    assert snapshot["wake_chime"] is True
    assert snapshot["launch_at_login"] is False
    assert snapshot["provider_base_url"] == ""
    assert snapshot["stt_base_url"] == ""
    assert snapshot["text_size"] == "large"


def export_model_doctor(fake_home, monkeypatch, model_check, *, provider="openrouter:google/gemini-3.1-flash-lite"):
    local, tmp = fake_home
    from heffy import doctor_report

    health = {
        "value": {
            "version": __version__,
            "provider": provider,
            "provider_key": "present",
            "speech": {"stt": "parakeet:v3", "where": "device", "ready": True, "problem": None},
            "mode": "background",
            "modes": ["background"],
            "confirmations": True,
            "drive_consent": False,
            "screen": {"frames": True, "held": None},
            "model_check": model_check,
        }
    }
    heffy_home = tmp / "home" / ".heffy"
    heffy_home.mkdir(parents=True, exist_ok=True)
    (heffy_home / "control-8765.json").write_text(json.dumps({"port": 8766, "token": "test-token"}), encoding="utf-8")
    monkeypatch.setattr(diagnostics_export, "_sockets_available", lambda: True)
    monkeypatch.setattr(diagnostics_export, "_windows_health", lambda _port, _token: health)
    monkeypatch.setattr(doctor_report, "ask_brain", lambda _port: health)

    def refreshed(_port):
        raise AssertionError("diagnostics export refreshed the model check with the provider")

    monkeypatch.setattr(doctor_report, "ask_model_check", refreshed)
    cfg = Config(provider=provider, decider="local", stt="off", data_dir=str(heffy_home))

    out = export_bundle(tmp / "live-model.zip", {}, cfg=cfg)
    return json.loads(zip_text(out)["doctor.txt"])


@pytest.mark.parametrize("age, status", [(59, "ready"), (61, "stale")])
def test_model_check_freshness_uses_the_doctors_threshold(fake_home, monkeypatch, age, status):
    from heffy import health as health_module

    block_network(monkeypatch)
    monkeypatch.setattr(health_module, "MODEL_CHECK_FRESH_S", 60.0)
    current = {
        "spec": "openrouter:google/gemini-3.1-flash-lite",
        "checked": True,
        "ok": True,
        "listed": True,
        "at": time.time() - age,
    }

    doctor = export_model_doctor(fake_home, monkeypatch, current)

    assert doctor["checks"]["model"]["status"] == status
    assert doctor["checks"]["model"]["ok"] is (status == "ready")


@pytest.mark.parametrize("timestamp", ["missing", None, "recent", True])
def test_model_check_with_unknown_timestamp_is_stale_not_ready(fake_home, monkeypatch, timestamp):
    block_network(monkeypatch)
    current = {
        "spec": "openrouter:google/gemini-3.1-flash-lite",
        "checked": True,
        "ok": True,
        "listed": True,
    }
    if timestamp != "missing":
        current["at"] = timestamp

    doctor = export_model_doctor(fake_home, monkeypatch, current)

    assert doctor["checks"]["model"]["status"] == "stale"
    assert doctor["checks"]["model"]["ok"] is False
    assert doctor["ok"] is False


def test_windows_doctor_keeps_brain_and_control_ports_separate(fake_home, monkeypatch):
    local, tmp = fake_home
    from heffy import doctor_report

    heffy_home = tmp / "home" / ".heffy"
    heffy_home.mkdir(parents=True)
    (heffy_home / "control-8765.json").write_text(
        json.dumps({"port": 9123, "token": "control-token"}), encoding="utf-8"
    )
    endpoint = diagnostics_export._control_endpoint()
    assert endpoint == (8765, 9123, "control-token")
    seen: list[tuple[int, tuple[int, str] | None]] = []

    def health(port, token):
        seen.append((port, token))
        return None

    def report_spy(cfg, port=8765, **kwargs):
        seen.append(("report-port", port))
        kwargs["ask"](port)
        return {"schema": 1, "name": "heffy", "version": __version__, "ok": False, "checks": {}, "fixes": []}

    monkeypatch.setattr(sys, "platform", "win32")
    monkeypatch.setattr(diagnostics_export, "_sockets_available", lambda: True)
    monkeypatch.setattr(diagnostics_export, "_windows_health", health)
    monkeypatch.setattr(doctor_report, "report", report_spy)
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(heffy_home))

    doctor_port = diagnostics_export._doctor_port(None, {}, endpoint)
    diagnostics_export._doctor_text(cfg, port=doctor_port, endpoint=endpoint)

    assert doctor_port == 8765
    assert ("report-port", 8765) in seen
    assert (9123, "control-token") in seen


def test_doctor_uses_the_actual_moved_brain_port_when_available(fake_home, monkeypatch):
    local, tmp = fake_home
    from heffy import doctor_report

    block_network(monkeypatch)
    app_folder = tmp / "appdata" / "Heffy"
    app_folder.mkdir(parents=True)
    (app_folder / "settings.json").write_text(
        json.dumps({"brain_url": "ws://127.0.0.1:8799/v1/session"}), encoding="utf-8"
    )
    (local / "logs" / "brain.log").write_text(
        "Port 8799 is used, so my brain runs elsewhere\n--- the brain listens on port 9022\n",
        encoding="utf-8",
    )
    seen: list[int] = []
    real_report = doctor_report.report

    def spy(cfg, port=8765, **kwargs):
        seen.append(port)
        return real_report(cfg, port, **kwargs)

    monkeypatch.setattr(doctor_report, "report", spy)
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    export_bundle(tmp / "moved-port.zip", {}, cfg=cfg)

    assert seen == [9022]


def test_export_does_not_launch_subprocess_and_reports_unknown_chatgpt_sign_in(fake_home, monkeypatch):
    local, tmp = fake_home
    from heffy import doctor_report

    block_network(monkeypatch)
    heffy_home = tmp / "home" / ".heffy"
    heffy_home.mkdir(parents=True, exist_ok=True)
    (heffy_home / "control-8765.json").write_text(json.dumps({"port": 8766, "token": "test-token"}), encoding="utf-8")
    monkeypatch.setattr(diagnostics_export, "_sockets_available", lambda: True)
    health = {
        "value": {
            "version": __version__,
            "provider": "chatgpt:gpt-5",
            "provider_key": "present",
            "speech": {"stt": "off", "where": "off", "ready": False},
            "mode": "background",
            "modes": ["background"],
            "confirmations": True,
            "drive_consent": False,
            "screen": {"frames": True, "held": None},
        }
    }
    monkeypatch.setattr(diagnostics_export, "_windows_health", lambda _port, _token: health)
    monkeypatch.setattr(doctor_report, "ask_brain", lambda _port: health)

    def no_process(*args, **kwargs):
        raise AssertionError("diagnostics export launched a subprocess")

    monkeypatch.setattr(subprocess, "run", no_process)
    monkeypatch.setattr(subprocess, "Popen", no_process)
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "no-subprocess.zip", {}, cfg=cfg)

    doctor = json.loads(zip_text(out)["doctor.txt"])
    assert doctor["checks"]["model"]["status"] == "unknown"
    assert "sign-in state is unknown" in doctor["checks"]["model"]["detail"]


def test_installed_bundled_cpython_layout_reports_installed_mode(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    installed_python = tmp / "Program Files" / "Heffy" / "brain" / "python" / "python.exe"
    monkeypatch.setattr(sys, "executable", str(installed_python))
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(tmp / "home" / ".heffy"))

    out = export_bundle(tmp / "installed.zip", {}, cfg=cfg)

    facts = json.loads(zip_text(out)["facts.json"])
    assert facts["install_mode"] == "installed"


def test_export_with_default_config_and_no_provider_configured(fake_home, monkeypatch):
    local, tmp = fake_home
    block_network(monkeypatch)
    for name in list(os.environ):
        if name.endswith("_API_KEY"):
            monkeypatch.delenv(name, raising=False)
    out = export_bundle(tmp / "default.zip", {})

    files = zip_text(out)
    assert json.loads(files["facts.json"])["app_version"] == __version__
    settings = json.loads(files["settings-redacted.json"])
    assert settings["provider"]
    assert settings["settings_source"] == "standalone_python"
    assert "not the desktop app" in settings["note"]
    assert files["doctor.txt"]
