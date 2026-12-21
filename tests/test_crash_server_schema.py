"""Checks for the crash report server schema, config, and privacy page."""

from __future__ import annotations

import sqlite3
import tomllib
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = ROOT / "server" / "crash-reports" / "schema.sql"
WRANGLER = ROOT / "server" / "crash-reports" / "wrangler.toml"
PRIVACY = ROOT / "site" / "src" / "privacy.html"
INDEX = ROOT / "site" / "index.html"

EXPECTED_COLUMNS = {
    "id",
    "report_id",
    "app_version",
    "os_build",
    "arch",
    "error_code",
    "stack",
    "received_at",
}


class AnchorCollector(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.footer_depth = 0
        self.anchors: list[tuple[str, bool]] = []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag == "footer":
            self.footer_depth += 1
        elif tag == "a":
            href = dict(attrs).get("href")
            if href is not None:
                self.anchors.append((href, self.footer_depth > 0))

    def handle_endtag(self, tag: str) -> None:
        if tag == "footer" and self.footer_depth > 0:
            self.footer_depth -= 1

    def handle_startendtag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        self.handle_starttag(tag, attrs)
        self.handle_endtag(tag)


def resolves_to_privacy(href: str) -> bool:
    parts = urlsplit(href)
    if parts.scheme or parts.netloc or not parts.path:
        return False
    target = (INDEX.parent / parts.path.lstrip("/")).resolve()
    return target == PRIVACY.resolve()


def crash_columns() -> list[str]:
    conn = sqlite3.connect(":memory:")
    try:
        conn.executescript(SCHEMA.read_text(encoding="utf-8"))
        return [row[1] for row in conn.execute("PRAGMA table_info(crash)")]
    finally:
        conn.close()


def test_schema_has_expected_columns_and_no_identifying_columns() -> None:
    columns = crash_columns()
    assert set(columns) == EXPECTED_COLUMNS
    for column in columns:
        lower = column.lower()
        assert lower not in {"ip", "email", "name"}
        assert "ip" not in lower
        assert "email" not in lower
        assert "name" not in lower


def test_schema_accepts_a_valid_row() -> None:
    conn = sqlite3.connect(":memory:")
    try:
        conn.executescript(SCHEMA.read_text(encoding="utf-8"))
        conn.execute(
            "INSERT INTO crash (report_id, app_version, os_build, arch, error_code, stack) VALUES (?, ?, ?, ?, ?, ?)",
            (
                "11111111-1111-4111-8111-111111111111",
                "0.2.4",
                "Windows 11",
                "x86_64",
                "code",
                "stack",
            ),
        )
        row = conn.execute("SELECT report_id, received_at FROM crash").fetchone()
        assert row[0] == "11111111-1111-4111-8111-111111111111"
        assert row[1]
    finally:
        conn.close()


def test_wrangler_disables_worker_logs_invocation_logs_and_logpush() -> None:
    config = tomllib.loads(WRANGLER.read_text(encoding="utf-8"))
    assert config["logpush"] is False
    assert config["observability"]["enabled"] is False
    logs = config["observability"]["logs"]
    assert logs["enabled"] is False
    assert logs["invocation_logs"] is False
    assert logs["persist"] is False


def test_privacy_page_exists_and_is_linked_from_the_footer_only() -> None:
    assert PRIVACY.is_file()
    page = PRIVACY.read_text(encoding="utf-8").lower()
    for phrase in (
        "setup checkbox",
        "during setup",
        "in the heffy version that includes crash reports",
        "settings > privacy",
        "what is sent",
        "what is never sent",
        "how to turn it off",
        "how long it is kept",
        "api keys",
        "screen",
        "microphone",
        "text that you type",
        "contents of your files",
        "ip address",
        "transport metadata",
        "does not store it in the crash table",
        "90 days",
        "up to about a day later",
        "cloudflare d1 point-in-time recovery",
        "7 days on the free plan",
        "30 days on the workers paid plan",
        "row id",
        "time the server received it",
        'id="menu"',
        "getelementbyid('navlinks')",
    ):
        assert phrase in page, phrase
    assert "clears any report" not in page
    assert "cannot be tied" not in page

    index = INDEX.read_text(encoding="utf-8")
    parser = AnchorCollector()
    parser.feed(index)
    privacy_links = [(href, inside_footer) for href, inside_footer in parser.anchors if resolves_to_privacy(href)]
    assert len(privacy_links) == 1
    assert privacy_links[0][1] is True
