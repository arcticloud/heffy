"""Signed-mirror fallback and error classification for updates (026-L5, issue #13).

The retry/backoff loop itself lives in the Windows app (`update/retry.rs`, with
an injectable clock), so these tests cover the brain's half: a failed primary
download falls back to a mirror the signed manifest lists, every source is
still held to the same SHA-256, size cap and file name, and each refusal
carries the error class the app retries by. A fake HTTP server on 127.0.0.1;
no real network.
"""

from __future__ import annotations

import email.utils
import hashlib
import json
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

import pytest

sys.path.insert(0, str(Path(__file__).parent))

from fake_github import REPO, keygen, keys_json, manifest_for, sign, write_release  # noqa: E402
from heffy import update  # noqa: E402
from heffy.cli import main  # noqa: E402
from heffy.update import Feed, UpdateError  # noqa: E402

DMG = b"fake dmg bytes " * 1000
NAME = "Heffy-macOS.dmg"


class Scripted:
    """A tiny HTTP server: per-path queued responses, then static files."""

    def __init__(self, root: Path):
        self.root = Path(root)
        self.script: dict[str, list] = {}
        self.requests: list[str] = []
        outer = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *a):
                pass

            def do_GET(self):
                outer.requests.append(self.path)
                path = urlsplit(self.path).path
                queue = outer.script.get(self.path) or outer.script.get(path)
                action = queue.pop(0) if queue else ("static", path)
                if action[0] == "drop":
                    self.close_connection = True
                    return
                if action[0] == "sleep":
                    time.sleep(action[1])
                    self._send(action[2])
                    return
                if action[0] == "status":
                    self._send(b"no", code=action[1], headers=action[2] if len(action) > 2 else {})
                    return
                if action[0] == "bytes":
                    self._send(action[1])
                    return
                f = outer._static_file(path)
                if f is None:
                    self._send(b"not found", code=404)
                else:
                    self._send(f.read_bytes())

            def _send(self, body: bytes, code: int = 200, headers: dict | None = None):
                try:
                    self.send_response(code)
                    self.send_header("Content-Type", "application/octet-stream")
                    for k, v in (headers or {}).items():
                        self.send_header(k, v)
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)
                except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
                    pass

        class Quiet(ThreadingHTTPServer):
            def handle_error(self, request, client_address):
                pass

        self.server = Quiet(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.port = self.server.server_address[1]
        self.base = f"http://127.0.0.1:{self.port}"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    def _static_file(self, path: str) -> Path | None:
        if path == f"/api/repos/{REPO}/releases":
            f = self.root / "releases.json"
            return f if f.exists() else None
        prefix = f"/{REPO}/releases/download/"
        if path.startswith(prefix):
            rest = path[len(prefix) :]
            tag, _, name = rest.partition("/")
            f = self.root / tag / name
            return f if "/" not in name and "/" not in tag and f.is_file() else None
        if path.startswith("/mirror/"):
            name = path[len("/mirror/") :]
            f = self.root / "mirror" / name
            return f if "/" not in name and f.is_file() else None
        return None

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *exc):
        self.server.shutdown()
        self.server.server_close()


@pytest.fixture(autouse=True)
def _normal_user(monkeypatch):
    # The CLI tests run as the shell's user; an elevated shell is refused by
    # design, so pretend to be a normal account just for these tests.
    from heffy import home

    monkeypatch.setattr(home, "require_normal_user", lambda: None)


@pytest.fixture
def key(tmp_path):
    priv, pub = keygen()
    keys = tmp_path / "keys.json"
    keys.write_text(keys_json(pub))
    return priv, keys


@pytest.fixture
def server(tmp_path):
    d = tmp_path / "feed"
    d.mkdir()
    with Scripted(d) as s:
        yield s


def feed(server: Scripted, keys: Path) -> Feed:
    return Feed.loopback(server.base, keys_file=keys)


def release(server: Scripted, priv: bytes, mirrors: list[str] | None = None):
    m = manifest_for("0.3.0", {"macos-arm64": DMG})
    if mirrors is not None:
        m["mirrors"] = mirrors
    raw = (json.dumps(m, indent=2) + "\n").encode()
    sig = sign(priv, raw)
    d = write_release(server.root, "0.3.0", {"macos-arm64": DMG}, priv, manifest=raw, signature=sig)
    return d, raw, sig


