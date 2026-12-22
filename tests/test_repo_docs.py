"""Checks for the contributor docs, roadmap and GitHub issue templates.

The issue template .yml files use JSON syntax, which is a subset of YAML 1.2,
so json.loads checks the whole file with only the standard library.
"""

from __future__ import annotations

import json
import re
from pathlib import Path
from urllib.parse import unquote

import pytest

ROOT = Path(__file__).resolve().parents[1]
TEMPLATE_DIR = ROOT / ".github" / "ISSUE_TEMPLATE"
MARKDOWN_LINK = re.compile(r"!?\[[^\]]*\]\(([^)]+)\)")


def _relative_link(raw: str) -> str | None:
    target = raw.strip()
    if target.startswith("<") and ">" in target:
        target = target[1 : target.index(">")]
    else:
        match = re.match(r"^(\S+)(?:\s+[\"'(].*[\"')])?$", target)
        if match:
            target = match.group(1)
    if target.startswith(("#", "http://", "https://", "mailto:", "tel:", "data:")):
        return None
    if re.match(r"^[A-Za-z][A-Za-z0-9+.-]*:", target):
        return None
    target = unquote(target.split("#", 1)[0].split("?", 1)[0])
    return target or None


@pytest.mark.parametrize("name", ["CONTRIBUTING.md", "ROADMAP.md"])
def test_relative_links_point_to_existing_files(name: str) -> None:
    path = ROOT / name
    assert path.is_file(), f"{name} is missing"
    text = path.read_text(encoding="utf-8")
    missing: list[str] = []
    checked = 0
    for match in MARKDOWN_LINK.finditer(text):
        target = _relative_link(match.group(1))
        if target is None:
            continue
        checked += 1
        if not (path.parent / target).exists():
            missing.append(target)
    assert checked > 0, f"{name} has no relative links to check"
    assert not missing, f"{name}: missing relative links: {missing}"


def test_issue_templates_are_valid_yaml_with_required_fields() -> None:
    forms = sorted(p for p in TEMPLATE_DIR.glob("*.yml") if p.name != "config.yml")
    names = {p.name for p in forms}
    assert {"bug_report.yml", "feature_request.yml"} <= names
    for path in forms:
        data = json.loads(path.read_text(encoding="utf-8"))
        assert isinstance(data, dict), f"{path.name}: top level must be a mapping"
        for key in ("name", "description", "body"):
            assert key in data, f"{path.name}: missing {key}"
        assert isinstance(data["name"], str) and data["name"].strip(), f"{path.name}: empty name"
        assert isinstance(data["description"], str) and data["description"].strip(), f"{path.name}: empty description"
        assert isinstance(data["body"], list) and data["body"], f"{path.name}: body must be a non-empty list"
        for entry in data["body"]:
            assert isinstance(entry, dict), f"{path.name}: body entry must be a mapping"
            assert isinstance(entry.get("type"), str) and entry["type"], f"{path.name}: body entry needs a type"
            assert isinstance(entry.get("attributes"), dict), f"{path.name}: body entry needs attributes"


def test_issue_template_config_is_valid_yaml() -> None:
    path = TEMPLATE_DIR / "config.yml"
    data = json.loads(path.read_text(encoding="utf-8"))
    assert isinstance(data, dict), "config.yml: top level must be a mapping"
    assert isinstance(data.get("blank_issues_enabled"), bool), "config.yml: blank_issues_enabled must be true or false"
    links = data.get("contact_links", [])
    assert isinstance(links, list), "config.yml: contact_links must be a list"
    for link in links:
        assert isinstance(link, dict), "config.yml: contact link must be a mapping"
        for key in ("name", "url", "about"):
            assert isinstance(link.get(key), str) and link[key].strip(), f"config.yml: contact link needs {key}"


def test_roadmap_has_current_work_backlog_and_completed_issues() -> None:
    text = (ROOT / "ROADMAP.md").read_text(encoding="utf-8")
    assert len(text.splitlines()) <= 60
    sections = re.split(r"^## (.+)$", text, flags=re.MULTILINE)
    assert sections[1::2] == ["Now", "Next", "Good first issues", "Done"]
    intro, now, backlog, first_issues, done = sections[::2]
    assert "(CONTRIBUTING.md)" in intro
    assert "0.2.8" in now
    assert re.search(r"^- .+", now, flags=re.MULTILINE)

    issue_link = re.compile(r"\[#(\d+)\]\(https://github\.com/arcticloud/heffy/issues/\1\)")
    open_issues = issue_link.findall(backlog)
    assert open_issues and len(open_issues) == len(set(open_issues))
    for line in backlog.strip().splitlines():
        assert line.startswith("- ") and issue_link.search(line), line

    first_issue_links = issue_link.findall(first_issues)
    assert first_issue_links and set(first_issue_links) <= set(open_issues)
    assert "(docs/translating-commands.md)" in first_issues

    completed_issues = []
    for line in done.strip().splitlines():
        match = re.fullmatch(r"- #(\d+) .+\b\d+\.\d+\.\d+\.", line)
        assert match, line
        completed_issues.append(match[1])
    assert completed_issues and len(completed_issues) == len(set(completed_issues))
    assert set(completed_issues).isdisjoint(open_issues)


def test_handoff_notes_live_under_docs_history() -> None:
    for name in ("HANDOFF-0.2.4-OPUS-REVIEW.md", "HANDOFF-0.2.4-TASKS.md"):
        assert (ROOT / "docs" / "history" / "0.2.4" / name).is_file(), f"{name} was not moved"
        assert not (ROOT / name).exists(), f"{name} still exists in the root"
