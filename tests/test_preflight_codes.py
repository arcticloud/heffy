"""The installer/first-run preflight reason codes are one list in two languages.

`clients/windows-app/src/preflight.rs` is the app's copy and
`src/heffy/preflight_codes.py` is the doctor's copy. These tests parse the Rust
source (as the gate and line parity tests parse theirs) and check that the
codes, the plain sentences and the actions are identical, so the app and
`heffy-cli doctor` can never tell a person two different things about the same
problem. Offline integration tests also cover the injectable live probes, the
structured `doctor --json` report and the CLI entry point.
"""

from __future__ import annotations

import json
import re
import sys
import time
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace

import pytest

from heffy import __version__, cli, doctor_report
from heffy import preflight_codes as pc

ROOT = Path(__file__).resolve().parents[1]
RUST = ROOT / "clients/windows-app/src/preflight.rs"
MINIMUM = {
    "unsupported_windows",
    "unsupported_arch",
    "s_mode",
    "low_disk",
    "webview2_missing",
    "heffy_running_blocks_upgrade",
    "old_version_blocks_upgrade",
    "no_permission",
    "uac_declined",
}
JARGON = ("hresult", "0x", "msi", "stack trace", "exception", "traceback", "win32 error", "{", "}")


def _rust_source() -> str:
    assert RUST.is_file(), f"missing {RUST}"
    return RUST.read_text(encoding="utf-8")


def _rust_codes() -> tuple[list[str], dict[str, tuple[str, str]]]:
    src = _rust_source()
    # `Code::Variant => "code_name",` in `name()`, in declaration order.
    names = re.findall(r'Code::(\w+)\s*=>\s*"([a-z][a-z0-9_]*)"', src)
    assert names, "no reason code names found in preflight.rs"
    variants = [v for v, _ in names]
    codes = [c for _, c in names]
    # `Code::Variant => ("sentence", "action"),` in `message()`.
    messages = {v: (s, a) for v, s, a in re.findall(r'Code::(\w+)\s*=>\s*\(\s*"([^"]*)"\s*,\s*"([^"]*)"\s*\)', src)}
    assert set(messages) == set(variants), (set(variants) - set(messages), set(messages) - set(variants))
    assert re.findall(r'Code::(\w+)\s*=>\s*\(\s*"', src) == variants, "message() order differs"
    return codes, {c: messages[v] for v, c in names}


def test_the_python_and_rust_code_lists_are_identical():
    codes, by_code = _rust_codes()
    assert codes == list(pc.CODES), "the doctor's codes must be in the same order as the app's"
    assert set(pc.CODES) >= MINIMUM
    for code in codes:
        assert pc.message(code) == by_code[code], f"message differs for {code}"
        assert pc.CODES[code] == by_code[code]


@pytest.mark.parametrize("code", sorted(pc.CODES))
def test_every_message_is_one_plain_sentence_and_one_action(code):
    sentence, action = pc.message(code)
    for text in (sentence, action):
        assert text and text[0].isupper(), text
        assert text.endswith("."), text
        assert len(text) > 20, text
        low = text.lower()
        for word in JARGON:
            assert word not in low, f"{word!r} in {text!r}"
    assert sentence != action


CASES = [
    ({"windows_major": 6, "windows_build": 7601}, "unsupported_windows"),
    ({"windows_build": pc.MIN_WINDOWS_BUILD - 1}, "unsupported_windows"),
    ({"arch": "arm64"}, "unsupported_arch"),
    ({"arch": "x86"}, "unsupported_arch"),
    ({"s_mode": True}, "s_mode"),
    ({"free_disk_bytes": pc.MIN_FREE_DISK_BYTES - 1}, "low_disk"),
    ({"webview2_installed": False}, "webview2_missing"),
    ({"heffy_running": True}, "heffy_running_blocks_upgrade"),
    ({"old_version_blocks_upgrade": True}, "old_version_blocks_upgrade"),
    ({"can_write_data_dir": False}, "no_permission"),
    ({"uac_declined": True}, "uac_declined"),
]


