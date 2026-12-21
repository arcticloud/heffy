"""Connection settings for the safety core: proxy rules, environment
isolation, TLS roots and redirect settings."""

from __future__ import annotations

import asyncio
import ssl
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import certifi
import httpx
import pytest

from heffy import net


@pytest.fixture(autouse=True)
def _clean_proxy(monkeypatch, tmp_path):
    monkeypatch.setattr(net, "_proxy", "")
    net.ssl_context.cache_clear()
    yield
    net.ssl_context.cache_clear()


# ---------------------------------------------------------------- proxy values
@pytest.mark.parametrize(
    "value, expected",
    [
        ("", ""),
        ("   ", ""),
        (None, ""),
        (" http://127.0.0.1:3128 ", "http://127.0.0.1:3128"),
        ("https://proxy.example.test:8443", "https://proxy.example.test:8443"),
        ("http://proxy.example.test:8080/", "http://proxy.example.test:8080/"),
        ("http://[::1]:3128", "http://[::1]:3128"),
    ],
)
def test_valid_proxy_values_are_accepted(value, expected):
    assert net.check_proxy(value) == expected


@pytest.mark.parametrize(
    "bad",
    [
        "socks5://127.0.0.1:1080",
        "127.0.0.1:3128",
        "http://",
        "http://h:99999",
        "http://h:abc",
        "http://h:1/path",
        "http://h:1?query=1",
        "http://h:1#frag",
        "file:///tmp/x",
    ],
)
def test_invalid_proxy_values_are_refused(bad):
    with pytest.raises(ValueError):
        net.check_proxy(bad)


def test_configure_and_configured_proxy():
    assert net.configured_proxy() == ""
    net.configure("http://127.0.0.1:3128")
    assert net.configured_proxy() == "http://127.0.0.1:3128"
    with pytest.raises(ValueError):
        net.configure("socks5://127.0.0.1:1080")


# ---------------------------------------------------------------- hosts and proxies
@pytest.mark.parametrize(
    "url",
    [
        "https://api.example.test/v1",
        "https://xn--bcher-kva.example/v1",
        "https://bücher.example/v1",
        "https://api.example.test:8443/v1",
        "http://10.0.0.5:11434/v1",
        "http://[2001:db8::1]:8080/v1",
    ],
)
def test_remote_hosts_use_the_configured_proxy(url):
    net.configure("http://127.0.0.1:3128")
    assert net.proxy_for(url) == "http://127.0.0.1:3128"


@pytest.mark.parametrize(
    "url",
    [
        "http://127.0.0.1:11434/v1",
        "http://127.9.9.9:8080/v1",
        "http://localhost:1234/v1",
        "http://LOCALHOST.:8080/v1",
        "http://[::1]:8080/v1",
        "http://[::ffff:127.0.0.1]:8080/v1",
    ],
)
def test_loopback_hosts_ignore_the_configured_proxy(url):
    net.configure("http://127.0.0.1:3128")
    assert net.proxy_for(url) is None


def test_proxy_for_handles_empty_and_malformed_urls(monkeypatch):
    assert net.proxy_for("") is None
    net.configure("http://127.0.0.1:3128")
    assert net.proxy_for("") == "http://127.0.0.1:3128"
    assert net.proxy_for("http://[broken") == "http://127.0.0.1:3128"
    monkeypatch.setattr("heffy.net.httpx.URL", lambda _url: (_ for _ in ()).throw(httpx.InvalidURL("bad")))
    assert net._loopback("http://127.0.0.1:1") is False


