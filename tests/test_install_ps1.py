"""scripts/install.ps1, offline: a fake GitHub release served on 127.0.0.1
and a stand-in for the Windows Installer, so nothing is installed.

The harness loads the script's functions (everything but its last line,
`Install-Heffy`), replaces Invoke-HeffyMsi with a recorder and Start-Process
with a tripwire, and runs Install-Heffy against the fake release. It runs in
every PowerShell found here: Windows PowerShell 5.1 (what `irm | iex` gets on
a fresh Windows) and PowerShell 7.

The recorder tries what another program could do while Windows Installer
runs: write, delete or rename the checked installer, rename its folder, and
read who may open that folder. The fake release can answer with redirects,
as GitHub does, to check that each hop stays on GitHub (Sol review 2, 3).
"""

from __future__ import annotations

import hashlib
import http.server
import json
import os
import re
import shutil
import subprocess
import sys
import threading
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "install.ps1"
ASSET = "Heffy-windows-x64.msi"

SHELLS = [s for s in (shutil.which("powershell"), shutil.which("pwsh")) if s]
pytestmark = pytest.mark.skipif(not SHELLS, reason="no PowerShell here")
windows = pytest.mark.skipif(sys.platform != "win32", reason="needs Windows, Windows Installer, ACLs or junctions")

JUNCTION_CS = r"""
using System;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

// What another program of the same user could do: turn a folder in place into
// a junction (FSCTL_SET_REPARSE_POINT), with no rename and no delete. It asks
// only for FILE_WRITE_ATTRIBUTES, which Windows lets past every sharing rule.
public static class TestJunction
{
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafeFileHandle CreateFileW(string n, uint a, uint s, IntPtr sec, uint d, uint f, IntPtr t);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool DeviceIoControl(SafeFileHandle h, uint code, byte[] inb, int inlen, IntPtr outb, int outlen, out int ret, IntPtr ov);

    // 0 when it worked, else the Windows error that stopped it.
    public static int Convert(string dir, string target)
    {
        SafeFileHandle h = CreateFileW(dir, 0x00000100, 7, IntPtr.Zero, 3, 0x02200000, IntPtr.Zero);
        if (h.IsInvalid) return Marshal.GetLastWin32Error();
        using (h)
        {
            byte[] s = Encoding.Unicode.GetBytes("\\??\\" + target);
            byte[] p = Encoding.Unicode.GetBytes(target);
            int path = s.Length + 2 + p.Length + 2;
            byte[] b = new byte[16 + path];
            BitConverter.GetBytes(0xA0000003u).CopyTo(b, 0);
            BitConverter.GetBytes((ushort)(8 + path)).CopyTo(b, 4);
            BitConverter.GetBytes((ushort)s.Length).CopyTo(b, 10);
            BitConverter.GetBytes((ushort)(s.Length + 2)).CopyTo(b, 12);
            BitConverter.GetBytes((ushort)p.Length).CopyTo(b, 14);
            s.CopyTo(b, 16);
            p.CopyTo(b, 16 + s.Length + 2);
            int ret;
            return DeviceIoControl(h, 0x000900A4, b, b.Length, IntPtr.Zero, 0, out ret, IntPtr.Zero) ? 0 : Marshal.GetLastWin32Error();
        }
    }
}
"""