@pytest.mark.parametrize("change, code", CASES)
def test_every_code_comes_from_a_fake_environment(change, code):
    facts = replace(pc.Facts(), **change)
    assert pc.blocker(facts) == code
    sentence, action = pc.message(code)
    lines = pc.doctor_lines(facts=facts)
    text = "\n".join(lines)
    assert code in text and sentence in text and action in text
    assert pc.doctor_fix(facts=facts) == action


def test_the_happy_path_is_silent_and_needs_no_question_or_click():
    happy = pc.Facts()
    assert pc.blocker(happy) is None
    assert pc.doctor_fix(facts=happy) is None
    lines = pc.doctor_lines(facts=happy)
    assert len(lines) == 1 and "requirements" in lines[0]


def _fake_probes(**over):
    base = {
        "platform": "win32",
        "windows_version": lambda: (10, 22_631),
        "machine": lambda: "AMD64",
        "s_mode": lambda: False,
        "disk": lambda: (8 * 1024 * 1024 * 1024, True),
        "webview2": lambda: True,
        "writable": lambda: True,
        "writable_local": lambda: True,
        "first_run": lambda: True,
    }
    base.update(over)
    return SimpleNamespace(**base)


PROBE_CASES = [
    ({"windows_version": lambda: (6, 7601)}, "unsupported_windows"),
    ({"machine": lambda: "ARM64"}, "unsupported_arch"),
    ({"s_mode": lambda: True}, "s_mode"),
    ({"disk": lambda: (pc.MIN_FREE_DISK_BYTES - 1, True)}, "low_disk"),
    ({"webview2": lambda: False}, "webview2_missing"),
    ({"writable": lambda: False}, "no_permission"),
    ({"writable_local": lambda: False}, "no_permission"),
]


@pytest.mark.parametrize("change, code", PROBE_CASES)
def test_live_probe_adapter_path_returns_each_blocker_without_touching_this_pc(change, code):
    facts = pc.inspect(_fake_probes(**change))
    assert facts is not None
    assert pc.blocker(facts) == code
    sentence, action = pc.message(code)
    lines = pc.doctor_lines(facts=facts)
    assert lines[0].startswith(code + ":")
    assert sentence in lines[0] and action in lines[1]


def test_live_probe_adapter_happy_path_and_non_windows():
    facts = pc.inspect(_fake_probes())
    assert facts is not None and pc.blocker(facts) is None
    assert pc.inspect(_fake_probes(platform="linux")) is None
    assert pc.doctor_lines(facts=facts) == ["This PC meets Heffy's requirements."]


def test_low_disk_is_only_a_first_run_requirement_and_probe_failure_is_unknown():
    low = _fake_probes(disk=lambda: (pc.MIN_FREE_DISK_BYTES - 1, True))
    assert pc.blocker(pc.inspect(low)) == "low_disk"
    later = _fake_probes(disk=lambda: (pc.MIN_FREE_DISK_BYTES - 1, True), first_run=lambda: False)
    assert pc.blocker(pc.inspect(later)) is None
    failed_probe = _fake_probes(disk=lambda: (0, False))
    facts = pc.inspect(failed_probe)
    assert facts is not None and facts.free_disk_bytes == 0 and not facts.disk_space_known
    assert pc.blocker(facts) is None