# -------------------------------------------------------------------- mirrors
def test_mirror_used_when_the_primary_fails(server, key, tmp_path):
    priv, keys = key
    mirror_url = f"{server.base}/mirror/{NAME}"
    release(server, priv, mirrors=[mirror_url])
    (server.root / "mirror").mkdir()
    (server.root / "mirror" / NAME).write_bytes(DMG)
    primary = f"/{REPO}/releases/download/v0.3.0/{NAME}"
    server.script[primary] = [("status", 503)]
    out_dir = tmp_path / "dl"
    out = update.download("0.2.0", out_dir, "macos-arm64", feed(server, keys), keep_manifest=True)
    assert out["status"] == "downloaded"
    assert (out_dir / NAME).read_bytes() == DMG
    assert server.requests.count(primary) == 1
    assert server.requests.count(f"/mirror/{NAME}") == 1
    # The same signature and hash still gate what the mirror sent.
    verified = update.verify("0.2.0", out_dir, "macos-arm64", feed(server, keys))
    assert verified["status"] == "verified"
    assert verified["asset"]["sha256"] == hashlib.sha256(DMG).hexdigest()


def test_tampered_file_on_the_mirror_is_rejected(server, key, tmp_path):
    priv, keys = key
    mirror_url = f"{server.base}/mirror/{NAME}"
    release(server, priv, mirrors=[mirror_url])
    (server.root / "mirror").mkdir()
    (server.root / "mirror" / NAME).write_bytes(DMG[:-1] + b"X")  # same size, other bytes
    primary = f"/{REPO}/releases/download/v0.3.0/{NAME}"
    server.script[primary] = [("status", 503)]
    out_dir = tmp_path / "dl"
    with pytest.raises(UpdateError, match="SHA-256") as e:
        update.download("0.2.0", out_dir, "macos-arm64", feed(server, keys))
    assert e.value.kind == "hash_mismatch"
    assert server.requests.count(f"/mirror/{NAME}") == 1, "a bad mirror is not tried again"
    assert list(out_dir.iterdir()) == [], "the tampered file is not kept"


def test_a_tampered_primary_stops_before_the_mirror(server, key, tmp_path):
    """Wrong bytes are refused at once: no later source is tried, so a hash
    mismatch can never be overwritten by a later source's network error and
    turned into a retriable failure."""
    priv, keys = key
    mirror_url = f"{server.base}/mirror/{NAME}"
    release(server, priv, mirrors=[mirror_url])
    (server.root / "mirror").mkdir()
    (server.root / "mirror" / NAME).write_bytes(DMG)  # the mirror is fine
    d, _, _ = release(server, priv)
    (d / NAME).write_bytes(DMG[:-1] + b"X")  # the primary serves other bytes
    out_dir = tmp_path / "dl"
    with pytest.raises(UpdateError, match="SHA-256") as e:
        update.download("0.2.0", out_dir, "macos-arm64", feed(server, keys))
    assert e.value.kind == "hash_mismatch"
    assert server.requests.count(f"/mirror/{NAME}") == 0, "the good mirror is never contacted"
    assert list(out_dir.iterdir()) == []


def test_mirror_on_another_host_is_not_contacted(server, key, tmp_path):
    priv, keys = key
    release(server, priv, mirrors=["https://evil.example/Heffy-macOS.dmg"])
    # The primary works, so the disallowed mirror is simply skipped.
    out = update.download("0.2.0", tmp_path / "dl", "macos-arm64", feed(server, keys))
    assert out["status"] == "downloaded"
    assert all(r.startswith(("/api/", "/arcticloud/heffy/")) for r in server.requests)
    # With the primary failing, the refusal is returned and the mirror never fetched.
    server.script[f"/{REPO}/releases/download/v0.3.0/{NAME}"] = [("status", 503)]
    with pytest.raises(UpdateError, match="GitHub answered 503"):
        update.download("0.2.0", tmp_path / "dl2", "macos-arm64", feed(server, keys))


def test_mirror_with_wrong_file_name_is_skipped(server, key, tmp_path):
    priv, keys = key
    release(server, priv, mirrors=[f"{server.base}/mirror/other-name.dmg"])
    (server.root / "mirror").mkdir()
    (server.root / "mirror" / "other-name.dmg").write_bytes(DMG)
    primary = f"/{REPO}/releases/download/v0.3.0/{NAME}"
    server.script[primary] = [("status", 503)]
    with pytest.raises(UpdateError, match="GitHub answered 503"):
        update.download("0.2.0", tmp_path / "dl", "macos-arm64", feed(server, keys))
    assert server.requests.count("/mirror/other-name.dmg") == 0


