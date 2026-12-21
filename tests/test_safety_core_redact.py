"""Credential scrubbing and safe error text for the safety core.

Every credential in this file is synthetic and built at runtime.
"""

from __future__ import annotations

import json
import urllib.request

import httpx
import pytest

from heffy import net
from heffy import redact as r
from heffy.redact import MARK, error_text, redact, redact_provider_text, scrub_long_tokens


def _token(*parts: str) -> str:
    return "".join(parts)


@pytest.fixture(autouse=True)
def _clean_redaction(monkeypatch):
    """Keep real owner credentials out of every test and any assertion output."""
    monkeypatch.setattr(r, "_extra_envs", set())
    for name in r._secret_env_names():
        monkeypatch.delenv(name, raising=False)
    assert r.configured_secrets() == []
    monkeypatch.setattr(net, "_proxy", "")
    monkeypatch.setattr(urllib.request, "getproxies", lambda: {})


# ---------------------------------------------------------------- known shapes
@pytest.mark.parametrize(
    "body, expected",
    [
        ("Authorization: Bearer " + _token("abc123", "def456"), "Authorization: Bearer " + MARK),
        ("Authorization: Basic " + _token("abc123", "def456"), "Authorization: Basic " + MARK),
        (
            '{"authorization": "Token ' + _token("abc123", "def456") + '"}',
            '{"authorization":' + MARK + '"Token ' + MARK + '"}',
        ),
        ("authorization=ApiKey " + _token("abc123", "def456"), "authorization=ApiKey " + MARK),
        ("Authorization: API-Key " + _token("abc123", "def456"), "Authorization: API-Key " + MARK),
        ("Authorization: OAuth " + _token("abc123", "def456"), "Authorization: OAuth " + MARK),
        ("Authorization: Digest " + _token("abc123", "def456"), "Authorization: Digest " + MARK),
        ("Authorization: Negotiate " + _token("abc123", "def456"), "Authorization: Negotiate " + MARK),
        ("Authorization: Hawk " + _token("abc123", "def456"), "Authorization: Hawk " + MARK),
        ("Authorization: Mutual " + _token("abc123", "def456"), "Authorization: Mutual " + MARK),
        ("Authorization: HOBA " + _token("abc123", "def456"), "Authorization: HOBA " + MARK),
        ("Authorization: MAC " + _token("abc123", "def456"), "Authorization: MAC " + MARK),
        ("Authorization: HMAC " + _token("abc123", "def456"), "Authorization: HMAC " + MARK),
        ("Authorization: AWS4-HMAC-SHA256 " + _token("abc123", "def456"), "Authorization: AWS4-HMAC-SHA256 " + MARK),
        ("Authorization: SCRAM-SHA-256 " + _token("abc123", "def456"), "Authorization: SCRAM-SHA-256 " + MARK),
        ("Authorization: MysteryScheme " + _token("abc123", "def456"), "Authorization: " + MARK),
        ("https://x.test/v1?key=" + _token("querykey", "123456"), "https://x.test/v1?key=" + MARK),
        (
            "https://x.test/v1?api" + "_key=" + _token("querykey", "123456"),
            "https://x.test/v1?api" + "_key=" + MARK,
        ),
        ("https://x.test/v1?apikey=" + _token("querykey", "123456"), "https://x.test/v1?apikey=" + MARK),
        (
            "https://x.test/v1?access_token=" + _token("querykey", "123456"),
            "https://x.test/v1?access_token=" + MARK,
        ),
        ("https://x.test/v1?token=" + _token("querykey", "123456"), "https://x.test/v1?token=" + MARK),
        ("https://x.test/v1?secret=" + _token("querykey", "123456"), "https://x.test/v1?secret=" + MARK),
        ("https://x.test/v1?sig=" + _token("querykey", "123456"), "https://x.test/v1?sig=" + MARK),
        ("https://x.test/v1?signature=" + _token("querykey", "123456"), "https://x.test/v1?signature=" + MARK),
        (
            "https://x.test/v1?x-amz-signature=" + _token("querykey", "123456"),
            "https://x.test/v1?x-amz-signature=" + MARK,
        ),
        (
            "https://x.test/v1?x-amz-security-token=" + _token("querykey", "123456"),
            "https://x.test/v1?x-amz-security-token=" + MARK,
        ),
        (
            "https://x.test/v1?x-amz-credential=" + _token("querykey", "123456"),
            "https://x.test/v1?x-amz-credential=" + MARK,
        ),
        (
            "https://x.test/v1?x-goog-signature=" + _token("querykey", "123456"),
            "https://x.test/v1?x-goog-signature=" + MARK,
        ),
        (
            "https://x.test/v1?x-goog-credential=" + _token("querykey", "123456"),
            "https://x.test/v1?x-goog-credential=" + MARK,
        ),
        ("x-api-key: " + _token("headerkey", "123456"), "x-api-key: " + MARK),
        ("x-goog-api-key: " + _token("headerkey", "123456"), "x-goog-api-key: " + MARK),
        ('"api_key": "' + _token("headerkey", "123456") + '"', '"api_key": "' + MARK + '"'),
        ("access_token=" + _token("headerkey", "123456"), "access_token=" + MARK),
        ("Signature=" + _token("deadbeef", "cafebabe"), "Signature=" + MARK),
        ("AccountKey=" + _token("accountkey", "/+=="), "AccountKey=" + MARK),
        ("SharedAccessKey=" + _token("sharedkey", "123456"), "SharedAccessKey=" + MARK),
        ("SharedAccessSignature=" + _token("sharedsig", "123456"), "SharedAccessSignature=" + MARK),
        (_token("s", "k-", "abcdefgh12345678"), MARK),
        (_token("s", "k-or-v1-", "abcdefgh12345678"), MARK),
        (_token("s", "k-ant-api03-", "abcdefgh12345678"), MARK),
        (_token("xoxb-", "abcdefgh12345678"), MARK),
        (_token("xoxp-", "abcdefgh12345678"), MARK),
        (_token("xoxa-", "abcdefgh12345678"), MARK),
        (_token("xoxo-", "abcdefgh12345678"), MARK),
        (_token("xoxs-", "abcdefgh12345678"), MARK),
        (_token("xoxr-", "abcdefgh12345678"), MARK),
        (_token("vck_", "abcdefgh1234567890"), MARK),
        (_token("AIza", "abcdefghijklmnopqrstuvwxyz123456789"), MARK),
        (
            ".".join(["eyJhbGciOiJIUzI1NiJ9", "eyJzdWIiOiIxMjM0NTY3ODkwIn0", "c2lnbmF0dXJlMTIzNDU2"]),
            MARK,
        ),
    ],
)
def test_every_known_secret_shape_is_scrubbed(body, expected):
    assert redact(body) == expected


