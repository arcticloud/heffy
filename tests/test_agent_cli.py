"""The exact brain commands `heffy-cli mcp` and `heffy-cli doctor --json` run
(clients/windows/src/agent.rs: python -I -B -m heffy.cli ...), started as
real processes with a home folder of their own: an MCP handshake over stdio,
and the doctor's JSON when no brain is running."""

from __future__ import annotations

import asyncio
import json
import os
import socket
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

BRAIN = [sys.executable, "-I", "-B", "-m", "heffy.cli"]

# Only harmless OS/system keys survive into subprocesses: no owner provider
# keys, proxy credentials or HEFFY_* values.
_SYSTEM_ENV_KEYS = (
    "PATH",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "OS",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "PROCESSOR_IDENTIFIER",
    "PROCESSOR_LEVEL",
    "PROCESSOR_REVISION",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMDATA",
    "COMMONPROGRAMFILES",
    "COMMONPROGRAMFILES(X86)",
    "LANG",
    "LC_ALL",
)


def private_env(tmp_path):
    home = tmp_path / "home"
    local = tmp_path / "local"
    app_data = tmp_path / "appdata"
    temp = tmp_path / "temp"
    for folder in (home, local, app_data, temp):
        folder.mkdir(parents=True, exist_ok=True)
    env = {key: os.environ[key] for key in _SYSTEM_ENV_KEYS if key in os.environ}
    env.update(
        HOME=str(home),
        USERPROFILE=str(home),
        APPDATA=str(app_data),
        LOCALAPPDATA=str(local),
        XDG_DATA_HOME=str(tmp_path / "xdg-data"),
        XDG_CONFIG_HOME=str(tmp_path / "xdg-config"),
        TEMP=str(temp),
        TMP=str(temp),
        HEFFY_KEYCHAIN_SERVICE=f"dev.heffy.test-cli-{uuid.uuid4().hex}",
        PYTHONUTF8="1",
    )
    return env


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def test_heffy_cli_mcp_speaks_mcp_over_stdio():
    async def run(home):
        params = StdioServerParameters(
            command=BRAIN[0], args=[*BRAIN[1:], "mcp", "--require-app"], env=private_env(home)
        )
        async with stdio_client(params) as (read, write), ClientSession(read, write) as c:
            init = await asyncio.wait_for(c.initialize(), 60)
            assert init.serverInfo.name == "heffy"
            names = {t.name for t in (await c.list_tools()).tools}
            # No app running in this home folder: nothing is captured, the tool says why.
            observed = await c.call_tool("heffy_observe", {})
            assert observed.isError and "Heffy is not running" in observed.content[0].text
        assert names == {
            "heffy_observe",
            "heffy_run_task",
            "heffy_task_status",
            "heffy_tasks",
            "heffy_act",
            "heffy_point",
            "heffy_decide",
            "heffy_stop",
            "heffy_set_mode",
        }

    # The Unix control socket path must fit the short AF_UNIX limit on POSIX.
    with tempfile.TemporaryDirectory(prefix="heffy-mcp-") as short:
        asyncio.run(run(Path(short)))


def run_cli(args, env, tmp_path=None):
    """Run the real CLI in a plain subprocess (never an elevated launcher)."""
    return subprocess.run(
        [*BRAIN, *args],
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=120,
    )


def test_heffy_cli_diagnostics_export_without_a_brain(tmp_path):
    out = tmp_path / "bundle.zip"
    env = private_env(tmp_path)
    result = run_cli(["diagnostics", "export", "--out", str(out)], env, tmp_path)
    assert result.returncode == 0, result.stderr
    assert result.stdout.strip() == str(out)
    assert out.is_file()


def test_private_env_drops_inherited_provider_and_proxy_secrets(tmp_path, monkeypatch):
    monkeypatch.setenv("OPENAI_API_KEY", "owner-openai-secret")
    monkeypatch.setenv("HTTPS_PROXY", "http://owner:owner-proxy-secret@127.0.0.1:3128")
    monkeypatch.setenv("HEFFY_OWNER_TOKEN", "owner-token")
    env = private_env(tmp_path)
    assert "OPENAI_API_KEY" not in env
    assert "HTTPS_PROXY" not in env
    assert "HEFFY_OWNER_TOKEN" not in env
    assert env["HOME"] == str(tmp_path / "home")
    isolated = {
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "TEMP",
        "TMP",
        "HEFFY_KEYCHAIN_SERVICE",
        "PYTHONUTF8",
    }
    assert set(env) <= set(_SYSTEM_ENV_KEYS) | isolated
    assert isolated <= set(env)


def test_heffy_cli_doctor_json_without_a_brain(tmp_path):
    port = free_port()
    out = run_cli(["doctor", "--json", "--port", str(port)], private_env(tmp_path), tmp_path)
    assert out.returncode == 1, out.stderr
    report = json.loads(out.stdout)
    assert report["schema"] == 1 and report["ok"] is False
    assert report["checks"]["brain"]["status"] == "not_running"
    assert f"127.0.0.1:{port}" in report["checks"]["brain"]["detail"]
    assert report["fixes"][0].startswith("Start Heffy from the Start menu")