def test_mirrors_are_part_of_the_signed_manifest(server, key):
    priv, keys = key
    m = manifest_for("0.3.0", {"macos-arm64": DMG})
    m["mirrors"] = [f"{server.base}/mirror/{NAME}"]
    raw = (json.dumps(m) + "\n").encode()
    d = write_release(server.root, "0.3.0", {"macos-arm64": DMG}, priv, manifest=raw, signature=sign(priv, raw))
    # Change the mirrors after signing: the signature no longer holds.
    tampered = (json.dumps({**m, "mirrors": [f"{server.base}/mirror/evil.dmg"]}) + "\n").encode()
    (d / update.MANIFEST_NAME).write_bytes(tampered)
    with pytest.raises(UpdateError, match="not signed") as e:
        update.check("0.2.0", "macos-arm64", feed(server, keys))
    assert e.value.kind == "bad_signature"
    assert server.requests.count(f"/mirror/{NAME}") == 0


def test_manifest_mirrors_are_validated_strictly():
    base = manifest_for("0.3.0", {"macos-arm64": DMG})
    for bad in [
        "https://mirror.example/x.dmg",
        ["ftp://mirror.example/Heffy-macOS.dmg"],
        ["https://user:pw@mirror.example/Heffy-macOS.dmg"],
        ["https://mirror.example/Heffy-macOS.dmg with space"],
        [f"https://mirror.example/{i}.dmg" for i in range(update.MAX_MIRRORS + 1)],
        [1],
    ]:
        with pytest.raises(UpdateError, match="manifest is not valid"):
            update.parse_manifest((json.dumps({**base, "mirrors": bad}) + "\n").encode())
    ok = update.parse_manifest(
        (json.dumps({**base, "mirrors": ["https://mirror.example/Heffy-macOS.dmg"]}) + "\n").encode()
    )
    assert ok.mirrors == ["https://mirror.example/Heffy-macOS.dmg"]
    assert update.parse_manifest((json.dumps(base) + "\n").encode()).mirrors == []


# ----------------------------------------------------------- error classes
def test_hash_and_size_mismatch_are_classified_and_not_retried(server, key, tmp_path):
    priv, keys = key
    d, _, _ = release(server, priv)
    asset = f"/{REPO}/releases/download/v0.3.0/{NAME}"
    (d / NAME).write_bytes(DMG[:-1] + b"X")  # same size, other bytes
    with pytest.raises(UpdateError, match="SHA-256") as e:
        update.download("0.2.0", tmp_path / "dl", "macos-arm64", feed(server, keys))
    assert e.value.kind == "hash_mismatch"
    assert server.requests.count(asset) == 1, "a content failure is never retried"
    assert list((tmp_path / "dl").iterdir()) == []
    (d / NAME).write_bytes(DMG + b"more")
    with pytest.raises(UpdateError, match="larger than the signed manifest") as e:
        update.download("0.2.0", tmp_path / "dl2", "macos-arm64", feed(server, keys))
    assert e.value.kind == "size_mismatch"
    assert server.requests.count(asset) == 2
    assert list((tmp_path / "dl2").iterdir()) == []


def test_a_rate_limit_carries_its_class_and_retry_after(server, key, tmp_path):
    priv, keys = key
    release(server, priv)
    asset = f"/{REPO}/releases/download/v0.3.0/{NAME}"
    server.script[asset] = [("status", 429, {"Retry-After": "3"})]
    with pytest.raises(UpdateError) as e:
        update.download("0.2.0", tmp_path / "dl", "macos-arm64", feed(server, keys))
    assert e.value.kind == "rate_limited"
    assert e.value.retry_after == 3.0
    assert server.requests.count(asset) == 1