def test_writable_folder_checks_directory_type_and_effective_permission(tmp_path):
    folder = tmp_path / "Heffy"
    folder.mkdir()
    assert pc._writable_folder(folder, probe=lambda _p, _r=None: True)
    blocker_file = tmp_path / "HeffyFile"
    blocker_file.write_text("x", encoding="utf-8")
    assert not pc._writable_folder(blocker_file, probe=lambda _p, _r=None: True), "a regular file is not a folder"
    missing_under_file = blocker_file / "child"
    assert not pc._writable_folder(missing_under_file, probe=lambda _p, _r=None: True)
    missing = tmp_path / "new" / "Heffy"
    seen: list[tuple[Path, int | None]] = []
    assert pc._writable_folder(missing, probe=lambda p, r: seen.append((p, r)) or True)
    assert seen == [(tmp_path, pc.FILE_ADD_SUBDIRECTORY)], (
        "a missing folder is checked on its existing parent for the right that creates a folder"
    )
    assert not pc._writable_folder(folder, probe=lambda _p, _r=None: False)
    if sys.platform == "win32":
        assert pc._win_dir_writable(folder)
        assert pc._win_dir_writable(tmp_path, pc.FILE_ADD_SUBDIRECTORY)
        assert not pc._win_dir_writable(blocker_file)
        assert not pc._win_dir_writable(blocker_file, pc.FILE_ADD_SUBDIRECTORY)


def test_disk_probe_uses_real_destination_volumes_and_distinguishes_failure(tmp_path):
    data = tmp_path / "roaming" / "Heffy"
    local = tmp_path / "local" / "Heffy"
    install = tmp_path / "apps" / "Heffy" / "bin"
    for d in (data, local, install):
        d.mkdir(parents=True)
    dests = pc.disk_destinations(data=data, local=local, exe_dir=install)
    assert dests == [data, local, install]
    sizes = {data: 9 * 1024**3, local: 100, install: 8 * 1024**3}
    assert pc._disk_space(dests, probe=lambda p: sizes[p]) == (100, True)
    one_failed = {local: 8 * 1024**3, install: 8 * 1024**3}
    assert pc._disk_space(dests, probe=lambda p: one_failed.get(p)) == (8 * 1024**3, True)

    def all_fail(_p):
        raise OSError("probe failed")

    assert pc._disk_space(dests, probe=all_fail) == (0, False)


def test_disk_probe_uses_the_bytes_available_to_the_caller(tmp_path):
    """A disk quota limits the caller's available bytes, not the volume's
    total free space; the app reads available-to-caller, so the doctor must
    read the same number (Sol review round 2)."""
    (tmp_path / "Heffy").mkdir()
    if sys.platform == "win32":
        import ctypes
        from ctypes import wintypes

        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        get_free = kernel32.GetDiskFreeSpaceExW
        get_free.argtypes = [
            wintypes.LPCWSTR,
            ctypes.POINTER(wintypes.ULARGE_INTEGER),
            wintypes.LPVOID,
            wintypes.LPVOID,
        ]
        get_free.restype = wintypes.BOOL
        available = wintypes.ULARGE_INTEGER(0)
        assert get_free(str(tmp_path), ctypes.byref(available), None, None)
        assert pc._caller_free_bytes(tmp_path) == int(available.value)
        assert pc._disk_space([tmp_path]) == (int(available.value), True)
    else:
        import os

        st = os.statvfs(tmp_path)
        assert pc._caller_free_bytes(tmp_path) == int(st.f_bavail * st.f_frsize)


def test_the_default_disk_probe_ignores_volume_wide_free_space_on_windows(tmp_path, monkeypatch):
    (tmp_path / "Heffy").mkdir()
    # A fake volume-wide answer: if the default probe used it, a quota
    # would read as ready while startup blocks.
    import shutil

    monkeypatch.setattr(shutil, "disk_usage", lambda _p: (_i(10), _i(5), _i(1)))
    if sys.platform == "win32":
        real = pc._caller_free_bytes(tmp_path)
        assert real is not None and real != 1
        assert pc._disk_space([tmp_path]) == (real, True)
    else:
        monkeypatch.setattr("os.statvfs", lambda _p: type("S", (), {"f_bavail": 1, "f_frsize": 1})())
        assert pc._disk_space([tmp_path]) == (1, True)


