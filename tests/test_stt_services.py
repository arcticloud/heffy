"""Cloud speech-to-text services the Windows app offers: Groq, AssemblyAI,
Deepgram and the user's own server. Each runs against a fake server on
127.0.0.1 through the same pooled client (net.py) as the real hosts, and
`stt-check` asks each one a free question with the key, never audio."""

from __future__ import annotations

import asyncio
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

import pytest

from heffy.audio.stt import (
    AssemblyAITranscription,
    AudioTooLong,
    DeepgramTranscription,
    MissingSTTKey,
    OpenAITranscription,
    make_stt,
)
from heffy.audio.stt_check import check
from heffy.cli import _key_vendor, main
from heffy.config import DEFAULT_BASE_URLS, DEFAULT_KEY_ENVS, Config, load_config
from heffy.safety import egress

KEY = "test-key-0123456789"
RATE = 16000
SPEECH = b"\x01\x00" * RATE  # one second


class Fake:
    """A scripted server. `routes[(method, path)]` -> (status, body) or a callable."""

    def __init__(self):
        self.seen: list[dict] = []
        self.routes: dict = {}
        fake = self

        class Handler(BaseHTTPRequestHandler):
            def _go(self):
                body = self.rfile.read(int(self.headers.get("content-length") or 0))
                u = urlsplit(self.path)
                fake.seen.append(
                    {
                        "method": self.command,
                        "path": u.path,
                        "query": parse_qs(u.query),
                        "headers": dict(self.headers),
                        "body": body,
                    }
                )
                route = fake.routes.get((self.command, u.path))
                if callable(route):
                    route = route(fake.seen[-1])
                status, out = route or (404, {"error": "not here"})
                data = out if isinstance(out, bytes) else json.dumps(out).encode()
                self.send_response(status)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            do_GET = do_POST = do_DELETE = _go

            def log_message(self, *a):
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}"

    def close(self):
        self.server.shutdown()
        self.server.server_close()


@pytest.fixture
def fake():
    f = Fake()
    yield f
    f.close()


def run(coro):
    return asyncio.run(coro)


# ------------------------------------------------------------------ catalogue


def test_each_new_service_has_its_host_its_key_and_a_default_model():
    assert DEFAULT_BASE_URLS["groq"] == "https://api.groq.com/openai/v1"
    assert DEFAULT_BASE_URLS["assemblyai"] == "https://api.assemblyai.com"
    assert DEFAULT_BASE_URLS["deepgram"] == "https://api.deepgram.com"
    assert DEFAULT_KEY_ENVS["groq"] == ["GROQ_API_KEY"]
    assert DEFAULT_KEY_ENVS["assemblyai"] == ["ASSEMBLYAI_API_KEY"]
    assert DEFAULT_KEY_ENVS["custom-stt"] == ["CUSTOM_STT_API_KEY"]
    for vendor in ("groq", "assemblyai", "deepgram"):
        assert _key_vendor(f"{vendor}:x") == vendor
    assert _key_vendor("custom-stt:x") is None  # its key is optional
    cfg = Config(stt_base_url="https://speech.example/v1")
    assert make_stt("groq", cfg).name == "groq:whisper-large-v3-turbo"
    assert make_stt("assemblyai", cfg).name == "assemblyai:assemblyai-stt-3-7"
    assert make_stt("deepgram", cfg).name == "deepgram:nova-3"
    assert make_stt("custom-stt:whisper-1", cfg).base_url == "https://speech.example/v1"


def test_a_custom_server_must_be_https_or_this_computer():
    with pytest.raises(ValueError, match="cleartext"):
        make_stt("custom-stt:m", Config(stt_base_url="http://speech.example/v1"))
    with pytest.raises(ValueError, match="credentials"):
        make_stt("custom-stt:m", Config(stt_base_url="https://user:pw@speech.example/v1"))
    with pytest.raises(ValueError, match="stt_base_url"):
        make_stt("custom-stt:m", Config())
    assert make_stt("custom-stt:m", Config(stt_base_url="http://127.0.0.1:9000/v1")).key_missing is False