HARNESS = r"""
param([string] $Script, [string] $Base, [string] $Log, [int] $MsiExit, [switch] $RealElevation)
$ErrorActionPreference = 'Stop'
$lines = [IO.File]::ReadAllText($Script).TrimEnd() -split "`r?`n"
if ($lines[-1] -ne 'Install-Heffy') { throw 'install.ps1 must end with Install-Heffy' }
. ([scriptblock]::Create(($lines[0..($lines.Count - 2)] -join "`n")))
function Start-Process { throw 'the test must never start a real program' }
# The tests model a person who is not an administrator, unless one says otherwise.
if (-not $RealElevation) { function Test-HeffyElevated { $false } }
$systemTemp = Join-Path $env:SystemRoot 'Temp'
Add-Type -TypeDefinition @'
@@JUNCTION@@
'@
$script:calls = @()
$script:early = $null
$realSave = ${function:Save-HeffyInstaller}
function Save-HeffyInstaller {
    # What another program could do while the download folder is still empty,
    # before the installer is written: rename or delete it (to put a link in
    # its place), or rename the folder it sits in.
    $stage = [IO.Path]::GetDirectoryName($args[3])
    $parent = [IO.Path]::GetDirectoryName($stage)
    $e = @{ stageRenamable = $true; stageDeletable = $true; parentRenamable = $true; junction = [TestJunction]::Convert($stage, $parent) }
    try { [IO.Directory]::Move($stage, "$stage-swap"); [IO.Directory]::Move("$stage-swap", $stage) } catch { $e.stageRenamable = $false }
    try { [IO.Directory]::Delete($stage) } catch { $e.stageDeletable = $false }
    if ($parent.TrimEnd('\') -ieq $systemTemp.TrimEnd('\')) { $e.parentRenamable = $false } else {
        try { [IO.Directory]::Move($parent, "$parent-swap"); [IO.Directory]::Move("$parent-swap", $parent) } catch { $e.parentRenamable = $false }
    }
    $script:early = $e
    & $realSave @args
}
function Invoke-HeffyMsi {
    param([string] $Msi)
    $stage = [IO.Path]::GetDirectoryName($Msi)
    $writable = $true
    try { $f = [IO.File]::Open($Msi, 'Open', 'Write', 'ReadWrite'); $f.Dispose() } catch { $writable = $false }
    $deletable = $true
    try { [IO.File]::Delete($Msi) } catch { $deletable = $false }
    $renamable = $true
    try { [IO.File]::Move($Msi, "$Msi.swap"); [IO.File]::Move("$Msi.swap", $Msi) } catch { $renamable = $false }
    $folderRenamable = $true
    try { [IO.Directory]::Move($stage, "$stage-swap"); [IO.Directory]::Move("$stage-swap", $stage) } catch { $folderRenamable = $false }
    $parentRenamable = $true
    $parent = [IO.Path]::GetDirectoryName($stage)
    $junction = [TestJunction]::Convert($stage, $parent)
    if ($parent.TrimEnd('\') -ieq $systemTemp.TrimEnd('\')) { $parentRenamable = $false } else {
        try { [IO.Directory]::Move($parent, "$parent-swap"); [IO.Directory]::Move("$parent-swap", $parent) } catch { $parentRenamable = $false }
    }
    $ext = 'System.IO.FileSystemAclExtensions' -as [type]
    if ($ext) { $acl = $ext::GetAccessControl([IO.DirectoryInfo]::new($stage)) } else { $acl = [IO.Directory]::GetAccessControl($stage) }
    $sids = @($acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]) | ForEach-Object { $_.IdentityReference.Value } | Sort-Object -Unique)
    $files = @([IO.Directory]::GetFiles($stage) | ForEach-Object { [IO.Path]::GetFileName($_) })
    $sha = [Security.Cryptography.SHA256]::Create()
    $f = [IO.File]::Open($Msi, 'Open', 'Read', 'ReadWrite')
    try { $hex = -join ($sha.ComputeHash($f) | ForEach-Object { $_.ToString('x2') }) } finally { $f.Dispose() }
    $script:calls += @{
        msi = $Msi; sha = $hex; writable = $writable; deletable = $deletable; renamable = $renamable
        folderRenamable = $folderRenamable; parentRenamable = $parentRenamable; junction = $junction; protected = $acl.AreAccessRulesProtected; sids = $sids; files = $files
        me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    }
    return $MsiExit
}
$result = @{ error = $null; output = '' }
try {
    $result.output = (Install-Heffy -BaseUrl $Base 6>&1 | Out-String)
} catch {
    $result.error = $_.Exception.Message
}
$result.calls = @($script:calls)
$result.early = $script:early
[IO.File]::WriteAllText($Log, ($result | ConvertTo-Json -Depth 4), [Text.UTF8Encoding]::new($false))
"""


class Release:
    """A fake GitHub release on 127.0.0.1: files in `folder`, and paths in
    `redirects` answered with 302 to their target. `seen` lists every path
    asked for."""

    def __init__(self, folder: Path):
        self.folder = folder
        self.redirects: dict[str, str] = {}
        self.seen: list[str] = []
        release = self

        class Handler(http.server.SimpleHTTPRequestHandler):
            def __init__(self, *args, **kwargs):
                super().__init__(*args, directory=str(folder), **kwargs)

            def log_message(self, *args):
                pass

            def do_GET(self):
                release.seen.append(self.path)
                target = release.redirects.get(self.path)
                if target is None:
                    return super().do_GET()
                self.send_response(302)
                self.send_header("Location", target)
                self.send_header("Content-Length", "0")
                self.end_headers()

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self.server.server_address[1]
        self.base = f"http://127.0.0.1:{self.port}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()


