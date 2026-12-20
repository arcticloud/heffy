"""On Windows a person never meets the old project name, nor the Keychain,
a .dmg or an .app (a macOS app bundle): Heffy, Windows Credential Manager and
the installer are the words there.

Three nets:

1. The texts themselves, built on Windows (sys.platform = "win32") with
   fakes: the notes a brain prints into the app's log, doctor's whole
   output, the errors the app shows under a request or in Voice settings,
   `--help` of every brain command.
2. Every string literal in the brain's source and in the Rust of the
   Windows app, its command-line client and their shared core (outside
   their test modules): a hit must be in a short allowlist of identifiers a
   person does not read as a name, each with its reason. So a new sentence
   with the old name fails here even before anyone builds it.
3. What the app shows and installs: the pages, the installer's source and
   the launcher scripts.

Not here, on purpose: THIRD-PARTY-NOTICES.txt, which must carry the
upstream MIT notice, and developer identifiers (the `heffy` package,
`HEFFY_*` variables, crate names), which a person meets only in a
developer's command line (allowed below with reasons).
"""

from __future__ import annotations

import ast
import asyncio
import json
import re
import sys
from pathlib import Path

import pytest

from heffy import brand

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "src" / "heffy"

OLD_WORD = "free" + "fall"  # built here so the repository-wide brand grep stays clean
BANNED = re.compile(OLD_WORD + r"|keychain|\.dmg\b|\.app\b|\bthis mac\b", re.IGNORECASE)

# Tokens a person may meet but never reads as the product's name. They are
# taken out of a text before it is checked.
ALLOWED_TOKENS = [
    (
        re.compile(r"\bHEFFY_[A-Z0-9_]*"),
        "environment variable names: developer and test switches, renamed with the code in step two",
    ),
    (
        re.compile(r"(?:python(?:\.exe\"?)?(?:\s+-[A-Za-z]+)*\s+)?-m\s+heffy\.cli\b|python -m heffy\.cli\b"),
        "the brain's Python module in a command line (Task Manager's command line column, a developer "
        "running a brain command by hand): it is the package name, renamed with the package",
    ),
]


def leftovers(text: str) -> list[str]:
    for pattern, _why in ALLOWED_TOKENS:
        text = pattern.sub("", text)
    return BANNED.findall(text)


# --------------------------------------------------------------- 1. the texts


@pytest.fixture
def windows(monkeypatch):
    host = sys.platform
    monkeypatch.setattr(sys, "platform", "win32")
    if host != "win32":
        # ctypes.WinDLL exists only on Windows; on another host a fake Windows
        # run must not fail in the real Windows token check.
        from heffy import _win32

        monkeypatch.setattr(_win32, "process_elevated", lambda: False)
    for name in (
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "CLAUDE_API_KEY",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "OPENROUTER_API_KEY",
        "DEEPSEEK_API_KEY",
        "TYPESAFE_API_KEY",
        "HEFFY_APP_KEYS",
    ):
        monkeypatch.delenv(name, raising=False)
    return monkeypatch


def test_the_windows_words_name_heffy_and_windows_things():
    w = brand.words("win32")
    assert w.app == "Heffy" == brand.NAME
    assert w.key_store == "Windows Credential Manager"
    assert w.models == "Settings > Models"
    assert w.computer == "this PC"
    assert w.serve == "heffy-brain.cmd"
    for value in w.__dict__.values():
        assert leftovers(value) == [], value
    # The macOS build keeps its own app's words, and only brand.py has them.
    assert brand.words("darwin").app == "Heffy.app" and brand.words("darwin").key_store == "the Keychain"
    assert brand.sentence("the Heffy installer for Windows") == "The Heffy installer for Windows"