def test_cli_error_surfaces_retry_after_for_the_app(server, key, monkeypatch, capsys):
    from heffy import home

    priv, keys = key
    release(server, priv)
    api = f"/api/repos/{REPO}/releases?per_page=20"
    server.script[api] = [("status", 429, {"Retry-After": "45"})]
    monkeypatch.setenv(update.TEST_FEED_ENV, server.base)
    monkeypatch.setenv(update.TEST_KEYS_ENV, str(keys))
    # This shell runs elevated; the CLI's normal-user guard is not what is
    # under test, so it is neutralised for this one check.
    monkeypatch.setattr(home, "require_normal_user", lambda: None)
    assert main(["update", "check", "--json", "--current", "0.2.0", "--platform", "macos-arm64"]) == 1
    out = json.loads(capsys.readouterr().out)
    assert out["status"] == "error" and "limiting requests" in out["error"]
    assert out["error_class"] == "rate_limited", "the class the app retries by"
    assert out["retry_after"] == 45


def test_cli_error_surfaces_the_class_for_the_app(server, key, monkeypatch, capsys):
    """The app retries by the brain's error class, so it travels in the CLI's
    answer: an HTTP 400 is bad_manifest, never a retriable server error."""
    from heffy import home

    priv, keys = key
    release(server, priv)
    api = f"/api/repos/{REPO}/releases?per_page=20"
    server.script[api] = [("status", 400)]
    monkeypatch.setenv(update.TEST_FEED_ENV, server.base)
    monkeypatch.setenv(update.TEST_KEYS_ENV, str(keys))
    monkeypatch.setattr(home, "require_normal_user", lambda: None)
    assert main(["update", "check", "--json", "--current", "0.2.0", "--platform", "macos-arm64"]) == 1
    out = json.loads(capsys.readouterr().out)
    assert out["error_class"] == "bad_manifest"
    assert out["status"] == "error"


# ------------------------------------- fix round 2: sticky classes, exact deadline
def test_a_400_from_the_primary_is_sticky_over_a_mirror_503(server, key, tmp_path):
    """A non-retryable class from any source ends mirror fallback at once: a
    later mirror's transient failure never replaces the source's 400."""
    priv, keys = key
    mirror_url = f"{server.base}/mirror/{NAME}"
    release(server, priv, mirrors=[mirror_url])
    (server.root / "mirror").mkdir()
    (server.root / "mirror" / NAME).write_bytes(DMG)
    primary = f"/{REPO}/releases/download/v0.3.0/{NAME}"
    server.script[primary] = [("status", 400)]
    server.script[f"/mirror/{NAME}"] = [("status", 503)]
    with pytest.raises(UpdateError, match="GitHub answered 400") as e:
        update.download("0.2.0", tmp_path / "dl", "macos-arm64", feed(server, keys))
    assert e.value.kind == "bad_manifest"
    assert e.value.retry_after is None
    assert server.requests.count(primary) == 1
    assert server.requests.count(f"/mirror/{NAME}") == 0, "the mirror is never tried after a 400"


def test_a_400_from_a_mirror_stops_before_a_later_good_mirror(server, key, tmp_path):
    """A non-transient class from a mirror is sticky too: a later source is
    never tried, so an already terminal failure cannot become transient."""
    priv, keys = key
    mirror1 = f"{server.base}/mirror/{NAME}"
    mirror2 = f"{server.base}/mirror2/{NAME}"
    release(server, priv, mirrors=[mirror1, mirror2])
    (server.root / "mirror").mkdir()
    (server.root / "mirror" / NAME).write_bytes(DMG)
    primary = f"/{REPO}/releases/download/v0.3.0/{NAME}"
    server.script[primary] = [("status", 503)]
    server.script[f"/mirror/{NAME}"] = [("status", 400)]
    server.script[f"/mirror2/{NAME}"] = [("bytes", DMG)]
    with pytest.raises(UpdateError, match="GitHub answered 400") as e:
        update.download("0.2.0", tmp_path / "dl", "macos-arm64", feed(server, keys))
    assert e.value.kind == "bad_manifest"
    assert server.requests.count(primary) == 1
    assert server.requests.count(f"/mirror/{NAME}") == 1
    assert server.requests.count(f"/mirror2/{NAME}") == 0