@pytest.fixture
def release(tmp_path):
    """The fake release the installer downloads from; stopped after the test."""
    folder = tmp_path / "release"
    folder.mkdir()
    r = Release(folder)
    yield r
    r.close()


@pytest.fixture
def elsewhere(tmp_path):
    """Another server, on another port, that a redirect must never reach."""
    folder = tmp_path / "elsewhere"
    folder.mkdir()
    r = Release(folder)
    yield r
    r.close()


def publish(folder: Path, msi: bytes, sums: str | None = None) -> str:
    (folder / ASSET).write_bytes(msi)
    digest = hashlib.sha256(msi).hexdigest()
    if sums is None:
        sums = f"{'0' * 64}  Heffy-other.msi\n{digest}  {ASSET}\n"
    (folder / "SHA256SUMS").write_text(sums.replace("{digest}", digest), encoding="ascii", newline="\n")
    return digest


def install(shell, tmp_path, base, msi_exit=0, temp_link=False, real_elevation=False):
    """`temp_link`: TEMP is a junction to the real temp folder, as it can be
    on a PC with a redirected profile."""
    harness = tmp_path / "harness.ps1"
    harness.write_text(HARNESS.replace("@@JUNCTION@@", JUNCTION_CS), encoding="ascii")
    log = tmp_path / "log.json"
    temp = tmp_path / "temp"
    temp.mkdir(exist_ok=True)
    env_temp = temp
    if temp_link:
        env_temp = tmp_path / "temp-link"
        subprocess.run(["cmd", "/c", "mklink", "/J", str(env_temp), str(temp)], check=True, capture_output=True)
    env = {**os.environ, "TEMP": str(env_temp), "TMP": str(env_temp)}
    env.pop("HEFFY_VERSION", None)
    env.pop("PSModulePath", None)  # each PowerShell finds its own modules, as in a fresh terminal
    run = subprocess.run(
        [
            shell,
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            str(harness),
            "-Script",
            str(SCRIPT),
            "-Base",
            base,
            "-Log",
            str(log),
            "-MsiExit",
            str(msi_exit),
        ]
        + (["-RealElevation"] if real_elevation else []),
        env=env,
        capture_output=True,
        text=True,
        timeout=180,
    )
    assert log.exists(), run.stderr + run.stdout
    result = json.loads(log.read_text(encoding="utf-8-sig"))
    result["calls"] = result.get("calls") or []
    if isinstance(result["calls"], dict):
        result["calls"] = [result["calls"]]
    if not real_elevation:
        assert not list(temp.iterdir()), "the download folder is removed"
    return result


@pytest.mark.parametrize("shell", SHELLS)
@windows
def test_a_checked_installer_is_run_locked_and_the_next_step_printed(shell, tmp_path, release):
    digest = publish(release.folder, os.urandom(4096))
    r = install(shell, tmp_path, release.base)
    assert r["error"] is None, r
    (call,) = r["calls"]
    assert call["sha"].lower() == digest
    assert Path(call["msi"]).name == ASSET
    assert "matches SHA256SUMS" in r["output"]
    assert 'heffy-cli.exe`" doctor' not in r["output"] and 'heffy-cli.exe" doctor' in r["output"]
    assert "mcp --print-config" in r["output"]


@pytest.mark.parametrize("shell", SHELLS)
@windows
def test_nothing_can_swap_the_checked_installer(shell, tmp_path, release):
    """From the moment the installer is written until Windows Installer has
    finished, it cannot be written, deleted or renamed, its folder cannot be
    renamed, and only this user, SYSTEM and Administrators may open the folder.
    SHA256SUMS is kept in memory, never in a file."""
    publish(release.folder, os.urandom(4096))
    r = install(shell, tmp_path, release.base)
    assert r["error"] is None, r
    (call,) = r["calls"]
    assert not call["writable"] and not call["deletable"] and not call["renamable"], call
    assert not call["folderRenamable"], call
    assert call["protected"] is True, "the folder does not inherit the TEMP folder's permissions"
    assert sorted(call["sids"]) == sorted([call["me"], "S-1-5-18", "S-1-5-32-544"]), call
    assert call["files"] == [ASSET] or call["files"] == ASSET, call
    assert not call["parentRenamable"], "the folders above cannot be renamed either"
    assert call["junction"] != 0, "the folder cannot be turned into a junction in place (G1)"


