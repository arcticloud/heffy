"""Shared helpers for the UI language-table tests (027-i18n-*)."""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
UI = ROOT / "clients" / "windows-app" / "ui"
RU_DIR = UI / "i18n" / "ru"
APP_JS = UI / "app.js"


def ru_files() -> dict[str, dict[str, str]]:
    """Each table file by its stem, parsed as UTF-8 JSON."""
    return {f.stem: json.loads(f.read_text(encoding="utf-8")) for f in sorted(RU_DIR.glob("*.json"))}


def merged() -> dict[str, str]:
    """All table files merged into one object (later files win on a clash)."""
    out: dict[str, str] = {}
    for table in ru_files().values():
        out.update(table)
    return out


def holes(s: str) -> list[str]:
    """The sorted `{N}` holes of a key or value."""
    return sorted(re.findall(r"\{(\d+)\}", s))


def js_text() -> str:
    """app.js with `\\uXXXX` escapes decoded and `\\'` turned into `'`."""
    text = APP_JS.read_text(encoding="utf-8")
    text = re.sub(r"\\u([0-9a-fA-F]{4})", lambda m: chr(int(m.group(1), 16)), text)
    return text.replace("\\'", "'")


def chunks(key: str) -> list[str]:
    """The fixed pieces of a key, stripped, those of length 3 or more."""
    return [p.strip() for p in re.split(r"\{\d+\}", key) if len(p.strip()) >= 3]


def node_available() -> bool:
    return shutil.which("node") is not None


def run_node(code: str, tmp_path: Path | None = None) -> str:
    """Run `code` with Node from a temporary file and return its stdout."""
    base = Path(tmp_path) if tmp_path is not None else Path(tempfile.mkdtemp(prefix="heffy-i18n-"))
    base.mkdir(parents=True, exist_ok=True)
    script = base / "run_i18n.js"
    script.write_text(code, encoding="utf-8")
    out = subprocess.run(
        ["node", str(script)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=120,
    )
    if out.returncode != 0:
        raise AssertionError(out.stderr or out.stdout)
    return out.stdout


def load_layer_js() -> str:
    """The text of ui/i18n.js."""
    return (UI / "i18n.js").read_text(encoding="utf-8")


def notice_keys() -> set[str]:
    """The table keys the notices task needs, built from NOTICE_TABLE in app.js."""
    js = APP_JS.read_text(encoding="utf-8")
    head = js.index("const NOTICE_TABLE = ") + len("const NOTICE_TABLE = ")
    tail = js.index("\n  ];", head)
    rows = json.loads(js[head:tail] + "]")

    def key(s: str) -> str:
        return re.sub(r"\$(\d+)", lambda m: "{" + str(int(m.group(1)) - 1) + "}", s)

    out: set[str] = set()
    for row in rows:
        text = str(row.get("text", "")).strip()
        label = str(row.get("label", "") or "")
        if text:
            t = key(text)
            if not t.endswith((".", "!", "?")):
                t += "."
            out.add(t)
        if label:
            out.add(key(label))
    return out