def test_the_brains_notes_in_the_apps_log(windows, tmp_path):
    """What the app's log shows from a brain it started, in every state of
    the key."""
    from heffy.cli import interpreter_line, serve_notes
    from heffy.config import Config

    texts = []
    windows.setenv("HEFFY_APP_KEYS", "OPENROUTER_API_KEY")
    windows.setenv("OPENROUTER_API_KEY", "synthetic")
    texts += serve_notes(Config(provider="openrouter:x/y", decider="openai:gpt-6-luna"))
    assert texts[-1] == "model openrouter:x/y uses OPENROUTER_API_KEY, from Heffy (Windows Credential Manager)"
    windows.delenv("OPENROUTER_API_KEY")
    texts += serve_notes(Config(provider="openrouter:x/y", decider="local"))
    assert "not saved in Heffy: tasks will fail until you paste it in Settings > Models" in texts[-1]
    windows.delenv("HEFFY_APP_KEYS")
    texts += serve_notes(Config(provider="anthropic:claude-haiku-5-5", decider="local"))
    assert '$env:ANTHROPIC_API_KEY = "..." in PowerShell' in texts[-1]
    texts += serve_notes(Config(provider="fake:demo", decider="local", stt="whisper-local"))
    assert any(t.endswith("audio stays on this PC") for t in texts)

    layout = tmp_path / "Heffy" / "brain" / "python"
    layout.mkdir(parents=True)
    (tmp_path / "Heffy" / "brain" / "manifest.json").write_text("{}", encoding="utf-8")
    line = interpreter_line(str(layout / "python.exe"), str(layout), str(layout))
    assert line.endswith(", bundled in Heffy)")
    texts.append(line)
    for t in texts:
        assert leftovers(t) == [], t


def test_doctor_on_windows_says_nothing_of_the_mac_app(windows, capsys):
    import heffy.cli as cli
    from heffy.cli import doctor_fixes, doctor_notes, selected_key_report
    from heffy.config import Config

    texts = []
    for app in ((None, None), ("OpenRouter", True), ("OpenRouter", False), ("Anthropic", None), ("Local", None)):
        texts += selected_key_report(Config(provider="openrouter:x/y"), *app)
        texts += doctor_fixes([], set(), set(), Config(), "your terminal app", app)
        texts += doctor_fixes([], {"gemini"}, set(), Config(provider="anthropic:claude-haiku-5-5"), app=app)
        texts += doctor_fixes([], set(), set(), Config(provider="ollama:llama3", decider="local"), app=app)
    texts += doctor_notes(Config())
    texts.append(cli.brain_start_hint())
    assert cli.brain_start_hint() == "start one with heffy-brain.cmd"

    async def down(_url):
        return "not running (http://127.0.0.1:8178/v1)"

    async def refused(_url):
        return "REFUSED (http://10.0.0.1:8178/v1 is not on this computer)"

    for probe in (down, refused):
        texts += [t for t in cli.voice_check(Config(stt="whisper-local"), probe=probe) if t]
    texts += [t for t in cli.voice_check(Config(stt="openai:gpt-4o-mini-transcribe")) if t]

    windows.setattr(cli, "_perm_checks", lambda: [])
    windows.setattr(cli, "_port_open", lambda *a: False)
    windows.setattr(cli, "chatgpt_plan_check", lambda cfg: ("not used", None))
    windows.setattr(cli, "agent_accounts_check", lambda: [])
    windows.setattr(cli, "pointer_check", lambda cfg: ("off", None))
    windows.setattr(cli, "_local_servers", lambda cfg: _no_servers())
    assert cli.main(["doctor", "--stt", "whisper-local"]) == 0
    out = capsys.readouterr().out
    assert out.startswith(f"Heffy {cli.__version__} doctor")
    assert "not running (start one with heffy-brain.cmd)" in out
    texts.append(out)
    for t in texts:
        assert leftovers(t) == [], t


async def _no_servers():
    return []


def test_errors_the_app_shows_under_a_request_or_in_voice_settings(windows):
    from heffy.audio import local_speech
    from heffy.audio.stt import LocalURLError, loopback_url, no_whisper_detail
    from heffy.brain.loop import no_frames_error

    texts = list(local_speech.runtime_messages("win32")) + [local_speech.VC_RUNTIME]
    assert "Heffy.dmg" in local_speech.runtime_messages("darwin")[1]  # the macOS build keeps its words
    texts.append(no_whisper_detail("127.0.0.1:8178", ConnectionRefusedError()))
    texts.append(no_frames_error())
    with pytest.raises(LocalURLError) as exc:
        loopback_url("http://192.168.1.20:8178/v1")
    texts.append(str(exc.value))
    for t in texts:
        assert leftovers(t) == [], t
        assert "Mac" not in t, t


