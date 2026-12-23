"""The CI gate's own checks (scripts/ci/gate.py) and the Windows skip list (tests/conftest.py)."""

from __future__ import annotations

import ast
import importlib.util
import re
import sys
import time
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
GATE_PATH = ROOT / "scripts" / "ci" / "gate.py"
OLD_EMAIL = re.compile(r"[\w.+-]+@[\w-]+\.[A-Za-z][\w.-]*")
AT = chr(64)  # built at runtime so the leak scan does not flag this test file


def mail(text):
    return text.replace("<at>", AT)


pytestmark = pytest.mark.skipif(sys.version_info < (3, 11), reason="gate.py needs tomllib")


@pytest.fixture(scope="module")
def gate():
    spec = importlib.util.spec_from_file_location("ci_gate", GATE_PATH)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


GOOD = """\
name: x
on:
  pull_request:
permissions:
  contents: read
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1  # v7.0.1
      - run: echo ok
"""


def problems_of(gate, tmp_path, text):
    wf = tmp_path / ".github" / "workflows"
    wf.mkdir(parents=True, exist_ok=True)
    path = wf / "w.yml"
    path.write_text(text)
    gate.ROOT = tmp_path
    try:
        return gate.workflow_problems(path)
    finally:
        gate.ROOT = ROOT


def test_a_clean_workflow_passes(gate, tmp_path):
    assert problems_of(gate, tmp_path, GOOD) == []


@pytest.mark.parametrize(
    "change, expected",
    [
        (("  pull_request:", "  pull_request_target:"), "pull_request_target"),
        (("@3d3c42e5aac5ba805825da76410c181273ba90b1", "@v7"), "not pinned by full commit SHA"),
        (("    timeout-minutes: 5\n", ""), "has no timeout-minutes"),
        (("  contents: read", "  contents: write"), "top-level permissions must be read-only"),
        (("permissions:\n  contents: read\n", ""), "no top-level permissions"),
        (("    timeout-minutes: 5\n", "    timeout-minutes: 5\n    continue-on-error: true\n"), "continue-on-error"),
    ],
)
def test_each_policy_rule_is_enforced(gate, tmp_path, change, expected):
    problems = problems_of(gate, tmp_path, GOOD.replace(*change))
    assert any(expected in p for p in problems), problems


def test_local_actions_need_no_pin(gate, tmp_path):
    assert (
        problems_of(
            gate,
            tmp_path,
            GOOD.replace("actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1", "./.github/actions/local"),
        )
        == []
    )


def test_the_repo_workflows_pass_the_policy(gate):
    assert gate.workflows() == []


def test_every_python_dependency_is_pinned_exactly(gate, tmp_path):
    out = tmp_path / "pins.txt"
    assert gate.pins(out) == []
    lines = out.read_text().splitlines()
    assert lines and all("==" in line and ";" not in line for line in lines)


def test_leak_patterns(gate):
    home = "/" + "Users/" + "someone/project"
    assert gate.MACHINE_PATH.search(home)
    assert gate.MACHINE_PATH.search("/" + "home/" + "someone")
    assert not gate.MACHINE_PATH.search("/" + "Users/" + "Shared/x")
    mail = "someone" + "@" + "mail.test"
    matches = gate.find_emails(mail)
    assert matches == [mail] and not gate.EMAIL_OK.search(matches[0])
    for ok in ("a" + "@" + "example.com", "1+a" + "@" + "users.noreply.github.com"):
        matches = gate.find_emails(ok)
        assert matches == [ok]
        assert gate.EMAIL_OK.search(matches[0])
    assert gate.find_emails("cargo-deny" + "@" + "0.22.1") == []  # a version, not an address