# ---------------------------------------------------------------- configured values
def test_configured_and_remembered_env_values_are_scrubbed(monkeypatch):
    first = _token("synthetic", "secret-value-one")
    second = _token("synthetic", "secret-value-two")
    monkeypatch.setenv("MY_PLAIN_KEY", first)
    monkeypatch.setenv("CUSTOM_TOKEN", second)
    monkeypatch.setenv("MY_API_KEY", "short")
    assert set(r._secret_env_names()) >= {"MY_PLAIN_KEY", "CUSTOM_TOKEN", "MY_API_KEY"}
    assert first in r.configured_secrets() and second in r.configured_secrets()
    assert "short" not in r.configured_secrets()  # shorter than the minimum
    out = redact(f"one={first} two={second}")
    assert first not in out and second not in out and out.count(MARK) == 2

    remembered = _token("remembered", "secret-value")
    monkeypatch.setenv("EXPLICIT_NAME", remembered)
    r.remember_env("EXPLICIT_NAME")
    assert redact(f"before {remembered} after") == f"before {MARK} after"
    r.remember_env("")  # ignored
    assert "" not in r._extra_envs


def test_extra_and_prefix_values_keep_the_longest_match():
    short = _token("prefix", "12345")
    long = short + _token("tail", "67890")
    out = redact(f"x {long} y", extra=[short, long, ""])
    assert out == f"x {MARK} y"
    assert redact("", extra=[long]) == ""
    assert redact("no secrets here") == "no secrets here"