def test_live_mode_refusal_says_this_pc(windows):
    from heffy.config import Config
    from heffy.server.session import Session

    class WS:
        sent: list = []

        async def send(self, msg):
            self.sent.append(json.loads(msg))

    async def run():
        s = Session(Config(stt="whisper-local", live_provider="gemini-live:gemini-4-live"), ws=WS())
        with pytest.raises(ValueError) as exc:
            await s.live_start()
        return str(exc.value), WS.sent[-1]["data"]["error"]

    texts = asyncio.run(run())
    assert texts == (
        "live mode is off while voice stays on this PC",
        "Voice stays on this PC is on: Live mode would stream your voice to its model",
    )


def _all_parsers(parser):
    import argparse

    yield parser
    for action in parser._actions:
        if isinstance(action, argparse._SubParsersAction):
            for sub in action.choices.values():
                yield from _all_parsers(sub)


def test_help_of_every_brain_command(windows):
    """`python -m heffy.cli ... --help`, run by hand with the bundled
    Python: the program is named by its module, the product as Heffy."""
    from heffy.cli import build_parser

    parsers = list(_all_parsers(build_parser()))
    assert len(parsers) > 20
    for p in parsers:
        text = p.format_help()
        assert leftovers(text) == [], (p.prog, leftovers(text))
    assert build_parser().prog == "python -m heffy.cli"


def test_the_notes_command_names_its_own_command_line(windows, tmp_path, capsys):
    from heffy.cli import main

    cfg = tmp_path / "config.toml"
    cfg.write_text(f"data_dir = {json.dumps(str(tmp_path / 'data'))}\n", encoding="utf-8")
    assert main(["notes", "--config", str(cfg), "list"]) == 0
    out = capsys.readouterr().out
    assert 'no app notes yet: python -m heffy.cli notes add <App> "<note>"' in out
    assert leftovers(out) == []


# ------------------------------------------------ 2. every literal in the code