def test_cli_source_400_then_mirror_503_stays_a_terminal_bad_manifest(server, key, monkeypatch, capsys, tmp_path):
    """End to end through the production CLI: a 400 from the first source
    followed by a 503 from the mirror surfaces `bad_manifest`, so the app's
    worker does not retry the source that answered 400."""
    from heffy import home

    priv, keys = key
    mirror_url = f"{server.base}/mirror/{NAME}"
    release(server, priv, mirrors=[mirror_url])
    (server.root / "mirror").mkdir()
    (server.root / "mirror" / NAME).write_bytes(DMG)
    primary = f"/{REPO}/releases/download/v0.3.0/{NAME}"
    server.script[primary] = [("status", 400)]
    server.script[f"/mirror/{NAME}"] = [("status", 503)]
    monkeypatch.setenv(update.TEST_FEED_ENV, server.base)
    monkeypatch.setenv(update.TEST_KEYS_ENV, str(keys))
    monkeypatch.setattr(home, "require_normal_user", lambda: None)
    code = main(
        [
            "update",
            "download",
            "--json",
            "--to",
            str(tmp_path / "dl"),
            "--current",
            "0.2.0",
            "--platform",
            "macos-arm64",
        ]
    )
    assert code == 1
    out = json.loads(capsys.readouterr().out)
    assert out["status"] == "error"
    assert out["error_class"] == "bad_manifest"
    assert "GitHub answered 400" in out["error"]
    assert "retry_after" not in out
    assert server.requests.count(primary) == 1
    assert server.requests.count(f"/mirror/{NAME}") == 0


def test_retry_after_keeps_exact_seconds_and_rounds_http_dates_up(monkeypatch):
    now = 1_700_000_000.4
    monkeypatch.setattr(update.time, "time", lambda: now)
    assert update._parse_retry_after("1.5") == 1.5, "delta-seconds are kept exactly"
    assert update._parse_retry_after("45") == 45.0
    assert update._parse_retry_after(email.utils.formatdate(1_700_000_003, usegmt=True)) == 3.0
    assert update._parse_retry_after(email.utils.formatdate(1_700_000_001, usegmt=True)) == 1.0
    assert update._parse_retry_after(email.utils.formatdate(1_699_999_999, usegmt=True)) is None
    assert update._parse_retry_after(None) is None
    assert update._parse_retry_after("not a date") is None


def test_cli_keeps_the_exact_fractional_retry_after(server, key, monkeypatch, capsys):
    from heffy import home

    priv, keys = key
    release(server, priv)
    api = f"/api/repos/{REPO}/releases?per_page=20"
    server.script[api] = [("status", 429, {"Retry-After": "1.5"})]
    monkeypatch.setenv(update.TEST_FEED_ENV, server.base)
    monkeypatch.setenv(update.TEST_KEYS_ENV, str(keys))
    monkeypatch.setattr(home, "require_normal_user", lambda: None)
    assert main(["update", "check", "--json", "--current", "0.2.0", "--platform", "macos-arm64"]) == 1
    out = json.loads(capsys.readouterr().out)
    assert out["error_class"] == "rate_limited"
    assert out["retry_after"] == 1.5, "the exact deadline is not rounded to whole seconds"


@pytest.mark.parametrize(
    ("primary", "mirror", "expected", "kind"),
    [
        (("status", 429, {"Retry-After": "45"}), ("status", 503, {"Retry-After": "5"}), 45.0, "rate_limited"),
        (("status", 503, {"Retry-After": "5"}), ("status", 429, {"Retry-After": "45"}), 45.0, "rate_limited"),
        (("status", 429, {"Retry-After": "45"}), ("status", 503), 45.0, "rate_limited"),
        (("status", 429, {"Retry-After": "10"}), ("status", 429, {"Retry-After": "3"}), 10.0, "rate_limited"),
    ],
)
def test_the_latest_retry_after_deadline_wins_across_sources(server, key, tmp_path, primary, mirror, expected, kind):
    priv, keys = key
    mirror_url = f"{server.base}/mirror/{NAME}"
    release(server, priv, mirrors=[mirror_url])
    (server.root / "mirror").mkdir()
    (server.root / "mirror" / NAME).write_bytes(DMG)
    primary_path = f"/{REPO}/releases/download/v0.3.0/{NAME}"
    server.script[primary_path] = [primary]
    server.script[f"/mirror/{NAME}"] = [mirror]
    with pytest.raises(UpdateError) as e:
        update.download("0.2.0", tmp_path / "dl", "macos-arm64", feed(server, keys))
    assert e.value.kind == kind
    assert e.value.retry_after == expected, "an earlier source's later deadline is not discarded"
    assert server.requests.count(primary_path) == 1
    assert server.requests.count(f"/mirror/{NAME}") == 1
