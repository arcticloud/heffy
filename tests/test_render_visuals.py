"""The visual render script, its Make target and the docs CI job."""

from __future__ import annotations

import importlib.util
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "render_visuals.py"
CI = ROOT / ".github" / "workflows" / "ci.yml"


def load_script():
    spec = importlib.util.spec_from_file_location("render_visuals", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_every_diagram_maps_to_an_existing_asset_name():
    module = load_script()
    diagrams = sorted((ROOT / "docs" / "diagrams").glob("*.html"))
    assert diagrams, "expected at least one diagram source"
    targets = module.render_targets()
    assert [source for source, _asset in targets] == diagrams
    for source, asset in targets:
        assert asset == ROOT / "docs" / "assets" / f"heffy-{source.stem}.png"
        assert asset.is_file(), f"missing rendered asset {asset.name} for {source.name}"


def test_without_playwright_it_exits_2_with_install_instructions():
    # -S skips site-packages, so Playwright is absent even on a machine that
    # has the optional visuals extra installed.
    result = subprocess.run(
        [sys.executable, "-S", str(SCRIPT)],
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert result.returncode == 2, (result.stdout, result.stderr)
    output = result.stdout + result.stderr
    assert "playwright" in output.lower()
    assert 'pip install -e ".[visuals]"' in output


def test_ci_workflow_keeps_every_job_and_adds_docs():
    text = CI.read_text(encoding="utf-8")
    jobs_block = text.split("\njobs:\n", 1)[1]
    jobs = re.findall(r"^  ([A-Za-z0-9_-]+):\s*$", jobs_block, re.MULTILINE)
    before = {
        "lint",
        "schema",
        "python",
        "rust",
        "linux-e2e",
        "swift",
        "install",
        "gitleaks",
        "audit",
        "workflows",
        "leak-scan",
        "dependency-review",
        "msi",
    }
    assert len(jobs) == len(set(jobs)), f"duplicate job names: {jobs}"
    assert set(jobs) == before | {"docs"}

    lines = text.splitlines()
    start = lines.index("  docs:")
    docs_lines = []
    for line in lines[start + 1 :]:
        if re.match(r"^  [A-Za-z0-9_-]+:\s*$", line):
            break
        docs_lines.append(line)
    docs_block = "\n".join(docs_lines)
    assert "python site/build.py" in docs_block
    assert "python scripts/check_public_brand.py" in docs_block


def test_makefile_has_a_visuals_target():
    makefile = (ROOT / "Makefile").read_text(encoding="utf-8")
    assert "visuals:" in makefile
    assert "scripts/render_visuals.py" in makefile