# (path relative to the repository, the literal or a regex for it, reason).
# Only identifiers here: a sentence for people with the old name in it is a
# defect, not an allowlist entry.
PY_ALLOW = [
    (
        "src/heffy/brand.py",
        r"Heffy\.app|the Keychain|Heffy\.dmg|Heffy > Settings > Models|this Mac",
        "the macOS build's own words, in the one place that holds them",
    ),
    (
        "src/heffy/brand.py",
        r"heffy(?: serve)?",
        "the macOS and Linux command name of the brain (the package's console script)",
    ),
    ("src/heffy/cli.py", r"dev\.heffy\.app", "the macOS app's bundle id, read with `defaults` on macOS only"),
    (
        "src/heffy/cli.py",
        r"(?s).*Heffy\.app.*",
        "the macOS app's name in doctor's app section, the words a person on a Mac sees",
    ),
    (
        "src/heffy/app_status.py",
        r"(?s).*Heffy\.app.*",
        "the macOS app's name and where it is looked up: the words a person on a Mac sees",
    ),
    (
        "src/heffy/diagnostics_export.py",
        r"dev\.heffy\.app(?:/SETTINGS_SAFETY)?",
        "the macOS app's bundle id, the keychain service and the protected settings target",
    ),
    ("src/heffy/cli.py", r"iTerm\.app", "the TERM_PROGRAM value macOS's iTerm sets, mapped to the name iTerm"),
    (
        "src/heffy/cli.py",
        r"--heffy|path to the native client \(default app/build/heffy-client\)|path to FixtureApp\.app \(default app/build/FixtureApp\.app\)",
        "bench live of the macOS client: hidden from --help on Windows",
    ),
    ("src/heffy/cli.py", r" \(README: Voice that stays on your Mac\)", "macOS only (_local_voice_readme)"),
    (
        "src/heffy/cli.py",
        r"heffy\[voice\]|--voice needs pip install 'heffy\[voice\]'",
        "pip extra of a source install, the package's name",
    ),
    (
        "src/heffy/audio/sources.py",
        r"live mic needs the voice extra: pip install 'heffy\[voice\]'",
        "pip extra of a source install (the CLI's own microphone, never the app's)",
    ),
    (
        "src/heffy/audio/stt.py",
        r"Start it as in the README section Voice that stays on your Mac, pick a speech model on |, or turn off Voice stays on this Mac in Settings > Voice\.",
        "macOS only (no_whisper_detail)",
    ),
    (
        "src/heffy/brain/loop.py",
        r"no frames captured \(Screen Recording permission\? The Mac app also holds frames while ",
        "macOS only (no_frames_error)",
    ),
    ("src/heffy/brain/loop.py", r"\.app", "suffix of macOS app bundle names, matched, never shown"),
    ("src/heffy/app_notes.py", r"\.app", "suffix of macOS app bundle names, matched, never shown"),
    ("src/heffy/open_links.py", r"\.app", "suffix of macOS app bundle names, matched, never shown"),
    ("src/heffy/act/interrupt.py", r"heffy-input-tap", "a thread name, seen only in a debugger"),
    ("src/heffy/capture/capturer.py", r"heffy-capture", "a thread name, seen only in a debugger"),
    (
        "src/heffy/act/keys.py",
        r"Key names between the Heffy brain and its clients.*",
        "the title of a generated protocol file for developers",
    ),
    (
        "src/heffy/audio/local_speech.py",
        r"Library/Application Support/Heffy/models",
        "the macOS app's models folder, looked up on macOS only",
    ),
    ("src/heffy/audio/utterance.py", r".*heffy\|heffy.*", "a regex: the old name still counts as polite padding"),
    ("src/heffy/instant.py", r".*heffy\|heffy.*", "a regex: the old name still counts as polite padding"),
    ("src/heffy/decide/local.py", r".*heffy\|heffy.*", "a regex: the old name still addresses the agent"),
    (
        "src/heffy/safety/gate.py",
        r"(?s).*heffy.*",
        "regexes that catch an agent starting a second agent by the CLI's name",
    ),
    ("src/heffy/home.py", r"\.heffy", "the folder older builds used, read to move its contents (migrate_legacy)"),
    (
        "src/heffy/config.py",
        r"heffy|heffy\.toml|.*\./heffy\.toml.*",
        "config file and folder names a developer creates; config.py is outside this change (listed in REPORT-BRAND2)",
    ),
    (
        "src/heffy/mcp/__init__.py",
        r"heffy",
        "the MCP server's protocol name, which MCP clients are configured with",
    ),
    ("src/heffy/providers/chatgpt.py", r"heffy_commands", "the Codex tool's protocol name"),
    ("src/heffy/server/session.py", r"heffy/0\.2", "the brain's protocol label towards its own app on 127.0.0.1"),
    ("src/heffy/server/__init__.py", r"heffy\.server\.ws", "a Python logger name"),
    ("src/heffy/bench_live.py", r"(?s).*", "bench live drives the macOS client; refused on Windows (cmd_bench)"),
]