# ---------------------------------------------------------------- environment and TLS
def test_clients_ignore_the_environment_and_keep_certifi_roots(monkeypatch, tmp_path):
    for name, value in {
        "HTTPS_PROXY": "http://203.0.113.7:8080",
        "HTTP_PROXY": "http://203.0.113.7:8080",
        "ALL_PROXY": "http://203.0.113.7:8080",
        "SSL_CERT_FILE": str(tmp_path / "evil.pem"),
        "SSL_CERT_DIR": str(tmp_path),
        "SSLKEYLOGFILE": str(tmp_path / "keys.log"),
    }.items():
        monkeypatch.setenv(name, value)
    (tmp_path / "evil.pem").write_text("", encoding="ascii")

    clients = (net.sync_client("https://api.example.test/v1"), net.async_client("https://api.example.test/v1"))
    try:
        for client in clients:
            assert client.trust_env is False
            assert client._transport._pool._ssl_context is net.ssl_context()
            assert not client._mounts  # no environment proxy mounts
    finally:
        clients[0].close()
        asyncio.run(clients[1].aclose())

    ctx = net.ssl_context()
    assert ctx.verify_mode == ssl.CERT_REQUIRED and ctx.check_hostname is True
    assert ctx.keylog_filename is None and not (tmp_path / "keys.log").exists()
    wanted = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    wanted.load_verify_locations(cafile=certifi.where())
    assert set(ctx.get_ca_certs(binary_form=True)) == set(wanted.get_ca_certs(binary_form=True)) != set()
    for flag in ("VERIFY_X509_STRICT", "VERIFY_X509_PARTIAL_CHAIN"):
        assert ctx.verify_flags & getattr(ssl, flag, 0)
    assert net.ssl_context() is ctx  # cached


def test_clients_add_heffys_proxy_only_for_remote_hosts():
    net.configure("http://127.0.0.1:3128")
    remote = net.sync_client("https://api.example.test/v1")
    local = net.sync_client("http://127.0.0.1:11434/v1")
    try:
        assert remote._mounts
        assert not local._mounts
    finally:
        remote.close()
        local.close()

    async def run():
        c = net.async_client("https://api.example.test/v1")
        try:
            return bool(c._mounts)
        finally:
            await c.aclose()

    assert asyncio.run(run()) is True


def test_empty_url_means_a_remote_host():
    net.configure("http://127.0.0.1:3128")
    c = net.async_client()
    try:
        assert c._mounts
    finally:
        asyncio.run(c.aclose())


@pytest.mark.parametrize("kw", [{"trust_env": True}, {"verify": False}, {"proxy": "http://x:1"}, {"mounts": {}}])
def test_clients_refuse_options_they_set_themselves(kw):
    with pytest.raises(TypeError):
        net.sync_client("https://api.example.test", **kw)
    with pytest.raises(TypeError):
        net.async_client("https://api.example.test", **kw)


def test_follow_redirects_and_other_options_are_passed_through():
    c = net.sync_client("https://api.example.test/v1", follow_redirects=True, timeout=9.0)
    try:
        assert c.follow_redirects is True and c.timeout == httpx.Timeout(9.0)
    finally:
        c.close()

    async def run():
        c = net.async_client("https://api.example.test/v1", follow_redirects=False, timeout=7.0)
        try:
            assert c.follow_redirects is False and c.timeout == httpx.Timeout(7.0)
        finally:
            await c.aclose()

    asyncio.run(run())


def test_a_redirect_on_loopback_is_followed_with_no_proxy():
    seen = []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            seen.append(self.path)
            if self.path == "/start":
                self.send_response(302)
                self.send_header("Location", "/end")
                self.send_header("Content-Length", "0")
                self.end_headers()
            else:
                body = b"ok"
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        def log_message(self, *args):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        base = f"http://127.0.0.1:{server.server_port}"
        net.configure("http://127.0.0.1:9")
        with net.sync_client(base, follow_redirects=True) as client:
            r = client.get(base + "/start")
        assert r.status_code == 200 and r.text == "ok"
        assert seen == ["/start", "/end"]
        server.shutdown()