# ---------------------------------------------------------------- URLs and proxies
@pytest.mark.parametrize(
    "text, kept",
    [
        ("socks5h://user:pass@127.0.0.1:9", "socks5h://[redacted]@127.0.0.1:9"),
        ("http://u:p@ss/word@proxy.example:3128 done", "http://[redacted]@proxy.example:3128 done"),
        ("https://api.example/v1/models", "https://api.example/v1/models"),
        ("no url here @ all", "no url here @ all"),
    ],
)
def test_url_credentials_are_scrubbed(text, kept):
    assert kept in redact(text)


def test_proxy_passwords_cover_environment_and_configured_proxy(monkeypatch):
    # Built at runtime so no literal looks like a credential.
    raw = _token("proxy", "/pass-one")
    encoded = _token("proxy", "%2Fpass-one")
    other = _token("proxy", "-pass-two")
    monkeypatch.setattr(
        urllib.request,
        "getproxies",
        lambda: {"https": "http://u:" + encoded + "@127.0.0.1:9", "bad": "http://[broken"},
    )
    net.configure("http://me:" + other + "@127.0.0.1:3128")
    values = r.proxy_passwords()
    assert raw in values and encoded in values and other in values
    out = redact(f"raw={raw} encoded={encoded} other={other}")
    assert raw not in out and encoded not in out and other not in out


def test_proxy_passwords_survive_when_system_proxies_fail(monkeypatch):
    def boom():
        raise OSError("no proxy table")

    monkeypatch.setattr(urllib.request, "getproxies", boom)
    assert r.proxy_passwords() == []
    monkeypatch.setattr(urllib.request, "getproxies", lambda: {"socks": "socks5://user@"})
    assert r.proxy_passwords() == []  # no password field


# ---------------------------------------------------------------- long tokens
def test_long_random_tokens_and_masks_are_scrubbed():
    random_piece = _token("abcd1234", "efgh5678")
    masked = _token("gsk_ab12", "****************", "wxyz")
    b64 = _token("Ab3dE5fG7h", "I9jK1lM2nO", "4pQ6rS8tU0", "vW+/=")
    separated = _token("Ab3dE5", "+fG7hI9", "/jK1lM2n", "+O4pQ6rS", "/tU0vW=")
    out = scrub_long_tokens(f"{random_piece} {masked} {b64} {separated}")
    assert random_piece not in out and masked not in out and b64 not in out and separated not in out
    assert out == f"{MARK} {MARK} {MARK} {MARK}"


def test_support_ids_and_ordinary_tokens_are_kept():
    rid = _token("req_", "Ab3dE5fG7hI9")
    gid = _token("gen-", "Ab3dE5fG7hI9")
    trace = "ab3dE5fG7hI9jK1"
    cfray = "8f1a2b3c4d5e6f70-CDG"
    ordinary = "gemini-2.5-flash 123e4567-e89b-12d3-a456-426614174000 /v1beta/models/x"
    text = f"{rid} {gid} trace id: {trace} cf-ray {cfray} {ordinary}"
    out = scrub_long_tokens(text)
    assert rid in out and gid in out and trace in out and cfray in out and ordinary in out
    assert scrub_long_tokens("") == ""


def test_randomness_and_base64_helpers():
    assert not r._looks_random("abcdefghijklmno")  # too short
    assert not r._looks_random("abcdefghijklmnop")  # no digits
    assert not r._looks_random("1234567890123456")  # no letters
    assert not r._looks_random("abcd1234abcd1234")  # too few distinct characters
    assert r._looks_random("abcd1234efgh5678")
    assert not r._looks_base64("/v1beta/models/gemini-2/x")
    assert r._looks_base64(_token("Ab3dE5fG7h", "I9jK1lM2nO", "4pQ6rS8tU0", "vW+/="))


def test_redact_provider_text_combines_both_passes():
    random_piece = _token("abcd1234", "efgh5678")
    key = _token("s", "k-", "abcdefgh12345678")
    out = redact_provider_text(f"{key} {random_piece}")
    assert key not in out and random_piece not in out and out.count(MARK) == 2


