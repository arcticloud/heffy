#!/usr/bin/env python3
"""Small checks of the CI gate (make ci) that no off-the-shelf tool does. Stdlib only.

    python3 scripts/ci/gate.py pins [--out FILE]   every Python dependency is pinned exactly;
                                                   writes them (markers dropped) for pip-audit
    python3 scripts/ci/gate.py leaks               no machine paths or personal emails in tracked text files
    python3 scripts/ci/gate.py conflicts           no merge conflict markers in any tracked text file
    python3 scripts/ci/gate.py workflows           workflow policy: no pull_request_target, actions
                                                   pinned by commit, read-only token by default,
                                                   a timeout on every job, no continue-on-error

Exit code 0 when the check passes, 1 with one line per problem otherwise.
"""

from __future__ import annotations

import argparse
import hashlib
import re
import string
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent


# ---------------------------------------------------------------- pins
PIN = re.compile(r"^([A-Za-z0-9][A-Za-z0-9._-]*)(\[[^\]]*\])?==([A-Za-z0-9.+!-]+)$")


def pins(out: Path | None) -> list[str]:
    """Every requirement in pyproject.toml (runtime, build and every extra) must be `name==version`."""
    data = tomllib.loads((ROOT / "pyproject.toml").read_text())
    reqs = list(data["project"].get("dependencies", []))
    for extra in data["project"].get("optional-dependencies", {}).values():
        reqs += extra
    reqs += data.get("build-system", {}).get("requires", [])
    problems, lines = [], []
    for req in reqs:
        spec = req.split(";", 1)[0].strip()
        m = PIN.match(spec.replace(" ", ""))
        if not m:
            problems.append(f"pyproject.toml: not pinned to an exact version: {req}")
            continue
        line = f"{m.group(1)}=={m.group(3)}"
        if line not in lines:
            lines.append(line)
    if out and not problems:
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text("".join(line + "\n" for line in sorted(lines, key=str.lower)))
    return problems


# ---------------------------------------------------------------- leaks
# A home folder of a real machine, and an email that is not a placeholder or
# a GitHub noreply address. The same rules the public tree is exported under.
MACHINE_PATH = re.compile(
    r"/Users/(?!Shared\b)[A-Za-z0-9._-]+|/home/[a-z][a-z0-9._-]+|[A-Z]:\\{1,2}Users\\{1,2}(?!runneradmin\b)\w+"
)
EMAIL_OK = re.compile(r"@(example\.(com|org|net)|users\.noreply\.github\.com)$")
EMAIL_LOCAL_CHARS = frozenset(string.ascii_letters + string.digits + "._%+-")
EMAIL_DOMAIN_CHARS = frozenset(string.ascii_letters + string.digits + ".-")
SKIP_DIRS = ("docs/",)  # the website: generated from a template the export already scanned