RUST_ROOTS = ["clients/windows-app/src", "clients/windows/src", "clients/core/src", "clients/protocol/src"]
RUST_ALLOW = [
    ("*", r"heffy-[a-z-]+", "a thread name, seen only in a debugger"),
    ("*", r"heffy\.cli", "the brain's Python module in its command line (Task Manager's command line column)"),
    (
        "clients/windows/src/winlist.rs",
        r"heffy-app|heffy-brain",
        "older builds' programs, recognised so they are never captured or acted on",
    ),
    (
        "clients/windows/src/datadir.rs",
        r"Heffy|\{p\}\\\\\.heffy|\{p\}\\\\\.config\\\\heffy",
        "older builds' data folders, kept out of the agent's reach",
    ),
    ("clients/windows/src/open.rs", r"heffy", "an older build's Start menu name, never opened by the agent"),
    (
        "clients/core/src/open.rs",
        r"\.app|\.\./\.\./\.\./src/heffy/(?:tlds\.py|instant_phrases/ru\.json)|(?:hey )?heffy[ ,]",
        "a file suffix never taken for a web address, the brain's TLD list and Russian instant phrases "
        "compiled in, and the old name stripped off a typed request before it is matched to the one open",
    ),
    (
        "clients/windows-app/src/controller/speech.rs",
        r"\.heffy",
        "the models folder older builds used, still found until it moves",
    ),
    ("clients/windows-app/src/contracts.rs", r"see_heffy", "the settings key older builds wrote, still read"),
    ("clients/windows-app/src/seal.rs", r"see_heffy", "the settings key older builds wrote, still read"),
    ("clients/windows-app/src/brainhost.rs", r"heffy\.exe", "a developer's brain found on PATH in a debug build"),
    (
        "clients/windows-app/src/keys.rs",
        r"dev\.heffy\.app",
        "the Credential Manager target: a reverse-DNS id with Heffy's name, not a macOS bundle",
    ),
    (
        "clients/windows-app/src/controller/state.rs",
        r"heffy-app/",
        "the app's protocol label towards its own brain on 127.0.0.1",
    ),
    (
        "clients/windows-app/src/owner.rs",
        r"heffy owner (?:app|brain)\\n",
        "the HMAC label of the owner proof between the app and its brain",
    ),
    (
        "clients/windows-app/src/update/install_tests.rs",
        r"HEFFY",
        "the prefix of the brain's own variables, which the test says the update waiter never receives",
    ),
    (
        "clients/windows-app/src/update/tests.rs",
        r"heffy\.exe",
        "the brain's program name, planted on PATH by the test that shows an install never searches PATH",
    ),
    ("clients/windows/src/lib.rs", r"heffy-windows/", "the command-line client's protocol label"),
    ("clients/protocol/src/lib.rs", r"heffy-(?:windows|linux)", "protocol labels of the clients"),
]


def _docstring_ids(tree) -> set[int]:
    ids = set()
    for node in ast.walk(tree):
        if isinstance(node, (ast.Module, ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)) and node.body:
            first = node.body[0]
            if isinstance(first, ast.Expr) and isinstance(first.value, ast.Constant):
                ids.add(id(first.value))
    return ids


def _allowed(rules, rel: str, literal: str) -> bool:
    return any(where in ("*", rel) and re.fullmatch(pattern, literal) for where, pattern, _ in rules)


def test_no_brain_literal_names_the_old_project_outside_the_allowlist():
    hits = []
    for path in sorted(SRC.rglob("*.py")):
        rel = path.relative_to(ROOT).as_posix()
        tree = ast.parse(path.read_text(encoding="utf-8"))
        docs = _docstring_ids(tree)
        for node in ast.walk(tree):
            if not (isinstance(node, ast.Constant) and isinstance(node.value, str)) or id(node) in docs:
                continue
            if leftovers(node.value) and not _allowed(PY_ALLOW, rel, node.value):
                hits.append(f"{rel}:{node.lineno}: {node.value[:120]!r}")
    assert hits == [], "\n".join(hits)


# A char literal (skipped), a raw string, or a plain or byte string.
RUST_LITERAL = r"'(?:\\.|[^'\\])'" + r'|r(#*)"(.*?)"\1' + r'|b?"((?:\\.|[^"\\])*)"'


def _rust_literals(text: str):
    """(line, literal) for each string literal outside comments and the
    file's test module."""
    cut = re.search(r"\n#\[cfg\(test\)\]\s*\n\s*(?:pub(?:\(crate\))? )?mod \w+", text)
    if cut:
        text = text[: cut.start()]
    # Single test-only items before the test module (a helper function).
    text = re.sub(r"#\[cfg\(test\)\]\s*\n(?:pub(?:\(crate\))? )?fn [^\n]*\n(?:.*\n)*?\}\n", "", text)
    code = "\n".join("" if line.lstrip().startswith("//") else line for line in text.splitlines())
    for m in re.finditer(RUST_LITERAL, code, re.DOTALL):
        if m.group(0).startswith("'"):
            continue  # a char literal, such as '"'
        literal = m.group(2) if m.group(2) is not None else m.group(3)
        yield code.count("\n", 0, m.start()) + 1, literal


