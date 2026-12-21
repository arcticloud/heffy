"""Cross-language contract for opt-in anonymous crash reports (issue #16).

The Rust unit tests in ``clients/windows-app/src/crash_report.rs`` run the
behaviour: off sends nothing to a loopback transport, on sends one request
with only the six fields, queued reports are schema-validated before sending,
a failed send is retried at the next start at most three times, the payload
is capped by serialized bytes, and the long-Unicode path scrubber is covered
in a subprocess. These pytest checks keep the contract honest across the
files that must agree: the crash host, the six-field schema, the shell's
privacy URL allowlist and the onboarding/settings controls.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

from heffy.redact import redact as py_redact
from heffy.safety import egress

ROOT = Path(__file__).resolve().parents[1]
RUST = ROOT / "clients" / "windows-app" / "src" / "crash_report.rs"
EGRESS_PY = ROOT / "src" / "heffy" / "safety" / "egress.py"
HOSTS_JSON = ROOT / "src" / "heffy" / "safety" / "egress_hosts.json"
README = ROOT / "server" / "crash-reports" / "README.md"
APP_JS = ROOT / "clients" / "windows-app" / "ui" / "app.js"
STYLE_CSS = ROOT / "clients" / "windows-app" / "ui" / "style.css"
PAGE_RS = ROOT / "clients" / "windows-app" / "src" / "ui" / "page.rs"
PRIVACY_PAGE = ROOT / "site" / "src" / "privacy.html"

FIELD_NAMES = {"app_version", "os_build", "arch", "error_code", "stack", "report_id"}


def _rust() -> str:
    assert RUST.is_file(), "the crash report module exists"
    return RUST.read_text(encoding="utf-8")


def _production() -> str:
    """The module without its `#[cfg(test)] mod tests` block."""
    rust = _rust()
    marker = "\n#[cfg(test)]\nmod tests {"
    assert marker in rust, "the tests module marker exists"
    return rust.split(marker, 1)[0]


def test_one_crash_host_in_server_readme_and_the_shared_json_allowlist() -> None:
    readme = README.read_text(encoding="utf-8")
    match = re.search(r"CRASH_HOST=([A-Za-z0-9_.-]+)", readme)
    assert match, "the server README names CRASH_HOST"
    host = match.group(1)
    # One authoritative allowlist file in the repo: Python's egress module
    # reads it and the Rust app embeds the same file with include_str!.
    assert HOSTS_JSON.is_file(), "the shared egress allowlist JSON exists"
    shared = json.loads(HOSTS_JSON.read_text(encoding="utf-8"))
    assert shared == {"crash_reports": [host]}, "one crash host, matching the server README"
    assert egress.EGRESS_HOSTS_FILE.resolve() == HOSTS_JSON.resolve()
    assert egress.CRASH_HOST == host
    assert egress.CRASH_ALLOWED_HOSTS == frozenset({host}), "exactly one allowed crash host"
    assert egress.crash_host_allowed(host)
    for other in ("", "evil.example", f"{host}.evil.example", f"sub.{host}", "127.0.0.1"):
        assert not egress.crash_host_allowed(other), other
    from heffy.config import Config

    online = Config(provider="openai:gpt-5")
    on_this_pc = Config(provider="local:qwen3-vl-2b")
    assert egress.crash_send_allowed(host, online)
    assert not egress.crash_send_allowed(host, on_this_pc), "Keep it on this PC blocks crash reports"
    assert not egress.crash_send_allowed("evil.example", online)
    # Rust embeds the same JSON file and has no second hard-coded host list.
    rust = _rust()
    assert 'include_str!("../../../src/heffy/safety/egress_hosts.json")' in rust
    production = _production()
    assert not re.search(r"const CRASH_HOST\s*:", production), "no separate Rust host constant"
    assert 'EGRESS_HOSTS_JSON: &str = include_str!("../../../src/heffy/safety/egress_hosts.json")' in production
    # The Rust endpoint builder uses the shared allowlist and the one path
    # only, and the Windows transport enforces no proxy, no redirects and
    # TLS 1.2/1.3.
    assert 'pub const CRASH_PATH: &str = "/v1/crash";' in rust
    assert "pub fn allowed_host(host: &str) -> bool" in rust and "crash_hosts()" in rust
    assert "WINHTTP_FLAG_SECURE" in rust, "the crash report goes over HTTPS"
    assert "WINHTTP_ACCESS_TYPE_NO_PROXY" in rust, "no environment or system proxy"
    assert "WINHTTP_OPTION_REDIRECT_POLICY" in rust
    assert "WINHTTP_OPTION_REDIRECT_POLICY_NEVER" in rust
    assert "WINHTTP_OPTION_SECURE_PROTOCOLS" in rust
    assert not re.search(r"https?://[A-Za-z0-9]", production), "no second hard-coded network host in the module"


def test_report_struct_has_exactly_the_six_allowed_fields() -> None:
    rust = _rust()
    m = re.search(r"pub struct CrashReport \{(.*?)\n\}", rust, re.S)
    assert m, "CrashReport exists"
    fields = set(re.findall(r"pub (\w+): String,", m.group(1)))
    assert fields == FIELD_NAMES
    assert "#[serde(deny_unknown_fields)]" in rust
    for forbidden in ("ip", "screen", "audio", "voice", "typed", "clipboard", "settings", "window"):
        assert forbidden not in fields
    # Sends serialize only the report itself (never the local attempts wrapper).
    assert "serde_json::to_string(&pending.report)" in rust
    assert "pub const MAX_ATTEMPTS: u32 = 3;" in rust
    # The stack is frame-only metadata, validated before every send; raw
    # panic messages and brain output never enter a report.
    for needle in (
        "frames_from_backtrace",
        "sanitize_frame",
        "valid_frame_line",
        "pub fn valid_report",
        "valid_stack",
        "MAX_BODY_BYTES",
        "cap_report",
        "serialized_len",
        "pending.attempts = pending.attempts.saturating_add(1)",
        "write_json_atomic(path, &pending)",
    ):
        assert needle in rust, needle
    assert "info.payload()" not in rust and "panic_stack" not in rust
    # Consent is one controller-owned in-process AtomicBool switch and one
    # in-memory "Keep it on this PC" flag; the sender never reads the vault
    # or a saved provider at dispatch.
    production = _production()
    assert "AtomicBool" in production
    assert "pub fn set_offline" in production
    assert "crash-reports.revoked" in production and "REVOKED_MARKER" in production
    assert "pub fn revocation_marked" in production
    assert "pub fn arm(" in production and "pub fn revoke(" in production
    assert "sealed_consent" not in production, "no vault read at dispatch"
    assert "safety.crash_reports" not in production, "the sender never reads the protected copy"
    assert "on_this_pc(&safety.provider)" not in production, "offline is the in-memory UI value"
    # Revocation cancels an in-flight request, closing the WinHTTP handle.
    assert "WinHttpCloseHandle" in rust
    assert "cancel.cancel()" in production
    assert "current_state().allowed()" in production
    assert "pending.attempts >= MAX_ATTEMPTS" in rust
    # One claim per report id per session: the startup flush and the crash
    # job cannot both POST the same report.
    assert "claimed" in production and "report.report_id" in production
    assert "wait_cancelled" in rust


def test_redaction_covers_keys_and_user_names_and_stays_readable() -> None:
    rust = _rust()
    for needle in (
        "pub fn redact(text: &str) -> String",
        "scrub_user_paths",
        "scrub_url_credentials",
        "replace_authorization",
        "replace_bearer_basic",
        "replace_prefixed",
        "scrub_assignment",
        "scrub_long_runs",
        "char::len_utf8",
        "HEFFY_CRASH_UNICODE_CHILD",
        'const MARK: &str = "[redacted]";',
        'const USER: &str = "[user]";',
        '"sk-",',
        "Bearer",
        '"password",',
        '"api_key",',
    ):
        assert needle in rust, needle
    # The Rust tests carry the fake key and user name vectors and check both.
    assert "sk-or-v1-0123456789abcdef" in rust
    assert "C:\\\\Users\\\\Anna" in rust
    assert 'assert!(!out.contains(secret), "{secret} leaked' in rust
    assert 'assert!(out.contains("[redacted]") && out.contains("[user]")' in rust
    # The brain's own redactor agrees on the fake key shape.
    fake = "sk-or-v1-0123456789abcdef0123456789abcdef0123456789abcdef"
    out = py_redact(f"provider echoed key {fake} in an error")
    assert fake not in out and "[redacted]" in out


def test_onboarding_checkbox_is_unchecked_and_adds_no_step() -> None:
    js = APP_JS.read_text(encoding="utf-8")
    assert "const STEPS = ['agent', 'share', 'voice', 'ready'];" in js, "still four setup steps"
    assert "const TABS = ['Brain', 'Share and access', 'Voice and mode', 'Ready'];" in js
    assert js.count("<!-- 026-L8-crash-client start -->") == 0  # JS files use the JS comment form
    blocks = re.findall(r"/\* 026-L8-crash-client start \*/(.*?)/\* 026-L8-crash-client end \*/", js, re.S)
    marked = "\n".join(blocks)
    assert marked.count("Send anonymous crash reports") == 2, "onboarding checkbox and Settings > Privacy switch"
    assert "h('input', { type: 'checkbox', class: 'ob-crash-check' })" in marked
    assert "save({ crash_reports: crashCheck.checked })" in marked
    assert "crashCheck.checked = !!S().crash_reports" in marked, "unchecked unless the sealed setting is on"
    assert "{ id: 'privacy', t: 'Privacy', icon: 'shield' }" in marked
    assert "panes.privacy = PrivacyPane();" in marked
    assert "'crash_reports', null, 'shield'" in marked
    # All six report fields are named in the opt-in copy of both controls.
    for phrase in (
        "app version",
        "Windows build",
        "processor architecture",
        "error code",
        "stack frames",
        "random report number",
    ):
        assert marked.count(phrase) == 2, f"{phrase!r} is in both opt-in texts"
    # The privacy link is the site's privacy page and the shell's allowlist
    # opens only that page on heffy.dev.
    assert "const PRIVACY_URL = 'https://heffy.dev/src/privacy.html';" in marked
    assert 'href="https://heffy.dev/src/privacy.html"' in PRIVACY_PAGE.read_text(encoding="utf-8")
    page = PAGE_RS.read_text(encoding="utf-8")
    allowed = page[page.index("pub fn allowed_url") : page.index("pub fn licences_file")]
    assert '"heffy.dev"' in allowed
    assert 'return path == "/src/privacy.html";' in allowed
    css = STYLE_CSS.read_text(encoding="utf-8")
    assert "/* 026-L8-crash-client start */" in css and ".ob-crash-check" in css


def _build_wheel(out: Path) -> Path:
    """Build the heffy wheel into `out` and return the newest wheel file."""
    out.mkdir(parents=True, exist_ok=True)
    uv = shutil.which("uv")
    if uv:
        cmd = [uv, "build", "--wheel", "--out-dir", str(out)]
    else:
        cmd = [sys.executable, "-m", "pip", "wheel", "--no-deps", "--wheel-dir", str(out), str(ROOT)]
    proc = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, timeout=300)
    assert proc.returncode == 0, f"{cmd} failed:\n{proc.stdout}\n{proc.stderr}"
    wheels = sorted(out.glob("heffy-*.whl"), key=lambda p: p.stat().st_mtime)
    assert wheels, "the wheel build produced a wheel"
    return wheels[-1]


def test_egress_hosts_json_ships_in_the_wheel_and_a_missing_file_falls_back(monkeypatch, tmp_path) -> None:
    configured = os.environ.get("HEFFY_WHEEL_DIR")
    out = Path(configured) if configured else tmp_path
    wheel = _build_wheel(out)
    with zipfile.ZipFile(wheel) as archive:
        names = archive.namelist()
        assert "heffy/safety/egress_hosts.json" in names, "the MSI wheel ships the shared allowlist"
        installed = json.loads(archive.read("heffy/safety/egress_hosts.json").decode("utf-8"))
    disk = json.loads(HOSTS_JSON.read_text(encoding="utf-8"))
    assert installed == disk, "the wheel carries the same allowlist as the repository"
    assert disk == {"crash_reports": list(egress.FALLBACK_CRASH_HOSTS)}, "compiled-in fallback matches the JSON"
    # A missing file is not an import crash: the path is monkeypatched to a
    # file that does not exist and the loader returns the same compiled list.
    missing = tmp_path / "missing-egress_hosts.json"
    assert not missing.exists()
    monkeypatch.setattr(egress, "EGRESS_HOSTS_FILE", missing)
    assert egress.load_egress_hosts() == disk == {"crash_reports": [egress.CRASH_HOST]}
    # Unreadable JSON falls back too instead of raising at import time.
    broken = tmp_path / "broken-egress_hosts.json"
    broken.write_text("{not json", encoding="utf-8")
    assert egress.load_egress_hosts(broken) == disk
    assert egress.load_egress_hosts(missing) == disk