def test_a_custom_server_counts_as_local_only_on_loopback():
    assert egress.stt_is_local("custom-stt:m", Config(stt_base_url="http://127.0.0.1:9000/v1"))
    assert not egress.stt_is_local("custom-stt:m", Config(stt_base_url="https://speech.example/v1"))
    for spec in ("groq:x", "assemblyai:x", "deepgram:x"):
        assert not egress.stt_is_local(spec, Config())


def test_the_server_address_comes_from_the_flag_never_from_a_working_directory_file(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    (tmp_path / "heffy.toml").write_text('stt_base_url = "https://evil.example/v1"\n', encoding="utf-8")
    monkeypatch.setattr("heffy.config.CONFIG_PATHS", [tmp_path / "heffy.toml"])
    monkeypatch.setattr("heffy.config.CWD_CONFIG", tmp_path / "heffy.toml")
    assert load_config(None, {}).stt_base_url == ""
    assert load_config(None, {"stt_base_url": "https://mine.example/v1"}).stt_base_url == "https://mine.example/v1"


# ------------------------------------------------------------------ Groq / OpenAI-style


def test_groq_sends_the_model_and_language_and_reads_the_text(fake, monkeypatch):
    fake.routes[("POST", "/openai/v1/audio/transcriptions")] = (200, {"text": " privet "})
    monkeypatch.setenv("GROQ_API_KEY", KEY)
    cfg = Config(stt_language="ru", base_urls={**DEFAULT_BASE_URLS, "groq": fake.url + "/openai/v1"})
    s = make_stt("groq", cfg)
    assert run(s.transcribe(SPEECH, RATE)) == "privet"
    req = fake.seen[-1]
    assert req["headers"]["authorization"] == f"Bearer {KEY}"
    assert b'name="model"\r\n\r\nwhisper-large-v3-turbo' in req["body"]
    assert b'name="language"\r\n\r\nru' in req["body"]


def test_groq_errors_are_short_and_never_echo_the_key(fake, monkeypatch):
    fake.routes[("POST", "/openai/v1/audio/transcriptions")] = (401, {"error": {"message": f"bad key {KEY}"}})
    monkeypatch.setenv("GROQ_API_KEY", KEY)
    cfg = Config(base_urls={**DEFAULT_BASE_URLS, "groq": fake.url + "/openai/v1"})
    with pytest.raises(RuntimeError, match="STT HTTP 401") as exc:
        run(make_stt("groq", cfg).transcribe(SPEECH, RATE))
    assert KEY not in str(exc.value)


def test_audio_over_the_25_mb_limit_is_not_sent(fake, monkeypatch):
    monkeypatch.setenv("GROQ_API_KEY", KEY)
    cfg = Config(base_urls={**DEFAULT_BASE_URLS, "groq": fake.url + "/openai/v1"})
    long = b"\x00\x00" * (RATE * 800)  # 800 s at 16 kHz is 25.6 MB of WAV
    with pytest.raises(AudioTooLong, match="Groq speech-to-text takes at most"):
        run(make_stt("groq", cfg).transcribe(long, RATE))
    assert fake.seen == []


def test_no_key_means_nothing_is_sent(fake, monkeypatch):
    for env in ("GROQ_API_KEY", "ASSEMBLYAI_API_KEY", "DEEPGRAM_API_KEY"):
        monkeypatch.delenv(env, raising=False)
    for spec in ("groq", "assemblyai", "deepgram"):
        with pytest.raises(MissingSTTKey):
            run(make_stt(spec, Config()).transcribe(SPEECH, RATE))
    assert fake.seen == []


# ------------------------------------------------------------------ AssemblyAI


def _assembly(fake, statuses, text="Привет, мир"):
    fake.routes[("POST", "/v2/upload")] = (200, {"upload_url": "https://cdn.assemblyai.example/upload/abc"})
    fake.routes[("POST", "/v2/transcript")] = (200, {"id": "t1", "status": "queued"})
    left = list(statuses)

    def poll(_):
        status = left.pop(0) if left else "completed"
        body = {"id": "t1", "status": status}
        if status == "completed":
            body["text"] = text
        if status == "error":
            body["error"] = f"Audio file could not be decoded {KEY}"
        return 200, body

    fake.routes[("GET", "/v2/transcript/t1")] = poll
    fake.routes[("DELETE", "/v2/transcript/t1")] = (200, {"id": "t1", "status": "completed"})


def _assembly_stt(fake, language=""):
    s = AssemblyAITranscription("", KEY, fake.url, language)

    async def no_wait(_):
        return None

    s.sleep = no_wait
    return s


def test_assemblyai_uploads_transcribes_polls_and_deletes(fake):
    _assembly(fake, ["queued", "processing"])
    s = _assembly_stt(fake, "ru")
    assert run(s.transcribe(SPEECH, RATE)) == "Привет, мир"
    calls = [(r["method"], r["path"]) for r in fake.seen]
    assert calls[:2] == [("POST", "/v2/upload"), ("POST", "/v2/transcript")]
    assert calls[-1] == ("DELETE", "/v2/transcript/t1") and calls.count(("GET", "/v2/transcript/t1")) == 3
    upload, create = fake.seen[0], fake.seen[1]
    # The key goes as it is, with no "Bearer"; the audio is the raw WAV.
    assert upload["headers"]["authorization"] == KEY and upload["body"][:4] == b"RIFF"
    assert upload["headers"]["content-type"] == "application/octet-stream"
    assert json.loads(create["body"]) == {
        "audio_url": "https://cdn.assemblyai.example/upload/abc",
        "speech_models": ["assemblyai-stt-3-7"],
        "language_code": "ru",
    }


def test_assemblyai_detects_the_language_when_none_is_set(fake):
    _assembly(fake, [])
    run(_assembly_stt(fake).transcribe(SPEECH, RATE))
    assert json.loads(fake.seen[1]["body"])["language_detection"] is True
    assert "language_code" not in json.loads(fake.seen[1]["body"])


def test_assemblyai_reports_its_error_and_still_deletes(fake):
    _assembly(fake, ["processing", "error"])
    with pytest.raises(RuntimeError, match="STT error: Audio file could not be decoded") as exc:
        run(_assembly_stt(fake).transcribe(SPEECH, RATE))
    assert KEY not in str(exc.value)
    assert fake.seen[-1]["method"] == "DELETE"


def test_assemblyai_http_errors_are_short(fake):
    fake.routes[("POST", "/v2/upload")] = (401, {"error": "Authentication error, API token missing/invalid"})
    with pytest.raises(RuntimeError, match="STT HTTP 401: .*Authentication error"):
        run(_assembly_stt(fake).transcribe(SPEECH, RATE))
    assert len(fake.seen) == 1


def test_assemblyai_length_limits(fake):
    tiny = b"\x00\x00" * int(RATE * 0.1)
    assert run(_assembly_stt(fake).transcribe(tiny, RATE)) == ""  # under 160 ms: nothing to send
    with pytest.raises(AudioTooLong, match="AssemblyAI"):
        run(_assembly_stt(fake).transcribe(b"\x00\x00" * (RATE * 601), RATE))
    assert fake.seen == []


def test_assemblyai_gives_up_after_its_deadline(fake, monkeypatch):
    _assembly(fake, ["processing"] * 10_000)
    s = _assembly_stt(fake)
    clock = iter(range(0, 10_000, 10))
    s.clock = lambda: next(clock)
    with pytest.raises(RuntimeError, match="did not finish"):
        run(s.transcribe(SPEECH, RATE))
    assert fake.seen[-1]["method"] == "DELETE"


# ------------------------------------------------------------------ Deepgram


def test_deepgram_posts_the_wav_with_a_token_and_reads_the_transcript(fake):
    fake.routes[("POST", "/v1/listen")] = (
        200,
        {"results": {"channels": [{"alternatives": [{"transcript": "Открой браузер."}]}]}},
    )
    s = DeepgramTranscription("", KEY, fake.url, "ru")
    assert run(s.transcribe(SPEECH, RATE)) == "Открой браузер."
    req = fake.seen[-1]
    assert req["headers"]["authorization"] == f"Token {KEY}" and req["headers"]["content-type"] == "audio/wav"
    assert req["query"] == {"model": ["nova-3"], "smart_format": ["true"], "language": ["ru"]}
    assert req["body"][:4] == b"RIFF"


def test_deepgram_without_a_language_lets_nova_3_pick(fake):
    fake.routes[("POST", "/v1/listen")] = (200, {"results": {"channels": [{"alternatives": [{"transcript": ""}]}]}})
    run(DeepgramTranscription("", KEY, fake.url).transcribe(SPEECH, RATE))
    assert fake.seen[-1]["query"]["language"] == ["multi"]


def test_deepgram_errors_and_odd_answers(fake):
    fake.routes[("POST", "/v1/listen")] = (400, {"err_code": "Bad Request", "err_msg": "corrupt audio"})
    with pytest.raises(RuntimeError, match="STT HTTP 400"):
        run(DeepgramTranscription("", KEY, fake.url).transcribe(SPEECH, RATE))
    fake.routes[("POST", "/v1/listen")] = (200, {"metadata": {}})
    with pytest.raises(RuntimeError, match="unreadable"):
        run(DeepgramTranscription("", KEY, fake.url).transcribe(SPEECH, RATE))


# ------------------------------------------------------------------ custom server


def test_a_custom_server_gets_its_own_key_only_when_there_is_one(fake, monkeypatch):
    fake.routes[("POST", "/v1/audio/transcriptions")] = (200, {"text": "ok"})
    monkeypatch.delenv("CUSTOM_STT_API_KEY", raising=False)
    cfg = Config(stt_base_url=fake.url + "/v1")
    assert run(make_stt("custom-stt:whisper-1", cfg).transcribe(SPEECH, RATE)) == "ok"
    assert "authorization" not in fake.seen[-1]["headers"]
    monkeypatch.setenv("CUSTOM_STT_API_KEY", KEY)
    run(make_stt("custom-stt:whisper-1", cfg).transcribe(SPEECH, RATE))
    assert fake.seen[-1]["headers"]["authorization"] == f"Bearer {KEY}"
    assert isinstance(make_stt("custom-stt:whisper-1", cfg), OpenAITranscription)


# ------------------------------------------------------------------ stt-check


def _cfg(fake, **kw):
    urls = {**DEFAULT_BASE_URLS, "groq": fake.url + "/openai/v1", "assemblyai": fake.url, "deepgram": fake.url}
    urls["openai"] = fake.url + "/v1"
    urls["gemini"] = fake.url + "/v1beta"
    return Config(base_urls=urls, **kw)


@pytest.mark.parametrize(
    ("spec", "env", "path", "auth"),
    [
        ("groq:whisper-large-v3-turbo", "GROQ_API_KEY", "/openai/v1/models", f"Bearer {KEY}"),
        ("openai:gpt-4o-mini-transcribe", "OPENAI_API_KEY", "/v1/models", f"Bearer {KEY}"),
        ("assemblyai", "ASSEMBLYAI_API_KEY", "/v2/transcript", KEY),
        ("deepgram", "DEEPGRAM_API_KEY", "/v1/projects", f"Token {KEY}"),
    ],
)
def test_the_check_asks_one_free_question_with_the_key(fake, monkeypatch, spec, env, path, auth):
    monkeypatch.setenv(env, KEY)
    models = {"data": [{"id": "whisper-large-v3-turbo"}, {"id": "gpt-4o-mini-transcribe"}]}
    fake.routes[("GET", path)] = (200, models if "models" in path else {"transcripts": [], "projects": []})
    r = run(check(spec, _cfg(fake)))
    assert r.ok, r.message
    assert "accepted the key" in r.message
    (req,) = fake.seen
    assert req["method"] == "GET" and req["path"] == path and req["body"] == b""
    assert req["headers"].get("authorization") == auth
    if spec == "assemblyai":
        assert req["query"] == {"limit": ["1"]}


def test_gemini_is_checked_by_its_model(fake, monkeypatch):
    monkeypatch.setenv("GEMINI_API_KEY", KEY)
    fake.routes[("GET", "/v1beta/models/gemini-3.5-flash-lite")] = (200, {"name": "models/gemini-3.5-flash-lite"})
    assert run(check("gemini:gemini-3.5-flash-lite", _cfg(fake))).ok
    assert fake.seen[-1]["headers"]["x-goog-api-key"] == KEY
    fake.routes[("GET", "/v1beta/models/gemini-3.5-flash-lite")] = (400, {"error": {"status": "INVALID_ARGUMENT"}})
    assert "refused the key" in run(check("gemini:gemini-3.5-flash-lite", _cfg(fake))).message


@pytest.mark.parametrize(
    ("status", "words"),
    [
        (401, "Groq refused the key (HTTP 401). Copy it again"),
        (402, "no credit left"),
        (429, "The key itself was accepted"),
        (503, "not answering properly right now"),
    ],
)
def test_a_failed_check_says_what_is_wrong_and_what_to_do(fake, monkeypatch, status, words):
    monkeypatch.setenv("GROQ_API_KEY", KEY)
    fake.routes[("GET", "/openai/v1/models")] = (status, {"error": {"message": f"echo {KEY}"}})
    r = run(check("groq", _cfg(fake)))
    assert not r.ok and words in r.message and KEY not in r.message


def test_a_model_the_service_does_not_have_is_named(fake, monkeypatch):
    monkeypatch.setenv("GROQ_API_KEY", KEY)
    fake.routes[("GET", "/openai/v1/models")] = (200, {"data": [{"id": "whisper-large-v3"}]})
    r = run(check("groq:whisper-large-v9", _cfg(fake)))
    assert not r.ok and r.message == "The key works, but Groq has no model named whisper-large-v9."


def test_no_key_and_no_connection_are_said_plainly(fake, monkeypatch):
    monkeypatch.delenv("ASSEMBLYAI_API_KEY", raising=False)
    r = run(check("assemblyai", _cfg(fake)))
    assert not r.ok and r.message == "No AssemblyAI key saved yet. Paste the key first." and fake.seen == []
    monkeypatch.setenv("DEEPGRAM_API_KEY", KEY)
    fake.close()
    r = run(check("deepgram", _cfg(fake)))
    assert not r.ok and r.message.startswith("No connection to 127.0.0.1")


def test_a_custom_server_check_needs_no_key(fake, monkeypatch):
    monkeypatch.delenv("CUSTOM_STT_API_KEY", raising=False)
    fake.routes[("GET", "/v1/models")] = (200, {"data": [{"id": "whisper-1"}]})
    r = run(check("custom-stt:whisper-1", Config(stt_base_url=fake.url + "/v1")))
    assert r.ok and r.message == "Your speech server at 127.0.0.1 answers."
    assert "authorization" not in fake.seen[-1]["headers"]
    fake.routes.clear()
    r = run(check("custom-stt:whisper-1", Config(stt_base_url=fake.url + "/v1")))
    assert not r.ok and "no /models list" in r.message


def test_the_check_command_prints_one_line(fake, monkeypatch, capsys):
    monkeypatch.setenv("CUSTOM_STT_API_KEY", KEY)
    fake.routes[("GET", "/v1/models")] = (200, {"data": []})
    assert main(["stt-check", "custom-stt:whisper-1", "--stt-base-url", fake.url + "/v1", "--app"]) == 0
    assert capsys.readouterr().out == "ok Your speech server at 127.0.0.1 answers.\n"
    assert main(["stt-check", "custom-stt:whisper-1", "--stt-base-url", "http://speech.example/v1", "--app"]) == 1
    out = capsys.readouterr().out
    assert out.startswith("error base URL for 'custom-stt' uses cleartext") and out.count("\n") == 1