# Exact reviewed lines whose two patterns above are known placeholders or public
# contact lines (test fixtures and the published sponsor address). The key is
# path:line and the value is a SHA-256 prefix of the stripped line: a moved line
# or changed text is reported again. Patterns are never relaxed.
LEAK_ALLOW: dict[str, str] = {
    "README.md:249": "37ba5369a74a23cd",
    "clients/brain/gate/tests/fixtures/gate_cases.json:124290": "e6c24a8b76d138fd",
    "clients/core/src/open.rs:836": "0a798f56b1b324e2",
    "clients/windows-app/src/brainhost.rs:1652": "3c4f1733b36a999e",
    "clients/windows-app/src/brainhost.rs:1824": "2768d14fd13a6d36",
    "clients/windows-app/src/brainhost.rs:2081": "6e656dd5313a63a9",
    "clients/windows-app/src/brainhost.rs:2083": "949dce105242479d",
    "clients/windows-app/src/brainhost.rs:2084": "e38de3f425a1c16b",
    "clients/windows-app/src/brainhost.rs:2085": "5933b314667372ab",
    "clients/windows-app/src/brainhost.rs:2086": "57ef36b2f0c0952d",
    "clients/windows-app/src/brainhost.rs:2087": "17e9d42dd6f55564",
    "clients/windows-app/src/brainhost.rs:2091": "c6f708c52ceb3e30",
    "clients/windows-app/src/brainhost.rs:2129": "0b51ad9d2dafb032",
    "clients/windows-app/src/controller/applog.rs:211": "4ef6a127b7322f0d",
    "clients/windows-app/src/controller/connect.rs:363": "233acf76c45cd4c6",
    "clients/windows-app/src/controller/diag.rs:81": "eb548f7a51477133",
    "clients/windows-app/src/controller/diag.rs:87": "0e40faa69768c49e",
    "clients/windows-app/src/controller/platform.rs:299": "93dc3e619e5189d4",
    "clients/windows-app/src/controller/speech.rs:670": "2522309e2aaf2756",
    "clients/windows-app/src/controller/speech.rs:675": "624ac90a19d6f82f",
    "clients/windows-app/src/controller/speech.rs:679": "ee34fcdfd619ded9",
    "clients/windows-app/src/controller/speech.rs:682": "0c895904fe9321d3",
    "clients/windows-app/src/controller/speech.rs:777": "c037ea6d4e2fd23d",
    "clients/windows-app/src/controller/tests.rs:4264": "233acf76c45cd4c6",
    "clients/windows-app/src/controller/tests.rs:5368": "7c7c519c2e5fb12c",
    "clients/windows-app/src/controller/update_tests.rs:253": "638c51bd9647b806",
    "clients/windows-app/src/crash_report.rs:2602": "01f8876e4113540a",
    "clients/windows-app/src/crash_report.rs:2628": "f27c74dca73ace0b",
    "clients/windows-app/src/crash_report.rs:2630": "347bf52261f3f82b",
    "clients/windows-app/src/crash_report.rs:2631": "ce86369d341633d1",
    "clients/windows-app/src/crash_report.rs:2671": "9ebd7816ca1f3f50",
    "clients/windows-app/src/crash_report.rs:2744": "47741777549d8107",
    "clients/windows-app/src/crash_report.rs:2748": "6a74715623772294",
    "clients/windows-app/src/diag_export/tests.rs:123": "cd4ea19244e5f2b4",
    "clients/windows-app/src/diag_export/tests.rs:147": "8190e7ef30d0645a",
    "clients/windows-app/src/diag_export/tests.rs:94": "766c1cacc3f6f2d2",
    "clients/windows-app/src/ui/page.rs:1710": "94631966e60d465a",
    "clients/windows-app/src/update/mod.rs:1766": "8b47bcff87b7adfa",
    "clients/windows-app/src/update/mod.rs:1775": "8ebc1d166eda6f8b",
    "clients/windows-app/src/update/tests.rs:228": "466e476108cb9468",
    "clients/windows-app/src/update/tests.rs:236": "8b47bcff87b7adfa",
    "clients/windows-app/src/update/tests.rs:300": "ccf22ad39dfbe6a8",
    "clients/windows-app/src/update/tests.rs:302": "829f7fa95d1f431d",
    "clients/windows-app/src/update/tests.rs:304": "d5711824d0cb0a71",
    "clients/windows-app/src/update/tests.rs:355": "6895735c85510d0e",
    "clients/windows-app/src/update/tests.rs:395": "829f7fa95d1f431d",
    "clients/windows-app/src/update/tests.rs:85": "7461c710e1009d34",
    "clients/windows-app/src/update/tests.rs:88": "51e348454cf6f194",
    "clients/windows/src/agent.rs:631": "159b032b75638753",
    "clients/windows/src/agent.rs:720": "2cbfd0a1d3f309d2",
    "clients/windows/src/agent.rs:757": "2cbfd0a1d3f309d2",
    "clients/windows/src/agent.rs:761": "4a2a7ba1693ff770",
    "clients/windows/src/agent.rs:765": "4ae9682970d8596b",
    "clients/windows/src/agent.rs:769": "4ae9682970d8596b",
    "clients/windows/src/agent.rs:777": "0a24d859aa25966f",
    "clients/windows/src/agent.rs:785": "0a24d859aa25966f",
    "clients/windows/src/agent.rs:790": "34400e4f27ab9522",
    "clients/windows/src/agent.rs:793": "4ae9682970d8596b",
    "clients/windows/src/agent.rs:797": "4ae9682970d8596b",
    "clients/windows/src/agent.rs:823": "2cbfd0a1d3f309d2",
    "clients/windows/src/agent.rs:827": "0ede802e2c5b636c",
    "clients/windows/src/agent.rs:830": "82538c37f0eb0949",
    "clients/windows/src/agent.rs:831": "d41a0f4bcbbeffaa",
    "clients/windows/src/agent.rs:834": "d7f9bfad8d78c407",
    "clients/windows/src/agent.rs:839": "751d39fc5efd027b",
    "clients/windows/src/agent.rs:863": "c064d818b920c78c",
    "clients/windows/src/agent.rs:867": "20e0e32fccc9f602",
    "clients/windows/src/agent.rs:870": "1a80706e38b0e1e9",
    "clients/windows/src/agent.rs:871": "1efd2074c261239e",
    "clients/windows/src/agent.rs:872": "1b6a91179da37563",
    "clients/windows/src/agent.rs:885": "792a30c1adba185b",
    "clients/windows/src/agent.rs:888": "4775230cd1d75dcd",
    "clients/windows/src/agent.rs:892": "27288bbb7e073a26",
    "clients/windows/src/datadir.rs:270": "f547f3a3f424f169",
    "clients/windows/src/datadir.rs:271": "b000eb2daecbfaa2",
    "clients/windows/src/datadir.rs:277": "f547f3a3f424f169",
    "clients/windows/src/datadir.rs:278": "1b9d410d92807249",
    "clients/windows/src/datadir.rs:279": "60bfdb69a0d41849",
    "clients/windows/src/datadir.rs:285": "8b42c19692fe0f39",
    "clients/windows/src/datadir.rs:286": "edd9447ba403dc23",
    "clients/windows/src/datadir.rs:287": "c4efa8bfe7213d58",
    "clients/windows/src/datadir.rs:296": "3b9e0a12794e60d5",
    "clients/windows/src/datadir.rs:298": "dbd69504350a2d63",
    "clients/windows/src/datadir.rs:299": "0a69f6d122c0f086",
    "clients/windows/src/datadir.rs:300": "548c12a78f6a5d3d",
    "clients/windows/src/datadir.rs:305": "3cd950cf31b193cf",
    "clients/windows/src/datadir.rs:306": "c1e8202dc3a3a325",
    "clients/windows/src/datadir.rs:307": "fed6683784285f47",
    "clients/windows/src/datadir.rs:320": "3cd950cf31b193cf",
    "clients/windows/src/datadir.rs:321": "e538f39e63a80b99",
    "clients/windows/src/datadir.rs:322": "4becef5e77bb6ef5",
    "clients/windows/src/datadir.rs:323": "85ad40829fbdc391",
    "clients/windows/src/datadir.rs:324": "aff53700b7bfcf85",
    "clients/windows/src/datadir.rs:325": "5d6e8ea68f89481a",
    "clients/windows/src/datadir.rs:326": "3da898128ff476c5",
    "clients/windows/src/datadir.rs:327": "ec0dfb1090271a27",
    "clients/windows/src/datadir.rs:332": "a3c00bdd319047d9",
    "clients/windows/src/datadir.rs:333": "50b32890d191a12e",
    "clients/windows/src/datadir.rs:334": "fed6683784285f47",
    "clients/windows/src/datadir.rs:335": "60faf06fc6324e96",
    "clients/windows/src/datadir.rs:372": "3b9e0a12794e60d5",
    "clients/windows/src/datadir.rs:373": "5f65cdda4803dd94",
    "clients/windows/src/datadir.rs:393": "d9e7b30fdfa2f4be",
    "clients/windows/src/datadir.rs:394": "d348f2013f219180",
    "clients/windows/src/datadir.rs:397": "3c2188bd7a445fc9",
    "clients/windows/src/datadir.rs:398": "a960d0e7a8ff0177",
    "clients/windows/src/datadir.rs:410": "a619ca4688f9c1ba",
    "clients/windows/src/datadir.rs:413": "e4a95d04fdfa5f7f",
    "clients/windows/src/datadir.rs:414": "39feed6f33ce6e47",
    "clients/windows/src/datadir.rs:416": "09b076f542439d4d",
    "clients/windows/src/datadir.rs:417": "a619ca4688f9c1ba",
    "clients/windows/src/datadir.rs:419": "b8098dd40a78ed35",
    "clients/windows/src/datadir.rs:423": "61c1c496fc27b713",
    "clients/windows/src/open.rs:1003": "1e7828aac7b9bd51",
    "clients/windows/src/open.rs:665": "95c19b7688e87fca",
    "clients/windows/src/open.rs:670": "853fa9d6f54d4c2f",
    "clients/windows/src/open.rs:727": "95c19b7688e87fca",
    "clients/windows/src/open.rs:732": "853fa9d6f54d4c2f",
    "clients/windows/src/open.rs:903": "1e7828aac7b9bd51",
    "clients/windows/src/trust.rs:464": "dfad323fd787fdd4",
    "clients/windows/src/uia.rs:468": "211615043aba05eb",
    "clients/windows/src/winlist.rs:503": "344bd44f05df34a7",
    "site/index.html:389": "7ec7c219b3933e6e",
    "site/index.html:490": "d7143d56ce4e2c4a",
    "tests/fixtures/rulezero/requests.jsonl:205": "7767df86e6642cd2",
    "tests/fixtures/update-windows/downloaded.json:1": "fc346224d76be9a9",
    "tests/fixtures/update-windows/verified.json:1": "0703b730c76393af",
    "tests/test_app_brain_user_config.py:126": "e4d4014c05924c24",
    "tests/test_app_brain_user_config.py:21": "2e71d49e85d23084",
    "tests/test_app_brain_user_config.py:89": "e4d4014c05924c24",
    "tests/test_confirm_detail.py:45": "dcbf518970fa9a37",
    "tests/test_connect.py:220": "b88a23ccb6014d21",
    "tests/test_diagnostics_export.py:347": "5806236fb0539b41",
    "tests/test_diagnostics_export.py:348": "10482414c85051ec",
    "tests/test_gate_confirm_readable.py:129": "0a7d215a2bbbaea5",
    "tests/test_gate_url_payload.py:276": "0e6048d1a646486f",
    "tests/test_gate_url_payload.py:71": "f0c9adaa0e8db4a8",
    "tests/test_gate_url_payload.py:75": "633348706ebb537a",
    "tests/test_install_ps1.py:494": "65a87ca9b88877bb",
    "tests/test_launch_every_language.py:46": "17d3e2cb0a477ee5",
    "tests/test_open_launch.py:379": "17d3e2cb0a477ee5",
    "tests/test_release_sign_manifest.py:547": "90424e6060d434f6",
    "tests/test_safety_core_redact.py:155": "1686e5f92e4c4bc6",
    "tests/test_safety_core_redact.py:293": "a6f009c1a2b4b132",
    "tests/test_stt_services.py:115": "cdb1378efb80fb0e",
    "tests/test_update_retry.py:262": "73068208b03eb4c9",
    "tests/test_update_windows.py:102": "b1689b76d83e8b7b",
    "tests/test_voice_latency_report.py:317": "04cfa0297f7600d5",
    "tests/test_voice_latency_report.py:347": "7ab798b8328c2d00",
    "tests/test_voice_latency_report.py:55": "c103503e8b7fc03e",
}