def _i(n):
    return n * 1024**3


def test_webview2_versions_accept_preview_channels_and_stale_ones_stay_rejected():
    for good in (
        "120.0.2210.91",
        "1.2.3",
        "131.0.2903.112",
        "120.0.2210.91-beta",
        "131.0.2903.112-dev",
        "131.0.2903.112-canary",
        "131.0.2903.112-BETA",
    ):
        assert pc._valid_webview2_version(good), good
    for bad in (
        "",
        "0.0.0.0",
        "0.0.1.0",
        "garbage",
        "120",
        "120.0",
        "120.x.0.0",
        "1.2.3.4.5",
        None,
        120,
        "120.0.2210.91-",
        "120.0.2210.91--beta",
        "120.0.2210.91-nightly",
        "120.0.2210.91-beta.9",
        "0.0.0.0-beta",
    ):
        assert not pc._valid_webview2_version(bad), bad


WEBVIEW2_RUNTIME_GUID = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
WEBVIEW2_PREVIEW_GUIDS = {
    "beta": "{2CD8A007-E189-409D-A2C8-9AF4EF3C72AA}",
    "dev": "{0D50BFEC-CD6A-4F9A-964C-C7416E3ACB10}",
    "canary": "{65C35B14-6C1D-4122-AC46-7148CC9D6497}",
}
WEBVIEW2_PLACE_LIST = [
    (hive, rf"{root}\Microsoft\EdgeUpdate\Clients\{guid}")
    for guid in [WEBVIEW2_RUNTIME_GUID, *WEBVIEW2_PREVIEW_GUIDS.values()]
    for hive, root in (
        ("HKLM", r"SOFTWARE\WOW6432Node"),
        ("HKLM", r"SOFTWARE"),
        ("HKCU", r"Software"),
    )
]
WEBVIEW2_PLACE_SET = set(WEBVIEW2_PLACE_LIST)


def _webview2_places(guid):
    return [place for place in WEBVIEW2_PLACE_LIST if place[1].endswith(guid)]


def _fake_registry(entries):
    """A fake `pv` registry reader over {(hive, path): value}; it only
    answers for the documented EdgeUpdate Clients keys and the `pv` value."""

    def read(hive, path, name):
        assert name == "pv"
        assert (hive, path) in WEBVIEW2_PLACE_SET, (hive, path)
        return entries.get((hive, path))

    return read


def _webview2_installed_from(entries, runtime_exists=lambda _version: True):
    return pc._webview2_installed(
        lambda: pc._read_webview2_registry(_fake_registry(entries)),
        runtime_exists=runtime_exists,
    )


def test_webview2_registry_places_are_the_documented_ones():
    assert len(pc.WEBVIEW2_PLACES) == 12
    assert [(str(h), str(p)) for h, p in pc.WEBVIEW2_PLACES] == WEBVIEW2_PLACE_LIST
    assert pc.WEBVIEW2_CHANNELS == ("beta", "dev", "canary")


def test_webview2_registry_check_accepts_stable_and_channel_guids_in_every_hive():
    for hive, path in _webview2_places(WEBVIEW2_RUNTIME_GUID):
        assert _webview2_installed_from({(hive, path): "131.0.2903.112"}), (hive, path)
    for channel, guid in WEBVIEW2_PREVIEW_GUIDS.items():
        for value in ("132.0.3000.1", f"132.0.3000.1-{channel}"):
            for hive, path in _webview2_places(guid):
                assert _webview2_installed_from({(hive, path): value}), (channel, hive, value)