def test_no_rust_literal_of_the_windows_app_names_the_old_project_outside_the_allowlist():
    hits = []
    files = [p for root in RUST_ROOTS for p in sorted((ROOT / root).rglob("*.rs"))]
    files.append(ROOT / "clients/windows-app/build.rs")
    assert len(files) > 50
    for path in files:
        rel = path.relative_to(ROOT).as_posix()
        if rel == "clients/windows/src/bin/fixture.rs":
            continue  # a test window for the e2e tests; never installed
        for line, literal in _rust_literals(path.read_text(encoding="utf-8")):
            if not leftovers(literal):
                continue
            if rel == "clients/windows-app/build.rs":
                rest = re.sub(r"heffy(?:-app)?\.(?:ico|rc|res)", "", literal)  # build files in OUT_DIR
                if not leftovers(rest):
                    continue
            if not _allowed(RUST_ALLOW, rel, literal):
                hits.append(f"{rel}:{line}: {literal[:120]!r}")
    assert hits == [], "\n".join(hits)


def test_the_windows_names_a_person_sees_say_heffy():
    """Window titles (read out by a screen reader), window classes, the tray tooltip and
    menu, the error box, the startup entry, the mutex and the credential
    target: Heffy everywhere."""
    win = (ROOT / "clients/windows-app/src/ui/win.rs").read_text(encoding="utf-8")
    assert 'tray_tip: "Heffy".into()' in win
    assert re.search(r'CreateWindowExW\(\s*ex,\s*class,\s*w!\("Heffy"\),', win)
    for item in (
        'super::lang::tr(lang, "Open Heffy")',
        'super::lang::tr(lang, "Quit Heffy")',
        'w!("Heffy"), MB_ICONERROR',
    ):
        assert item in win, item
    overlay = (ROOT / "clients/windows-app/src/overlay/win.rs").read_text(encoding="utf-8")
    assert 'w!("Heffy overlay")' in overlay
    # The window classes UI Automation reports (merge 6: renamed from Heffy*).
    for name in ("HeffyShellMsg", "HeffyPanel", "HeffyWindow"):
        assert f'w!("{name}")' in win, name
    assert 'CLASS: PCWSTR = w!("HeffyOverlay")' in overlay
    winlist = (ROOT / "clients/windows/src/winlist.rs").read_text(encoding="utf-8")
    assert 'OVERLAY_CLASS: &str = "HeffyOverlay"' in winlist
    assert 'VALUE_NAME: &str = "Heffy"' in (ROOT / "clients/windows-app/src/autostart.rs").read_text(encoding="utf-8")
    platform = (ROOT / "clients/windows-app/src/controller/platform.rs").read_text(encoding="utf-8")
    assert 'w!("Local\\\\HeffyApp")' in platform and 'w!("HeffyAppInstance")' in platform
    keys = (ROOT / "clients/windows-app/src/keys.rs").read_text(encoding="utf-8")
    assert 'DEFAULT_SERVICE: &str = "dev.heffy.app"' in keys
    rc = (ROOT / "clients/windows-app/build.rs").read_text(encoding="utf-8")
    for field in ("FileDescription", "ProductName", "CompanyName"):
        assert re.search(field + r'\\", \\"Heffy\\"', rc) or re.search(field + r".{0,12}Heffy", rc), field


# --------------------------------------------- 3. pages, installer, launchers


def test_the_pages_and_the_installer_never_show_the_old_words():
    for rel in (
        "clients/windows-app/ui/app.js",
        "clients/windows-app/ui/index.html",
        "clients/windows-app/ui/style.css",
        "clients/windows/packaging/Heffy.wxs",
        "clients/windows/packaging/LICENSE.txt",
        "clients/windows/packaging/heffy-brain.cmd",
        "clients/windows/packaging/bin/heffy-brain.cmd",
    ):
        text = (ROOT / rel).read_text(encoding="utf-8")
        if rel.endswith(".wxs"):
            # Its XML comment tells developers where Heffy came from; the
            # installer shows only attributes and text.
            text = re.sub(r"<!--.*?-->", "", text, flags=re.DOTALL)
        assert leftovers(text) == [], (rel, leftovers(text))