def test_redact_stops_at_max_scan():
    assert len(redact("x" * r.MAX_SCAN + "after")) == r.MAX_SCAN
    assert scrub_long_tokens("x" * r.MAX_SCAN + "after") == "x" * r.MAX_SCAN


def test_secret_crossing_max_scan_is_scrubbed_by_redact(monkeypatch):
    """A credential straddling MAX_SCAN must not survive as a visible prefix."""
    secret = _token("scanleak", "0123456789abcdef")
    prefix = secret[: len(secret) // 2]
    monkeypatch.setenv("SAFE_SCAN_API_KEY", secret)

    direct = redact("a" * (r.MAX_SCAN - len(prefix)) + secret + " tail")
    assert prefix not in direct and MARK in direct


def test_secret_crossing_max_scan_is_scrubbed_by_error_text(monkeypatch):
    """error_text() must not leak a credential prefix crossing MAX_SCAN."""
    secret = _token("scanleak", "0123456789abcdef")
    prefix = secret[: len(secret) // 2]
    monkeypatch.setenv("SAFE_SCAN_API_KEY", secret)

    overhead = len("ValueError: ")
    detail = "b" * (r.MAX_SCAN - len(prefix) - overhead) + secret + " tail"
    via_error = error_text(ValueError(detail), limit=r.MAX_SCAN + len(secret) + 10)
    assert prefix not in via_error and MARK in via_error


# ---------------------------------------------------------------- error text
def test_error_text_formats_json_errors_and_plain_exceptions():
    try:
        json.loads("{bad")
    except json.JSONDecodeError as exc:
        out = error_text(exc)
    assert out.startswith("JSONDecodeError: the reply was not valid JSON") and "line" in out
    assert error_text(ValueError("")) == "ValueError"
    assert error_text(ValueError("first\n  second")) == "ValueError: first second"


def test_error_text_keeps_provider_errors_readable():
    from heffy.providers.base import ProviderError

    assert error_text(ProviderError("plain upstream message")) == "plain upstream message"
    assert error_text(ProviderError("")) == "ProviderError"
    assert error_text(ProviderError("has https://h.test/a/b?key=abc12345 now")) == "has https://h.test/… now"


def test_error_text_names_the_host_when_the_error_does_not():
    req = httpx.Request("GET", "https://api.example.test/v1/chat?key=abc12345")
    exc = httpx.ConnectError("connection refused", request=req)

    class BadRequest(Exception):
        @property
        def request(self):
            raise RuntimeError("no request")

    out = error_text(exc)
    assert out.startswith("ConnectError: connection refused (api.example.test)")
    assert "abc12345" not in out
    assert error_text(BadRequest("plain")) == "BadRequest: plain"


def test_error_text_cuts_urls_to_scheme_host_and_port():
    out = error_text(ValueError("GET https://user:pw@api.example.test:8443/v1/models?key=abc12345."))
    assert "https://api.example.test:8443/…" in out
    assert "abc12345" not in out and "user" not in out and "/v1/models" not in out
    assert "[url]" in error_text(ValueError("bad http://[broken/x here"))
    assert "https://a.test/…" in error_text(ValueError("see (https://a.test/x) or https://b.test/y"))


def test_url_end_and_origin_edge_cases():
    def origin(text: str) -> str:
        m = r._URL.search(text)
        assert m is not None
        return r._url_origin(m)

    assert origin("https://h:8443(proxy)") == "https://h:8443(proxy)"
    assert origin("https://h/v1(retry") == "https://h/…(retry"
    assert origin("(https://h/x)") == "https://h/…)"
    assert origin("https://h/x).") == "https://h/…)."
    assert origin("https://h/x/") == "https://h/…"
    assert origin("https://h/path(foo)/x") == "https://h/…"
    assert origin("https://h/x.") == "https://h/…."
    assert origin("https://h") == "https://h"
    assert origin("https://u:p@h/x") == "https://h/…"
    assert origin("https:///x") == "[url]"
    assert origin("https://h:notaport/x") == "[url]"


def test_error_text_respects_limit():
    out = error_text(ValueError("w" * 500), limit=40)
    assert len(out) == 40