def test_webview2_registry_check_accepts_per_user_and_preview_only_installs():
    # Stable runtime installed per-user under HKCU only.
    hkcu = [place for place in _webview2_places(WEBVIEW2_RUNTIME_GUID) if place[0] == "HKCU"][0]
    assert _webview2_installed_from({hkcu: "131.0.2903.112"})
    # Preview-only PC: no stable entry, only Beta, Dev or Canary.
    for channel, guid in WEBVIEW2_PREVIEW_GUIDS.items():
        for hive, path in _webview2_places(guid):
            assert _webview2_installed_from({(hive, path): "132.0.3000.1"}), (channel, hive)
    # Same channel policy as the app: the Rust loader accepts these channels.
    rust = _rust_source()
    match = re.search(r"WEBVIEW2_CHANNELS:\s*\[&str;\s*\d+\]\s*=\s*\[([^\]]*)\]", rust)
    assert match, "WEBVIEW2_CHANNELS not found in preflight.rs"
    assert tuple(re.findall(r'"([a-z]+)"', match.group(1))) == pc.WEBVIEW2_CHANNELS


def test_webview2_registry_check_requires_a_non_empty_runtime_directory(monkeypatch, tmp_path):
    version_dir = tmp_path / "Microsoft" / "EdgeWebView" / "Application" / "131.0.2903.112"
    monkeypatch.setenv("ProgramFiles", str(tmp_path))
    monkeypatch.setenv("ProgramFiles(x86)", str(tmp_path))
    hive, path = _webview2_places(WEBVIEW2_RUNTIME_GUID)[0]
    entries = {(hive, path): "131.0.2903.112"}
    # No registry value: a runtime directory alone never passes.
    assert not _webview2_installed_from({}, runtime_exists=None)
    assert not pc._webview2_installed(lambda: [])
    assert not pc._webview2_installed(lambda: [""])
    # A numeric pv whose runtime directory is missing is not installed.
    assert not _webview2_installed_from(entries, runtime_exists=None)
    # A numeric pv whose runtime directory is empty is not installed either.
    version_dir.mkdir(parents=True)
    assert not _webview2_installed_from(entries, runtime_exists=None)
    # The runtime directory must have at least one entry.
    (version_dir / "msedgewebview2.exe").write_text("", encoding="utf-8")
    assert _webview2_installed_from(entries, runtime_exists=None)


def test_webview2_runtime_directory_uses_numeric_version_and_either_program_files_root(monkeypatch, tmp_path):
    x86 = tmp_path / "x86"
    native = tmp_path / "native"
    monkeypatch.setenv("ProgramFiles(x86)", str(x86))
    monkeypatch.setenv("ProgramFiles", str(native))
    hive, path = _webview2_places(WEBVIEW2_PREVIEW_GUIDS["beta"])[0]
    entries = {(hive, path): "132.0.3000.1-beta"}
    # A preview-channel pv is registered under its numeric version, and the
    # runtime may live under either documented Program Files root in the
    # Edge Beta channel folder.
    numeric_dir = native / "Microsoft" / "Edge Beta" / "Application" / "132.0.3000.1"
    numeric_dir.mkdir(parents=True)
    (numeric_dir / "msedgewebview2.exe").write_text("", encoding="utf-8")
    assert _webview2_installed_from(entries, runtime_exists=None)
    # The channel suffix is not part of the runtime folder name.
    channel_dir = x86 / "Microsoft" / "Edge Beta" / "Application" / "132.0.3000.1-beta"
    channel_dir.mkdir(parents=True)
    (channel_dir / "msedgewebview2.exe").write_text("", encoding="utf-8")
    x86_root = x86 / "Microsoft" / "Edge Beta" / "Application"
    assert not pc._webview2_runtime_exists("132.0.3000.1-beta", [x86_root])