def line_digest(line: str) -> str:
    return hashlib.sha256(line.strip().encode("utf-8")).hexdigest()[:16]


def find_emails(line: str) -> list[str]:
    """Find email-like strings with one linear scan of the line.

    Around each "@" the local part expands left over [A-Za-z0-9._%+-] and the
    domain expands right over [A-Za-z0-9.-]. The domain needs a dot and a
    2+ letter TLD. Each character is visited at most twice, so a 1 MB line
    finishes quickly.
    """
    matches = []
    size = len(line)
    at = line.find("@")
    while at != -1:
        start = at
        while start > 0 and line[start - 1] in EMAIL_LOCAL_CHARS:
            start -= 1
        end = at + 1
        while end < size and line[end] in EMAIL_DOMAIN_CHARS:
            end += 1
        if start < at and end > at + 1:
            domain = line[at + 1 : end].rstrip(".")
            dot = domain.rfind(".")
            if dot > 0 and not domain.startswith(".") and ".." not in domain:
                tld = domain[dot + 1 :]
                if len(tld) >= 2 and tld.isalpha():
                    matches.append(line[start:end])
        at = line.find("@", at + 1)
    return matches


def tracked_text_files(skip: tuple[str, ...] = SKIP_DIRS) -> list[Path]:
    res = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, check=True, capture_output=True)
    files = []
    for rel in res.stdout.decode().split("\0"):
        if not rel or (skip and rel.startswith(skip)):
            continue
        p = ROOT / rel
        if p.is_file() and not p.is_symlink():
            files.append(p)
    return files


