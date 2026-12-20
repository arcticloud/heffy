"""Checks for the Windows Sandbox end-to-end scripts (task 026-B6-sandbox-e2e).

The sandbox itself cannot run here, so these tests cover what can be checked
without it: the .wsb maps the right folder and runs the script, the PowerShell
script parses and prints its plan with -DryRun without touching anything, and
the fake model server answers both protocols with the scripted plan.
"""

from __future__ import annotations

import importlib.util
import json
import os
import shutil
import subprocess
import sys
import threading
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
SANDBOX = ROOT / "sandbox"
WSB = SANDBOX / "heffy-e2e.wsb"
PS1 = SANDBOX / "run-e2e.ps1"
FAKE = SANDBOX / "fake_anthropic.py"
README = SANDBOX / "README.md"

FAKE_KEY = "sk-test-e2e-123"


def _powershells() -> list[str]:
    """Every PowerShell here: the sandbox uses Windows PowerShell 5.1."""
    names = ("powershell", "pwsh") if sys.platform == "win32" else ("pwsh",)
    found = []
    for name in names:
        exe = shutil.which(name)
        if exe and exe not in found:
            found.append(exe)
    return found


def _ps_command(exe: str, *args: str) -> list[str]:
    cmd = [exe, "-NoProfile"]
    if sys.platform == "win32":
        cmd += ["-ExecutionPolicy", "Bypass"]
    return cmd + list(args)


def _load_fake():
    spec = importlib.util.spec_from_file_location("fake_anthropic_under_test", FAKE)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _post(url: str, payload: dict, headers: dict | None = None) -> tuple[int, bytes, dict]:
    data = json.dumps(payload).encode("utf-8")
    request = urllib.request.Request(url, data=data, method="POST")
    request.add_header("Content-Type", "application/json")
    for key, value in (headers or {}).items():
        request.add_header(key, value)
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            return response.status, response.read(), dict(response.headers)
    except urllib.error.HTTPError as exc:
        return exc.code, exc.read(), dict(exc.headers)


def _get(url: str) -> dict:
    with urllib.request.urlopen(url, timeout=10) as response:
        return json.loads(response.read().decode("utf-8"))


def _sse(raw: bytes) -> list:
    events = []
    for block in raw.decode("utf-8").split("\n\n"):
        data = [line[5:].strip() for line in block.splitlines() if line.startswith("data:")]
        if not data:
            continue
        text = "\n".join(data)
        if text.strip() == "[DONE]":
            events.append("[DONE]")
        else:
            events.append(json.loads(text))
    return events


@pytest.fixture()
def fake_server(tmp_path):
    module = _load_fake()
    log_file = tmp_path / "requests.jsonl"
    server = module.make_server(port=0, log_file=log_file, expect_key=FAKE_KEY)
    thread = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True)
    thread.start()
    port = server.server_address[1]
    try:
        yield module, f"http://127.0.0.1:{port}", log_file
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)


# ------------------------------------------------------------------ files


def test_sandbox_files_exist_and_are_ascii():
    for path in (WSB, PS1, FAKE, README):
        assert path.is_file(), path
    # The script and the fake server run in an English sandbox console.
    PS1.read_text(encoding="ascii")
    FAKE.read_text(encoding="ascii")


def test_wsb_maps_the_build_folder_and_runs_the_script():
    root = ET.fromstring(WSB.read_text(encoding="utf-8"))
    folders = root.findall("./MappedFolders/MappedFolder")
    assert len(folders) == 1
    folder = folders[0]
    assert folder.findtext("HostFolder") == r"E:\ft-build\026-B6-sandbox-e2e\sbx"
    assert folder.findtext("SandboxFolder") == r"C:\sbx"
    assert folder.findtext("ReadOnly") == "false"
    # The fake server listens on 127.0.0.1 inside the sandbox only.
    assert root.findtext("Networking") == "Disable"
    assert root.findtext("vGPU") == "Disable"
    command = root.findtext("./LogonCommand/Command") or ""
    assert "run-e2e.ps1" in command
    assert "C:\\sbx\\run-e2e.ps1" in command
    assert "powershell" in command.lower()
    assert "Bypass" in command


def test_ps1_has_the_checks_the_task_asks_for():
    text = PS1.read_text(encoding="ascii")
    for marker in (
        "msiexec.exe",
        "/qn",
        "fake_anthropic.py",
        "open Notepad and write hello",
        "Let the model see Heffy",
        "--voice-file",
        "see_heffy",
        "SETTINGS_SAFETY",
        "CredWriteW",
        "ProtectedData]::Protect",
        "notepad",
        "hello",
        "result.json",
        "CopyFromScreen",
        "UI Automation",
        "zero_questions",
        "zero_extra_clicks",
    ):
        assert marker in text, marker


# ------------------------------------------------------------------ PowerShell


def test_ps1_parses_in_powershell(tmp_path):
    powershells = _powershells()
    if not powershells:
        pytest.skip("PowerShell is not installed")
    checker = (
        "$t = $null; $e = $null; "
        "[void][System.Management.Automation.Language.Parser]::ParseFile($env:PS_SCRIPT, [ref]$t, [ref]$e); "
        "if ($e.Count -gt 0) { $e | ForEach-Object { Write-Output ($_.Extent.StartLineNumber.ToString() + ': ' + $_.Message) }; exit 1 }"
    )
    env = dict(os.environ, PS_SCRIPT=str(PS1))
    for exe in powershells:
        result = subprocess.run(_ps_command(exe, "-Command", checker), capture_output=True, text=True, timeout=60, env=env)
        assert result.returncode == 0, exe + ": " + result.stdout + result.stderr