def test_webview2_runtime_roots_match_the_registry_hive_and_channel(monkeypatch, tmp_path):
    local = tmp_path / "local"
    x86 = tmp_path / "x86"
    native = tmp_path / "native"
    monkeypatch.setenv("LOCALAPPDATA", str(local))
    monkeypatch.setenv("ProgramFiles(x86)", str(x86))
    monkeypatch.setenv("ProgramFiles", str(native))

    def place(guid, hive):
        return next((hive_name, path) for hive_name, path in _webview2_places(guid) if hive_name == hive)

    def install(root, folder, version):
        version_dir = root / "Microsoft" / folder / "Application" / version
        version_dir.mkdir(parents=True)
        (version_dir / "msedgewebview2.exe").write_text("", encoding="utf-8")

    # Per-user stable WebView2 under HKCU keeps its files in LOCALAPPDATA.
    hkcu_stable = place(WEBVIEW2_RUNTIME_GUID, "HKCU")
    install(local, "EdgeWebView", "131.0.2903.112")
    assert _webview2_installed_from({hkcu_stable: "131.0.2903.112"}, runtime_exists=None)

    # Canary always lives under LOCALAPPDATA in the Edge SxS folder.
    hkcu_canary = place(WEBVIEW2_PREVIEW_GUIDS["canary"], "HKCU")
    install(local, "Edge SxS", "132.0.3000.1")
    assert _webview2_installed_from({hkcu_canary: "132.0.3000.1"}, runtime_exists=None)

    # Beta under Program Files (x86) lives in the Edge Beta folder, not EdgeWebView.
    hklm_beta = place(WEBVIEW2_PREVIEW_GUIDS["beta"], "HKLM")
    install(x86, "EdgeWebView", "132.0.3000.1")
    assert not _webview2_installed_from({hklm_beta: "132.0.3000.1"}, runtime_exists=None)
    install(x86, "Edge Beta", "132.0.3000.1")
    assert _webview2_installed_from({hklm_beta: "132.0.3000.1"}, runtime_exists=None)

    # Per-user Dev under HKCU also lives in LOCALAPPDATA, in Edge Dev.
    hkcu_dev = place(WEBVIEW2_PREVIEW_GUIDS["dev"], "HKCU")
    install(local, "Edge Dev", "132.0.3000.1")
    assert _webview2_installed_from({hkcu_dev: "132.0.3000.1"}, runtime_exists=None)


def test_webview2_stale_pv_with_no_runtime_folder_anywhere_is_missing(monkeypatch, tmp_path):
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path / "local"))
    monkeypatch.setenv("ProgramFiles(x86)", str(tmp_path / "x86"))
    monkeypatch.setenv("ProgramFiles", str(tmp_path / "native"))
    for guid in (WEBVIEW2_RUNTIME_GUID, *WEBVIEW2_PREVIEW_GUIDS.values()):
        for hive, path in _webview2_places(guid):
            entries = {(hive, path): "131.0.2903.112"}
            assert not _webview2_installed_from(entries, runtime_exists=None), (guid, hive, path)


def test_webview2_registry_check_rejects_zero_empty_junk_and_missing():
    for bad in ("0.0.0.0", "0.0.0.0-beta", "", "   ", "junk", "120.0", "120.0.2210.91-nightly", None):
        for hive, path in _webview2_places(WEBVIEW2_RUNTIME_GUID):
            entries = {} if bad is None else {(hive, path): bad}
            assert not _webview2_installed_from(entries), (hive, bad)
        for guid in WEBVIEW2_PREVIEW_GUIDS.values():
            hive, path = _webview2_places(guid)[0]
            entries = {} if bad is None else {(hive, path): bad}
            assert not _webview2_installed_from(entries), (guid, bad)
    assert not _webview2_installed_from({})


def test_preflight_check_ready_blocked_and_not_applicable():
    ready = doctor_report.preflight_check(_fake_probes())
    assert ready == {
        "ok": True,
        "required": True,
        "status": "ready",
        "detail": "This PC meets Heffy's requirements.",
        "fix": None,
    }
    blocked = doctor_report.preflight_check(_fake_probes(s_mode=lambda: True))
    assert not blocked["ok"] and blocked["status"] == "blocked"
    assert "s_mode" in blocked["detail"] and blocked["fix"] == pc.message("s_mode")[1]
    other = doctor_report.preflight_check(_fake_probes(platform="linux"))
    assert other["ok"] and other["status"] == "not_applicable" and not other["required"]
    assert other["fix"] is None