def leaks() -> list[str]:
    problems = []
    for p in tracked_text_files():
        try:
            text = p.read_bytes().decode("utf-8")
        except UnicodeDecodeError:
            continue  # binary
        rel = p.relative_to(ROOT)
        for i, line in enumerate(text.splitlines(), start=1):
            allowed = LEAK_ALLOW.get(f"{rel.as_posix()}:{i}")
            if allowed is not None and allowed == line_digest(line):
                continue
            if ("Users" in line or "/home/" in line) and MACHINE_PATH.search(line):
                problems.append(f"{rel}:{i}: machine path: {line.strip()[:160]}")
            if "@" in line:
                for email in find_emails(line):
                    if not EMAIL_OK.search(email):
                        problems.append(f"{rel}:{i}: email: {line.strip()[:160]}")
    return problems


# ---------------------------------------------------------------- conflicts
# The lines git writes around a conflict: `<<<<<<< ours`, `||||||| base`
# (diff3) and `>>>>>>> theirs`, at the start of a line. A bare `=======` is
# not flagged on its own: Markdown and reStructuredText underline headings
# with it, and it never appears without the other two.
CONFLICT_MARKER = re.compile(r"^(<{7}|\|{7}|>{7})(?: |$)")


def conflict_problems(text: str, rel: str) -> list[str]:
    return [
        f"{rel}:{i}: merge conflict marker: {line.strip()[:80]}"
        for i, line in enumerate(text.splitlines(), start=1)
        if CONFLICT_MARKER.match(line)
    ]