def test_the_linear_email_scan_agrees_with_the_old_regex(gate):
    existing = [
        mail("a<at>example.com"),
        mail("1+a<at>users.noreply.github.com"),
        mail("someone<at>mail.test"),
        mail("cargo-deny<at>0.22.1"),
        mail("x a<at>b.com y"),
    ]
    new_cases = [
        mail("contact: alice<at>example.org,"),
        mail("mailto:bob.smith<at>company.co.uk"),
        mail("first.last+tag<at>sub.domain.example.net"),
        mail("dash-user<at>my-host.example.com"),
        mail("digits123<at>123.example.com"),
        mail("under_score<at>example.com"),
        mail("two emails a<at>example.com and b<at>example.org"),
        mail("parens (user<at>example.com)"),
        mail("angle <user<at>example.com>"),
        mail('quote "user<at>example.com"'),
        mail("semicolon user<at>example.com; next"),
        mail("colon user<at>example.com:8080"),
        mail("slash http://user<at>example.com/path"),
        mail("question user<at>example.com?"),
        mail("bracket [user<at>example.com]"),
        mail("apostrophe user<at>example.com's"),
        mail("no local <at>example.com"),
        mail("no dot user<at>localhost"),
        mail("numeric tld user<at>example.12"),
        mail("empty domain user<at>.com"),
    ]
    assert len(new_cases) == 20
    for line in existing + new_cases:
        old = [m.group(0) for m in OLD_EMAIL.finditer(line)]
        assert gate.find_emails(line) == old, line


@pytest.mark.parametrize(
    "line, expected",
    [
        (mail("a<at>b.co"), [mail("a<at>b.co")]),
        (mail("a<at>b.c"), []),
        (mail("a<at>b.c1"), []),
        (mail("a<at>b.12"), []),
        (mail("a<at>b.com-"), []),
        (mail("foo%bar<at>baz.com"), [mail("foo%bar<at>baz.com")]),
        (mail("a<at>b_c.com"), []),
        (mail("a<at>b..com"), []),
        (mail("a<at>.com"), []),
        (mail("a<at>b.com."), [mail("a<at>b.com.")]),
        ("\u00fc" + mail("<at>b\u00fc.com"), []),
    ],
)
def test_the_linear_email_scan_uses_the_ascii_classes_and_a_real_tld(gate, line, expected):
    assert gate.find_emails(line) == expected


def test_the_email_allowlist_filters_only_placeholder_and_noreply_addresses(gate, tmp_path, monkeypatch):
    path = tmp_path / "notes.txt"
    path.write_text("write " + mail("a<at>example.com") + " or " + mail("b<at>mail.test") + "\n", encoding="utf-8")
    monkeypatch.setattr(gate, "ROOT", tmp_path)
    monkeypatch.setattr(gate, "tracked_text_files", lambda skip=gate.SKIP_DIRS: [path])
    problems = gate.leaks()
    assert len(problems) == 1
    assert problems[0].startswith("notes.txt:1: email:")