def _healthy_answer():
    return {
        "value": {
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
    }


def _fake_brain(monkeypatch):
    from heffy import home

    monkeypatch.setattr(home, "require_normal_user", lambda: None)
    monkeypatch.setattr(doctor_report, "ask_brain", lambda _port: _healthy_answer())
    monkeypatch.setattr(
        doctor_report,
        "ask_model_check",
        lambda _port: {
            "value": {
                "spec": "openrouter:google/gemini-3.1-flash-lite",
                "checked": True,
                "ok": True,
                "problem": None,
                "listed": True,
                "at": time.time(),
            }
        },
    )
    monkeypatch.setattr(doctor_report, "_port_open", lambda _port: False)
    monkeypatch.setattr(doctor_report, "_windows_microphone", lambda: "allowed")
    monkeypatch.setattr(doctor_report, "_perm_checks", lambda: [], raising=False)
    monkeypatch.setattr(cli, "_perm_checks", lambda: [])


def test_installed_cli_json_report_carries_compatibility_and_never_leaks_secrets(monkeypatch, capsys):
    sentinel = "sentinel-secret-value-9f3a7c"
    monkeypatch.setenv("HEFFY_PREFLIGHT_TEST_SECRET", sentinel)
    monkeypatch.setenv("HEFFY_OWNER_TOKEN", sentinel)
    _fake_brain(monkeypatch)
    monkeypatch.setattr(pc, "live_probes", lambda: _fake_probes(s_mode=lambda: True))
    assert cli.main(["doctor", "--json", "--port", "8799"]) == 1
    text = capsys.readouterr().out
    assert sentinel not in text
    report = json.loads(text)
    check = report["checks"]["compatibility"]
    assert not check["ok"] and check["status"] == "blocked"
    assert "s_mode" in check["detail"] and check["fix"] == pc.message("s_mode")[1]
    assert check["fix"] in report["fixes"] and report["ok"] is False

    monkeypatch.setattr(pc, "live_probes", lambda: _fake_probes())
    assert cli.main(["doctor", "--json", "--port", "8799"]) == 0
    text = capsys.readouterr().out
    assert sentinel not in text
    report = json.loads(text)
    assert report["ok"] is True
    assert report["checks"]["compatibility"]["status"] == "ready"
    assert report["checks"]["compatibility"]["fix"] is None


def test_diagnostics_contain_no_file_contents_or_secrets():
    # The diagnosis is built only from the fixed code table: a fake
    # environment with paths and key-like values cannot leak into it.
    for change, _code in CASES:
        facts = replace(pc.Facts(), **change)
        text = "\n".join(pc.doctor_lines(facts=facts))
        key_like = "s" + "k-"
        assert "C:\\" not in text and "Users\\" not in text and key_like not in text
        assert "token" not in text.lower() and "password" not in text.lower()


def test_access_denied_during_path_lookups_is_no_permission_and_the_doctor_answers(monkeypatch, tmp_path):
    """A Windows access-denied error inside a path query must never abort
    `doctor --json` before it printed anything (Sol review round 2); a denied
    required data folder is the no_permission reason."""
    roaming = tmp_path / "roaming"
    roaming.mkdir()
    monkeypatch.setenv("APPDATA", str(roaming))
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path / "local"))

    def denied(self, *args, **kwargs):
        raise PermissionError(5, "Access is denied")

    monkeypatch.setattr(Path, "exists", denied)
    monkeypatch.setattr(Path, "is_dir", lambda self, *args, **kwargs: False)
    # The WebView2 runtime is here and readable; only the required data
    # folders are denied, so the reason must be no_permission.
    # A Windows brain runs this check on every platform; keep the live probes
    # for the denied path lookups, but fix the Windows-only facts.
    probes = replace(
        pc.live_probes(),
        platform="win32",
        windows_version=lambda: (10, 22_631),
        machine=lambda: "AMD64",
        webview2=lambda: True,
    )
    facts = pc.inspect(probes)
    assert facts is not None and pc.blocker(facts) == "no_permission"
    check = doctor_report.preflight_check(probes)
    assert check["ok"] is False and check["status"] == "blocked"
    assert check["detail"].startswith("no_permission:")
    assert check["fix"] == pc.message("no_permission")[1]