@pytest.mark.parametrize("shell", SHELLS)
@windows
def test_the_download_folder_is_held_before_anything_is_written(shell, tmp_path, release):
    """The folder cannot be renamed or deleted (to put a link or another
    folder in its place) while it is still empty, nor the folder above it
    renamed (Sol review 2, 1)."""
    publish(release.folder, os.urandom(1024))
    r = install(shell, tmp_path, release.base)
    assert r["error"] is None, r
    early = dict(r["early"])
    assert early.pop("junction") != 0, (
        "while the downloads run, the folder cannot be turned into a junction in place (G1)"
    )
    assert early == {"stageRenamable": False, "stageDeletable": False, "parentRenamable": False}, r["early"]


@windows
def test_the_junction_attack_of_the_test_works_on_a_folder_nobody_holds(tmp_path):
    """The control for the test above: the same call does turn a plain empty
    folder into a junction, so a refusal there is the installer's doing."""
    victim = tmp_path / "victim"
    victim.mkdir()
    code = "Add-Type -TypeDefinition @'\n" + JUNCTION_CS + f"\n'@\n[TestJunction]::Convert('{victim}', '{tmp_path}')\n"
    out = run_ps_file(code, tmp_path)
    assert out.stdout.split() == ["0"], (out.stdout, out.stderr)


@pytest.mark.parametrize("shell", SHELLS)
@windows
def test_a_temp_folder_that_is_a_link_still_works_and_the_real_path_is_used(shell, tmp_path, release):
    publish(release.folder, os.urandom(1024))
    r = install(shell, tmp_path, release.base, temp_link=True)
    assert r["error"] is None, r
    (call,) = r["calls"]
    assert Path(call["msi"]).parent.parent.resolve() == (tmp_path / "temp").resolve()
    assert "temp-link" not in call["msi"], call["msi"]


def open_stage(shell_code: str) -> list[str]:
    out = run_ps(shell_code)
    return out.stdout.split("|")


@windows
def test_a_folder_swapped_in_before_it_was_held_is_refused(tmp_path):
    """Open-HeffyStage fails for a link, a folder that is not empty and a
    folder with other permissions than the ones made for it, and accepts the
    folder made for it (Sol review 2, 1)."""
    real = tmp_path / "real"
    real.mkdir()
    link = tmp_path / "link"
    subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(real)], check=True, capture_output=True)
    full = tmp_path / "full"
    full.mkdir()
    (full / "x.msi").write_bytes(b"fake")
    inherited = tmp_path / "inherited"
    inherited.mkdir()
    code = (
        "Initialize-HeffyNative;"
        "function T($p) { try { $h = Open-HeffyStage $p; $h.Dispose(); 'ok' } catch { $_.Exception.Message } };"
        f"T '{link}'; T '{full}'; T '{inherited}';"
        "$g = Join-Path ([IO.Path]::GetTempPath()) ('heffy-test-' + [Guid]::NewGuid().ToString('N'));"
        "[void] (New-HeffySecureDir $g (Get-HeffyStageSids));"
        "$f = [HeffyNative]::FinalPath(([HeffyNative]::Open($g, $true)));"
        "T $f; [IO.Directory]::Delete($f)"
    )
    out = run_ps(code)
    lines = [ln for ln in out.stdout.splitlines() if ln.strip()]
    assert len(lines) == 4, (out.stdout, out.stderr)
    assert "it is a link" in lines[0] and "cannot be trusted" in lines[0], lines[0]
    assert "it is not empty" in lines[1], lines[1]
    assert "permissions" in lines[2], lines[2]
    assert lines[3] == "ok", lines[3]


@pytest.mark.parametrize("shell", SHELLS)
@windows
def test_a_wrong_hash_installs_nothing(shell, tmp_path, release):
    publish(release.folder, b"the real installer", sums=f"{'a' * 64}  {ASSET}\n")
    r = install(shell, tmp_path, release.base)
    assert r["calls"] == []
    assert "does not match SHA256SUMS" in r["error"] and "nothing was installed" in r["error"]