def test_ps1_dry_run_prints_the_plan_and_changes_nothing(tmp_path):
    powershells = _powershells()
    if not powershells:
        pytest.skip("PowerShell is not installed")
    before = sorted(p.name for p in SANDBOX.iterdir())
    for exe in powershells:
        result = subprocess.run(
            _ps_command(exe, "-File", str(PS1), "-DryRun"), capture_output=True, text=True, timeout=60, cwd=str(tmp_path)
        )
        assert result.returncode == 0, exe + ": " + result.stdout + result.stderr
        out = result.stdout
        assert "DRY RUN" in out
        for fragment in (
            "PLAN 02",
            "msiexec",
            "fake_anthropic",
            "open Notepad and write hello",
            "Let the model see Heffy",
            "result.json",
        ):
            assert fragment in out, exe + ": " + fragment
        assert not (tmp_path / "result.json").exists()
    assert sorted(p.name for p in SANDBOX.iterdir()) == before


# ------------------------------------------------------------------ fake server


def test_fake_server_plan_matches_the_task():
    module = _load_fake()
    script = module.SCRIPT
    assert script[0] == 'open "Notepad"\n'
    assert script[1] == 'type "hello"\n'
    assert script[2].startswith('done "') and script[2].endswith('"\n')
    assert module.reply_for([]) == script[0]
    assert module.reply_for([{"role": "user"}, {"role": "assistant"}]) == script[1]
    assert module.reply_for([{"role": "assistant"}, {"role": "user"}, {"role": "assistant"}]) == script[2]
    assert module.assistant_turns([{"role": "system"}, {"role": "user"}]) == 0


def test_fake_server_speaks_anthropic_messages_sse(fake_server):
    _module, base, log_file = fake_server
    url = f"{base}/v1/messages"
    headers = {"x-api-key": FAKE_KEY, "anthropic-version": "2023-06-01"}
    model = "claude-haiku-5-5"
    expected = ['open "Notepad"\n', 'type "hello"\n', 'done "I opened Notepad and typed hello."\n']
    history: list[dict] = [{"role": "user", "content": [{"type": "text", "text": "open Notepad and write hello"}]}]
    for want in expected:
        status, raw, resp_headers = _post(url, {"model": model, "max_tokens": 200, "stream": True, "messages": history}, headers)
        assert status == 200
        assert "text/event-stream" in resp_headers.get("Content-Type", "")
        events = _sse(raw)
        kinds = [ev["type"] for ev in events if isinstance(ev, dict)]
        assert kinds[0] == "message_start"
        assert "content_block_delta" in kinds
        assert kinds[-1] == "message_stop"
        text = "".join(
            ev["delta"]["text"]
            for ev in events
            if isinstance(ev, dict) and ev.get("type") == "content_block_delta" and ev["delta"]["type"] == "text_delta"
        )
        assert text == want
        history.append({"role": "assistant", "content": [{"type": "text", "text": want}]})
        history.append({"role": "user", "content": [{"type": "text", "text": "screen frame"}]})
    health = _get(f"{base}/health")
    assert health["ok"] is True
    assert health["requests"] == 3
    lines = [json.loads(line) for line in log_file.read_text(encoding="utf-8").splitlines() if line.strip()]
    assert [entry["turns"] for entry in lines] == [0, 1, 2]
    assert all(entry["protocol"] == "anthropic" and entry["key_ok"] and entry["auth"] == "x-api-key" for entry in lines)


def test_fake_server_speaks_openai_chat_completions(fake_server):
    _module, base, _log_file = fake_server
    url = f"{base}/v1/chat/completions"
    headers = {"Authorization": f"Bearer {FAKE_KEY}"}
    model = "claude-haiku-5-5"
    expected = ['open "Notepad"\n', 'type "hello"\n', 'done "I opened Notepad and typed hello."\n']
    history: list[dict] = [{"role": "system", "content": "planner prompt"}, {"role": "user", "content": "open Notepad and write hello"}]
    for want in expected:
        status, raw, _ = _post(url, {"model": model, "stream": True, "messages": history}, headers)
        assert status == 200
        events = _sse(raw)
        assert events[-1] == "[DONE]"
        text = ""
        finish = None
        for ev in events[:-1]:
            if ev.get("choices"):
                choice = ev["choices"][0]
                text += (choice.get("delta") or {}).get("content") or ""
                finish = choice.get("finish_reason") or finish
        assert text == want
        assert finish == "stop"
        assert any(ev.get("usage") for ev in events[:-1])
        history.append({"role": "assistant", "content": want})
        history.append({"role": "user", "content": "next screenshot"})
    # Non-streaming JSON answer too.
    status, raw, _ = _post(url, {"model": model, "stream": False, "messages": [{"role": "user", "content": "hi"}]}, headers)
    assert status == 200
    body = json.loads(raw.decode("utf-8"))
    assert body["choices"][0]["message"]["content"] == expected[0]


def test_fake_server_refuses_a_missing_or_wrong_key(fake_server):
    _module, base, _log_file = fake_server
    payload = {"model": "claude-haiku-5-5", "stream": True, "messages": [{"role": "user", "content": "x"}]}
    status, raw, _ = _post(f"{base}/v1/messages", payload, {})
    assert status == 401
    assert b"error" in raw
    status, _raw, _ = _post(f"{base}/v1/messages", payload, {"x-api-key": "wrong"})
    assert status == 401
    status, _raw, _ = _post(f"{base}/v1/chat/completions", payload, {"Authorization": "Bearer wrong"})
    assert status == 401
    status, _raw, _ = _post(f"{base}/v1/chat/completions", payload, {"Authorization": f"Bearer {FAKE_KEY}"})
    assert status == 200
    status, raw, _ = _post(f"{base}/v1/messages", {"model": "m", "messages": []}, {"x-api-key": FAKE_KEY})
    assert status == 200
    assert b"message_stop" in raw