def test_denied_target_folder_is_no_permission_even_with_a_writable_ancestor(monkeypatch, tmp_path):
    """When the data folder exists but its lookup is denied, the writable
    parent must not mask it and make the doctor report ready."""
    folder = tmp_path / "Heffy"
    folder.mkdir()
    monkeypatch.setenv("APPDATA", str(tmp_path))
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    original_exists = Path.exists

    def exists(self, *args, **kwargs):
        if self == folder:
            raise PermissionError(5, "Access is denied")
        return original_exists(self, *args, **kwargs)

    monkeypatch.setattr(Path, "exists", exists)
    assert not pc._writable_folder(folder, probe=lambda _p, _r=None: True)
    probes = replace(
        pc.live_probes(),
        platform="win32",
        windows_version=lambda: (10, 22_631),
        machine=lambda: "AMD64",
        webview2=lambda: True,
    )
    facts = pc.inspect(probes)
    assert facts is not None and not facts.can_write_data_dir and not facts.can_write_local_dir
    assert pc.blocker(facts) == "no_permission"
    check = doctor_report.preflight_check(probes)
    assert check["ok"] is False and check["status"] == "blocked"
    assert check["detail"].startswith("no_permission:")


def test_denied_ancestor_lookup_fails_instead_of_using_a_writable_grandparent(monkeypatch, tmp_path):
    locked = tmp_path / "locked"
    locked.mkdir()
    target = locked / "Heffy"
    original_exists = Path.exists

    def exists(self, *args, **kwargs):
        if self == locked:
            raise PermissionError(5, "Access is denied")
        return original_exists(self, *args, **kwargs)

    monkeypatch.setattr(Path, "exists", exists)
    seen: list[tuple[Path, int | None]] = []
    writable = pc._writable_folder(target, probe=lambda p, r: seen.append((p, r)) or True)
    assert not writable
    assert seen == [], "the denied ancestor must fail the check instead of probing a higher writable folder"
    assert pc.blocker(replace(pc.Facts(), can_write_data_dir=writable)) == "no_permission"


def test_the_minimum_build_covers_the_version_gated_apis_the_app_imports():
    """The minimum is derived from the shipped binary: on an older Windows
    build the exe does not even load (SetProcessDpiAwarenessContext needs
    Windows 10 1703), so the doctor's minimum must match the app's copy
    exactly (Sol review round 2)."""
    win_rs = (ROOT / "clients/windows-app/src/ui/win.rs").read_text(encoding="utf-8")
    platform_rs = (ROOT / "clients/windows-app/src/controller/platform.rs").read_text(encoding="utf-8")
    gated = {
        "GetDpiForWindow": 14_393,
        "GetSystemMetricsForDpi": 14_393,
        "AdjustWindowRectExForDpi": 14_393,
        "GetDpiForMonitor": 14_393,
        "SetProcessDpiAwarenessContext": 15_063,
    }
    for api, build in gated.items():
        assert api in win_rs or api in platform_rs, f"{api} is no longer imported; update the table"
        assert pc.MIN_WINDOWS_BUILD >= build, f"MIN_WINDOWS_BUILD does not cover {api}"
    assert re.search(r"MIN_WINDOWS_BUILD: u32 = 15_063", _rust_source()), "the two minimums drifted apart"