def test_default_client_rejects_a_cross_origin_redirect_without_a_second_request():
    target_seen = []

    class TargetHandler(BaseHTTPRequestHandler):
        def do_GET(self):
            target_seen.append(self.path)
            self.send_response(200)
            self.send_header("Content-Length", "0")
            self.end_headers()

        def log_message(self, *args):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), TargetHandler) as target:
        threading.Thread(target=target.serve_forever, daemon=True).start()
        target_url = f"http://127.0.0.1:{target.server_port}/target"
        start_seen = []

        class RedirectHandler(BaseHTTPRequestHandler):
            def do_GET(self):
                start_seen.append(self.path)
                self.send_response(302)
                self.send_header("Location", target_url)
                self.send_header("Content-Length", "0")
                self.end_headers()

            def log_message(self, *args):
                pass

        with ThreadingHTTPServer(("127.0.0.1", 0), RedirectHandler) as origin:
            threading.Thread(target=origin.serve_forever, daemon=True).start()
            base = f"http://127.0.0.1:{origin.server_port}"
            with net.sync_client(base) as client:
                assert client.follow_redirects is False
                response = client.get(base + "/start")
            assert response.status_code == 302 and response.headers["location"] == target_url
            assert start_seen == ["/start"] and target_seen == []
            origin.shutdown()
        target.shutdown()


def test_default_async_client_rejects_a_cross_origin_redirected_post():
    target_seen = []

    class TargetHandler(BaseHTTPRequestHandler):
        def do_POST(self):
            self.rfile.read(int(self.headers.get("Content-Length", "0")))
            target_seen.append((self.command, self.path))
            self.send_response(200)
            self.send_header("Content-Length", "0")
            self.end_headers()

        def log_message(self, *args):
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), TargetHandler) as target:
        threading.Thread(target=target.serve_forever, daemon=True).start()
        target_url = f"http://127.0.0.1:{target.server_port}/target"
        start_seen = []

        class RedirectHandler(BaseHTTPRequestHandler):
            def do_POST(self):
                self.rfile.read(int(self.headers.get("Content-Length", "0")))
                start_seen.append((self.command, self.path))
                self.send_response(307)
                self.send_header("Location", target_url)
                self.send_header("Content-Length", "0")
                self.end_headers()

            def log_message(self, *args):
                pass

        with ThreadingHTTPServer(("127.0.0.1", 0), RedirectHandler) as origin:
            threading.Thread(target=origin.serve_forever, daemon=True).start()
            base = f"http://127.0.0.1:{origin.server_port}"

            async def send():
                async with net.async_client(base) as client:
                    assert client.follow_redirects is False
                    response = await client.post(base + "/start", content=b"payload")
                    return response.status_code, response.headers.get("location")

            status, location = asyncio.run(send())
            assert status == 307 and location == target_url
            assert start_seen == [("POST", "/start")] and target_seen == []
            origin.shutdown()
        target.shutdown()


# ---------------------------------------------------------------- loopback clients
def test_loopback_client_accepts_only_the_local_model_origin():
    transport = httpx.MockTransport(lambda request: httpx.Response(200, json={}))
    for url in ("http://127.0.0.1:9000/v1", "http://127.0.0.1:1"):
        c = net.loopback_client(url, transport=transport)
        assert c.trust_env is False and c._mounts == {}
        asyncio.run(c.aclose())
    for url in ("http://localhost:9000/v1", "https://127.0.0.1:9000/v1", "http://[::1]:9000/v1", ""):
        with pytest.raises(ValueError):
            net.loopback_client(url, transport=transport)
    for kw in ({"trust_env": True}, {"verify": False}, {"proxy": "http://x:1"}, {"mounts": {}}):
        with pytest.raises(TypeError):
            net.loopback_client("http://127.0.0.1:9000", transport=transport, **kw)
    with pytest.raises(TypeError):
        net.loopback_client("http://127.0.0.1:9000", transport=transport, follow_redirects=True, verify=False)


def test_websocket_options_follow_the_same_rules():
    net.configure("http://127.0.0.1:3128")
    remote = net.ws_options("wss://api.example.test/v1/realtime")
    assert remote["proxy"] == "http://127.0.0.1:3128" and remote["ssl"] is net.ssl_context()
    local = net.ws_options("ws://127.0.0.1:8770/ws")
    assert local == {"proxy": None, "ssl": None}
    plain = net.ws_options("ws://api.example.test/v1")
    assert plain == {"proxy": "http://127.0.0.1:3128", "ssl": None}
    puny = net.ws_options("wss://xn--bcher-kva.example/ws")
    assert puny["proxy"] == "http://127.0.0.1:3128" and puny["ssl"] is net.ssl_context()