@pytest.mark.parametrize(
    "sums",
    [
        "{digest}  Heffy-other.msi\n",  # the installer is not listed
        "{digest}  " + ASSET + "\n{digest}  " + ASSET + "\n",  # listed twice
        "{digest}" + ASSET + "\n",  # malformed line
        "{digest}  ./" + ASSET + ".bak\n",
    ],
)
@windows
def test_sha256sums_must_list_the_installer_exactly_once(tmp_path, release, sums):
    publish(release.folder, b"msi", sums=sums)
    r = install(SHELLS[0], tmp_path, release.base)
    assert r["calls"] == [] and "exactly once" in r["error"], r


@windows
def test_star_lines_and_crlf_are_read(tmp_path, release):
    publish(release.folder, b"msi bytes", sums="{digest} *" + ASSET + "\r\n")
    r = install(SHELLS[0], tmp_path, release.base)
    assert r["error"] is None and len(r["calls"]) == 1, r


@windows
def test_no_release_yet_says_so(tmp_path, release):
    r = install(SHELLS[0], tmp_path, release.base)
    assert r["calls"] == [] and "no published Heffy release" in r["error"], r


@pytest.mark.parametrize("code, words", [(1602, "cancelled"), (1223, "Administrator rights"), (1603, "code 1603")])
@windows
def test_a_failed_or_cancelled_install_is_reported(tmp_path, release, code, words):
    publish(release.folder, b"msi")
    r = install(SHELLS[0], tmp_path, release.base, msi_exit=code)
    assert len(r["calls"]) == 1 and words in r["error"], r


@windows
def test_only_github_or_this_computer_is_a_source(tmp_path):
    for base in ("http://github.com/arcticloud/heffy", "https://example.com/x", "http://localhost:1", "file:///C:/x"):
        r = install(SHELLS[0], tmp_path, base)
        assert r["calls"] == [] and "Refusing to download" in r["error"], (base, r)


@pytest.mark.parametrize("shell", SHELLS)
@pytest.mark.parametrize("which", [ASSET, "SHA256SUMS"])
@pytest.mark.parametrize("where", ["other port", "other address", "https elsewhere", "lookalike"])
@windows
def test_a_redirect_off_github_installs_nothing(shell, tmp_path, release, elsewhere, which, where):
    """Every hop is checked before it is followed: a redirect to any host
    that is not GitHub (here: not the test release itself) stops the install,
    and the other host is never asked."""
    publish(release.folder, b"msi")
    publish(elsewhere.folder, b"msi")
    target = {
        "other port": f"{elsewhere.base}/{which}",
        "other address": f"http://127.0.0.2:{elsewhere.port}/{which}",
        "https elsewhere": f"https://example.com/{which}",
        "lookalike": f"https://github.com.example.com/{which}",
    }[where]
    release.redirects[f"/{which}"] = target
    r = install(shell, tmp_path, release.base)
    assert r["calls"] == [], r
    assert "Refusing to follow" in r["error"] and "nothing was installed" in r["error"].lower(), r
    assert elsewhere.seen == []


@windows
def test_a_redirect_on_the_same_release_is_followed(tmp_path, release):
    (release.folder / "assets").mkdir()
    digest = publish(release.folder / "assets", os.urandom(2048))
    shutil.copy(release.folder / "assets" / "SHA256SUMS", release.folder / "SHA256SUMS")
    release.redirects[f"/{ASSET}"] = f"/assets/{ASSET}"  # relative, as servers may send
    r = install(SHELLS[0], tmp_path, release.base)
    assert r["error"] is None, r
    assert r["calls"][0]["sha"].lower() == digest
    assert f"/assets/{ASSET}" in release.seen


@windows
def test_endless_redirects_stop(tmp_path, release):
    publish(release.folder, b"msi")
    for i in range(10):
        release.redirects[f"/hop{i}"] = f"/hop{i + 1}"
    release.redirects[f"/{ASSET}"] = "/hop0"
    r = install(SHELLS[0], tmp_path, release.base)
    assert r["calls"] == [] and "too many redirects" in r["error"], r


@windows
def test_a_huge_sha256sums_is_refused(tmp_path, release):
    digest = publish(release.folder, b"msi")
    (release.folder / "SHA256SUMS").write_text(("0" * 64 + "  x\n") * 2000 + f"{digest}  {ASSET}\n", encoding="ascii")
    r = install(SHELLS[0], tmp_path, release.base)
    assert r["calls"] == [] and "too large" in r["error"], r