def conflicts() -> list[str]:
    """Every tracked text file, the website under docs/ included."""
    problems = []
    for p in tracked_text_files(skip=()):
        try:
            text = p.read_bytes().decode("utf-8")
        except UnicodeDecodeError:
            continue  # binary
        problems += conflict_problems(text, str(p.relative_to(ROOT)))
    return problems


# ---------------------------------------------------------------- workflows
USES = re.compile(r"^\s*(?:-\s+)?uses:\s*['\"]?([^'\"\s#]+)")
PINNED = re.compile(r"^[\w.-]+/[\w./-]+@[0-9a-f]{40}$")
TOP_KEY = re.compile(r"^([A-Za-z_][\w-]*):")
JOB_KEY = re.compile(r"^  ([A-Za-z_][\w-]*)\s*:(?:\s*(?:#.*)?)$")
READ_ONLY = re.compile(r"^permissions:\s*(\{\s*\}|read-all)?\s*$")


def workflow_problems(path: Path) -> list[str]:
    rel = path.relative_to(ROOT)
    lines = path.read_text().splitlines()
    problems = []
    top_perms: list[str] | None = None
    jobs: dict[str, list[str]] = {}
    section, job = None, None
    for i, line in enumerate(lines, start=1):
        if line.strip().startswith("#") or not line.strip():
            continue
        if "pull_request_target" in line:
            problems.append(f"{rel}:{i}: pull_request_target is not allowed")
        if re.match(r"^\s*continue-on-error:", line):
            problems.append(f"{rel}:{i}: continue-on-error is not allowed (skip the one test instead)")
        m = USES.match(line)
        if m and not m.group(1).startswith("./") and not PINNED.match(m.group(1)):
            problems.append(f"{rel}:{i}: action not pinned by full commit SHA: {m.group(1)}")
        top = TOP_KEY.match(line)
        if top:
            section, job = top.group(1), None
            if section == "permissions":
                top_perms = [line]
            continue
        if section == "permissions" and top_perms is not None:
            top_perms.append(line)
        if section == "jobs":
            jm = JOB_KEY.match(line)
            if jm:
                job = jm.group(1)
                jobs[job] = []
            elif job:
                jobs[job].append(line)
    if top_perms is None:
        problems.append(f"{rel}: no top-level permissions (want contents: read or {{}})")
    else:
        head = top_perms[0]
        body = [l.strip() for l in top_perms[1:]]
        if not (READ_ONLY.match(head) and (body == [] or all(re.fullmatch(r"[\w-]+:\s*(read|none)", b) for b in body))):
            problems.append(f"{rel}: top-level permissions must be read-only: {' '.join([head.strip(), *body])}")
    for name, body in jobs.items():
        if not any(re.match(r"^    timeout-minutes:\s*\d+", l) for l in body):
            problems.append(f"{rel}: job {name} has no timeout-minutes")
    return problems


def workflows() -> list[str]:
    files = sorted((ROOT / ".github" / "workflows").glob("*.y*ml"))
    if not files:
        return ["no workflows found in .github/workflows"]
    problems = []
    for f in files:
        problems += workflow_problems(f)
    return problems


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("pins")
    p.add_argument("--out", type=Path)
    sub.add_parser("leaks")
    sub.add_parser("conflicts")
    sub.add_parser("workflows")
    args = ap.parse_args(argv)
    if args.cmd == "pins":
        problems = pins(args.out)
    elif args.cmd == "leaks":
        problems = leaks()
    elif args.cmd == "conflicts":
        problems = conflicts()
    else:
        problems = workflows()
    for line in problems:
        print(line)
    print(f"{args.cmd}: " + ("ok" if not problems else f"{len(problems)} problem(s)"))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