def test_a_one_megabyte_line_of_a_at_scan_finishes_under_a_second(gate):
    line = mail("a<at>") * (1024 * 1024 // 2)
    started = time.perf_counter()
    assert gate.find_emails(line) == []
    assert time.perf_counter() - started < 1.0


def test_pytest_recipes_make_and_remove_their_own_temp_dir():
    makefile = (ROOT / "Makefile").read_text()
    assert "$(shell mktemp" not in makefile
    # The path stays short enough for a local socket on macOS too.
    assert 'MKTEMP := mktemp -d "$${TMPDIR:-/tmp}/heffy.XXXXXX"' in makefile
    setup = "tmp=$$($(MKTEMP)) && trap 'rm -rf \"$$tmp\"' EXIT"
    assert makefile.count(setup) == 2
    assert makefile.count('--basetemp "$$tmp"') == 2


def test_the_leak_allowlist_skips_only_the_exact_reviewed_line(gate, tmp_path, monkeypatch):
    path = tmp_path / "fixture.rs"
    line = 'let p = r"' + "C:" + chr(92) + "Users" + chr(92) + "me" + chr(92) + 'x";'
    path.write_text(line + "\n", encoding="utf-8")
    monkeypatch.setattr(gate, "ROOT", tmp_path)
    monkeypatch.setattr(gate, "tracked_text_files", lambda skip=gate.SKIP_DIRS: [path])
    assert len(gate.leaks()) == 1
    monkeypatch.setattr(gate, "LEAK_ALLOW", {"fixture.rs:1": gate.line_digest(line)})
    assert gate.leaks() == []
    path.write_text(line + " // changed\n", encoding="utf-8")
    assert len(gate.leaks()) == 1


def test_conflict_markers_are_found(gate, tmp_path):
    ours, base, mid, theirs = "<" * 7, "|" * 7, "=" * 7, ">" * 7
    text = f"intro\n{ours} HEAD\nmine\n{base} base\nold\n{mid}\nyours\n{theirs} origin/main\nend\n"
    found = gate.conflict_problems(text, "docs/safety.md")
    assert [p.split(": ", 1)[0] for p in found] == ["docs/safety.md:2", "docs/safety.md:4", "docs/safety.md:8"]
    # A bare marker line with nothing after it counts too.
    assert gate.conflict_problems(f"{ours}\nx\n{theirs}\n", "a.py") != []
    # Markdown headings, diff hunks in prose and arrows are not markers.
    clean = f"Title\n{mid}\n\n    {ours} indented in a code block\nx <<<<<<<< y\n{'>' * 8} eight\n-> and >> stay\n"
    assert gate.conflict_problems(clean, "README.md") == []


def test_the_repo_has_no_conflict_markers(gate):
    assert gate.conflicts() == []


def load_script(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / "scripts" / "ci" / f"{name}.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_release_fills_the_cask_version_and_sha256():
    fill = load_script("fill_cask").fill
    cask = 'cask "heffy" do\n  version "0.0.0"\n  sha256 "' + "0" * 64 + '"\nend\n'
    out = fill(cask, "1.2.3", "ab" * 32)
    assert '  version "1.2.3"' in out and '  sha256 "' + "ab" * 32 + '"' in out
    for bad in (("v1.2.3", "ab" * 32), ("1.2.3", "xyz"), ("1.2.3", "AB" * 32)):
        with pytest.raises(SystemExit):
            fill(cask, *bad)
    with pytest.raises(SystemExit):
        fill(cask.replace('  version "0.0.0"\n', ""), "1.2.3", "ab" * 32)


def test_the_real_cask_can_be_filled():
    cask = ROOT / "packaging" / "homebrew" / "heffy.rb"
    if not cask.is_file():
        pytest.skip("no Homebrew cask in this tree")
    out = load_script("fill_cask").fill(cask.read_text(), "1.2.3", "cd" * 32)
    assert 'version "1.2.3"' in out and "0" * 64 not in out


def test_windows_skip_list_names_only_tests_that_exist():
    """A stale entry would silently skip nothing; a typo would never skip. Both fail here."""
    conftest = ROOT / "tests" / "conftest.py"
    spec = importlib.util.spec_from_file_location("tests_conftest", conftest)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    missing = []
    for node_id, reason in mod.WINDOWS_KNOWN_FAILURES.items():
        assert reason.strip(), node_id
        rel, name = node_id.split("::")
        tree = ast.parse((ROOT / rel).read_text())
        names = {n.name for n in ast.walk(tree) if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))}
        if name not in names:
            missing.append(node_id)
    assert missing == []


@pytest.mark.parametrize("key", ["  a:  # the only job\n", "  a :\n"])
def test_a_job_key_written_plainly_still_needs_a_timeout(gate, tmp_path, key):
    """YAML lets a job key carry a comment or a space before the colon. The gate
    must still see the job, or a missing timeout hides behind that spelling."""
    text = GOOD.replace("  a:\n", key).replace("    timeout-minutes: 5\n", "")
    problems = problems_of(gate, tmp_path, text)
    assert any("job a has no timeout-minutes" in p for p in problems), problems