def test_the_github_hosts_allow_list():
    gh = "https://github.com/arcticloud/heffy/releases/latest/download"
    hops = [
        "https://github.com/arcticloud/heffy/releases/download/v0.2.0/" + ASSET,
        "https://objects.githubusercontent.com/github-production-release-asset/1/2",
        "https://release-assets.githubusercontent.com/github-production-release-asset/1/2",
        "https://github.com.evil.example/x",
        "https://evilgithub.com/x",
        "http://objects.githubusercontent.com/x",
        "https://user@github.com/x",
        "https://github.com:8443/x",
        "https://raw.githubusercontent.com/x",
        "http://127.0.0.1:8000/x",
        "file:///C:/x",
    ]
    code = "".join(f"try {{ Test-HeffyHop '{h}' '{gh}'; 'yes' }} catch {{ 'no' }};" for h in hops)
    code += "try { Test-HeffyHop 'http://127.0.0.1:8000/a' 'http://127.0.0.1:8000'; 'yes' } catch { 'no' };"
    code += "try { Test-HeffyHop 'http://127.0.0.1:8001/a' 'http://127.0.0.1:8000'; 'yes' } catch { 'no' };"
    out = run_ps(code)
    assert out.stdout.split() == ["yes", "yes", "yes"] + ["no"] * 8 + ["yes", "no"], out.stderr


def run_ps_file(code: str, tmp_path: Path, shell: str | None = None) -> subprocess.CompletedProcess:
    """The same, from a file: for code with functions (a piped script is read line by line)."""
    lines = SCRIPT.read_text(encoding="utf-8").rstrip().splitlines()[:-1]
    path = tmp_path / "check.ps1"
    path.write_text("\n".join(lines) + "\n$ErrorActionPreference='Stop'\n" + code, encoding="utf-8-sig")
    env = {k: v for k, v in os.environ.items() if k != "PSModulePath"}
    return subprocess.run(
        [shell or SHELLS[0], "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", str(path)],
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=120,
    )


def run_ps(code: str) -> subprocess.CompletedProcess:
    lines = SCRIPT.read_text(encoding="utf-8").rstrip().splitlines()[:-1]
    prelude = "\n".join(lines)
    env = {k: v for k, v in os.environ.items() if k != "PSModulePath"}
    run = subprocess.run(
        [SHELLS[0], "-NoProfile", "-NonInteractive", "-Command", "-"],
        env=env,
        input=prelude + "\n$ErrorActionPreference='Stop'\n" + code,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=120,
    )
    # PowerShell 7 on Linux writes terminal keypad-mode sequences around stdin
    # commands; they are not part of what the script printed.
    controls = re.compile(r"\x1b\[\?[0-9]+[hl]")
    run.stdout = controls.sub("", run.stdout)
    run.stderr = controls.sub("", run.stderr)
    return run


def test_release_urls():
    out = run_ps(
        "Get-HeffyReleaseUrl ''; Get-HeffyReleaseUrl 'v0.2.0'; Get-HeffyReleaseUrl '0.3.1';"
        "try { Get-HeffyReleaseUrl 'v1; calc' } catch { 'refused' }"
    )
    assert out.stdout.split() == [
        "https://github.com/arcticloud/heffy/releases/latest/download",
        "https://github.com/arcticloud/heffy/releases/download/v0.2.0",
        "https://github.com/arcticloud/heffy/releases/download/v0.3.1",
        "refused",
    ], out.stderr


def test_the_download_ignores_every_proxy_and_trusts_only_the_computers_roots():
    """No system, user or environment proxy, no automatic redirects, and a
    certificate callback (Sol review 2, 2)."""
    out = run_ps(
        "$h = New-HeffyHandler;"
        "$h.UseProxy; $h.AllowAutoRedirect; ($null -eq $h.Proxy);"
        "($null -ne $h.ServerCertificateCustomValidationCallback)"
    )
    assert out.stdout.split() == ["False", "False", "True", "True"], (out.stdout, out.stderr)


@windows
def test_the_certificate_must_end_at_a_root_of_the_computer(tmp_path):
    """A chain Windows accepts counts only when its root is in the computer's
    store (LocalMachine), so a root only this user added does not (Sol review 2, 2)."""
    code = r"""
Initialize-HeffyNative
$rsa = [Security.Cryptography.RSA]::Create(2048)
$req = New-Object Security.Cryptography.X509Certificates.CertificateRequest('CN=heffy-test', $rsa, [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1)
$mine = $req.CreateSelfSigned([DateTimeOffset]::UtcNow.AddDays(-1), [DateTimeOffset]::UtcNow.AddDays(1))
$store = New-Object Security.Cryptography.X509Certificates.X509Store('Root', 'LocalMachine')
$store.Open('ReadOnly'); $known = $store.Certificates | Select-Object -First 1; $store.Close()
$none = [Net.Security.SslPolicyErrors]::None
$bad = [Net.Security.SslPolicyErrors]::RemoteCertificateChainErrors
function Run($cert, $errors) {
    $chain = New-Object Security.Cryptography.X509Certificates.X509Chain
    $chain.ChainPolicy.RevocationMode = 'NoCheck'
    [void] $chain.Build($cert)
    [HeffyNative]::TrustedByComputer($null, $cert, $chain, $errors)
}
Run $known $none
Run $known $bad
Run $mine $none
[HeffyNative]::TrustedByComputer($null, $mine, $null, $none)
"""
    out = run_ps_file(code, tmp_path)
    assert out.stdout.split() == ["True", "False", "False", "False"], (out.stdout, out.stderr)


def elevated() -> bool:
    if sys.platform != "win32":
        return False
    import ctypes

    return bool(ctypes.windll.shell32.IsUserAnAdmin())


needs_admin = pytest.mark.skipif(sys.platform != "win32" or not elevated(), reason="needs an elevated test run")


@windows
def test_who_may_use_the_download_folder_depends_on_the_elevation(tmp_path):
    """Elevated, the folder is for SYSTEM and Administrators only, so the same
    user's unelevated programs cannot touch it; otherwise the user as well (G2-2)."""
    out = run_ps_file(
        "(Get-HeffySids $true) -join ','; (Get-HeffySids $false) -join ','; [Security.Principal.WindowsIdentity]::GetCurrent().User.Value",
        tmp_path,
    )
    elevated_sids, plain_sids, me = out.stdout.split()
    assert sorted(elevated_sids.split(",")) == ["S-1-5-18", "S-1-5-32-544"], out.stderr
    assert sorted(plain_sids.split(",")) == sorted(["S-1-5-18", "S-1-5-32-544", me])


@needs_admin
def test_an_elevated_install_stages_in_the_system_temp_folder_for_administrators_only(tmp_path, release):
    publish(release.folder, os.urandom(2048))
    r = install(SHELLS[0], tmp_path, release.base, real_elevation=True)
    assert r["error"] is None, r
    (call,) = r["calls"]
    system_temp = Path(os.environ["SystemRoot"]) / "Temp"
    assert Path(call["msi"]).parent.parent.resolve() == system_temp.resolve(), call["msi"]
    assert sorted(call["sids"]) == ["S-1-5-18", "S-1-5-32-544"], call
    assert call["protected"] is True and call["junction"] != 0 and not call["folderRenamable"], call
    assert not [p for p in system_temp.glob("heffy-install-*")], "the folder is removed again"


@needs_admin
@pytest.mark.parametrize("shell", SHELLS)
def test_windows_powershell_compiles_its_helper_in_a_folder_only_administrators_can_use(shell, tmp_path):
    """Windows PowerShell writes the helper's source and library into TEMP while
    it compiles. Elevated, that must not be the user's TEMP, where an unelevated
    program of the same user could swap them and be run as administrator (G2-1)."""
    code = r"""
function Test-HeffyElevated { $true }
function Get-HeffyWorkRoot { '@@ROOT@@' }
$script:seen = $null
function Add-Type {
    param($TypeDefinition, $AssemblyName)
    if ($TypeDefinition) {
        $acl = Get-HeffyAccess $env:TEMP
        $script:seen = @{
            temp = $env:TEMP; tmp = $env:TMP; exists = [IO.Directory]::Exists($env:TEMP)
            sids = (@($acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]) | ForEach-Object { $_.IdentityReference.Value } | Sort-Object -Unique) -join ',')
            protected = $acl.AreAccessRulesProtected
        }
    }
}
$before = $env:TEMP
Initialize-HeffyNative
[pscustomobject]@{
    redirected = ($script:seen.temp -ne $before); seen = $script:seen
    restored = (($env:TEMP -eq $before)); left = @(Get-ChildItem -LiteralPath '@@ROOT@@' -Filter 'heffy-compile-*' -Force).Count
} | ConvertTo-Json -Depth 3
""".replace("@@ROOT@@", str(tmp_path))
    out = run_ps_file(code, tmp_path, shell)
    got = json.loads(out.stdout)
    assert got["restored"] is True and got["left"] == 0, got
    if "pwsh" in shell.lower():
        assert got["redirected"] is False, "PowerShell 7 compiles in memory, with no files"
        return
    seen = got["seen"]
    assert got["redirected"] is True and seen["exists"] and seen["temp"] == seen["tmp"], got
    assert Path(seen["temp"]).parent == tmp_path and Path(seen["temp"]).name.startswith("heffy-compile-"), seen
    assert seen["sids"] == "S-1-5-18,S-1-5-32-544" and seen["protected"] is True, seen


@windows
def test_a_download_folder_turned_into_a_link_before_the_installer_file_is_refused(tmp_path):
    """Between the folder and the installer file there is a moment when the folder
    is empty and a program of the same user can turn it into a link with only
    FILE_WRITE_ATTRIBUTES. The installer file is then made through the link, and
    the check right after must catch it (G2-2)."""
    decoy = tmp_path / "decoy"
    decoy.mkdir()
    code = (
        "Add-Type -TypeDefinition @'\n" + JUNCTION_CS + "\n'@\n"
        "function Test-HeffyElevated { $false }\n"
        f"function Get-HeffyWorkRoot {{ '{tmp_path}' }}\n"
        "$stage = New-HeffyStage\n"
        "$msi = Join-Path $stage.Path 'Heffy-windows-x64.msi'\n"
        f"'convert ' + [TestJunction]::Convert($stage.Path, '{decoy}')\n"
        "try { $w = New-HeffyInstallerFile $stage $msi; $w.Dispose(); 'accepted' } catch { $_.Exception.Message }\n"
        "$stage.Handle.Dispose()\n"
    )
    out = run_ps_file(code, tmp_path)
    lines = [ln for ln in out.stdout.splitlines() if ln.strip()]
    assert lines[0] == "convert 0", (out.stdout, out.stderr)
    assert "cannot be trusted" in lines[1] and "Nothing was installed" in lines[1], lines


@windows
def test_cleanup_does_not_delete_through_a_folder_that_became_a_link(tmp_path):
    """If the download folder was turned into a link by the time of the cleanup,
    the installer file is not deleted through it (G2-2)."""
    victim = tmp_path / "victim"
    victim.mkdir()
    (victim / "Heffy-windows-x64.msi").write_bytes(b"not ours")
    code = (
        "Add-Type -TypeDefinition @'\n" + JUNCTION_CS + "\n'@\n"
        "function Test-HeffyElevated { $false }\n"
        f"function Get-HeffyWorkRoot {{ '{tmp_path}' }}\n"
        "$stage = New-HeffyStage\n"
        "$msi = Join-Path $stage.Path 'Heffy-windows-x64.msi'\n"
        f"[void] [TestJunction]::Convert($stage.Path, '{victim}')\n"
        "Remove-HeffyStage $stage $msi\n"
        "'cleaned'\n"
    )
    out = run_ps_file(code, tmp_path)
    assert out.stdout.split() == ["cleaned"], (out.stdout, out.stderr)
    assert (victim / "Heffy-windows-x64.msi").read_bytes() == b"not ours"


def test_the_script_runs_no_other_code_and_changes_no_network_setting():
    text = SCRIPT.read_text(encoding="utf-8")
    code = "\n".join(line for line in text.splitlines() if not line.lstrip().startswith("#"))
    for banned in (
        r"\biex\b",
        r"Invoke-Expression",
        r"-Proxy",
        r"SecurityProtocol",
        r"ServicePointManager",
        r"-UseDefaultCredentials",
        r"ServerCertificateValidationCallback",
        r"SkipCertificateCheck",
        r"DownloadString",
        r"ExecutionPolicy",
        r"\[scriptblock\]",
        r"Invoke-WebRequest",  # follows redirects to any host by itself
        r"Invoke-RestMethod",
        r"-OutFile",
        r"-Recurse",  # PowerShell 5.1 follows a junction into its target when deleting
        r"WebClient",
    ):
        assert not re.search(banned, code, re.IGNORECASE), banned
    assert text.isascii()
    assert "UseProxy = $false" in code
    assert text.rstrip().splitlines()[-1] == "Install-Heffy"
