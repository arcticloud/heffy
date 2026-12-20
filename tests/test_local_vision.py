"""Keep it on this PC: the vision model Heffy runs itself (local_vision.py,
providers/local_vision.py, `heffy offline`).

No real model and no network: downloads come from httpx.MockTransport, the
runner is tests/fake_llama_server.py started as our own child process.
"""

import asyncio
import hashlib
import io
import json
import os
import socket
import sys
import threading
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import httpx
import pytest

from heffy import cli, local_vision as lv
from heffy.brain.prompt import system_prompt
from heffy.config import Config
from heffy.providers import get_provider
from heffy.providers import local_vision as lvp
from heffy.providers.base import ProviderError
from heffy.safety import egress
from heffy.types import Frame, Message

pytestmark = pytest.mark.skipif(sys.platform != "win32", reason="the runner and the TCP-table check are Windows only")

FAKE = Path(__file__).with_name("fake_llama_server.py")
PYTHON = getattr(sys, "_base_executable", sys.executable)  # the real python.exe, not the venv's launcher


def pinned(name: str, data: bytes, url: str = "") -> lv.Pinned:
    return lv.Pinned(
        name, url or f"https://huggingface.co/x/resolve/abc/{name}", len(data), hashlib.sha256(data).hexdigest()
    )


class Files:
    """A MockTransport host serving `files` (url -> bytes), with Range."""

    def __init__(self, files: dict[str, bytes], ranges: bool = True):
        self.files, self.ranges, self.requests = files, ranges, []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        self.requests.append(request)
        data = self.files.get(str(request.url))
        if data is None:
            return httpx.Response(404)
        rng = request.headers.get("range")
        if rng and self.ranges:
            start = int(rng.split("=")[1].split("-")[0])
            if start >= len(data):
                return httpx.Response(416)
            return httpx.Response(
                206, content=data[start:], headers={"content-range": f"bytes {start}-{len(data) - 1}/{len(data)}"}
            )
        return httpx.Response(200, content=data)


def pins(files: dict[str, bytes]) -> dict[str, tuple[int, str]]:
    return {name: (len(data), hashlib.sha256(data).hexdigest()) for name, data in files.items()}


def client(files: Files) -> httpx.Client:
    return lv.download_client(httpx.MockTransport(files))


# --- downloads ---------------------------------------------------------------


def test_a_download_is_named_only_after_its_hash_matched(tmp_path):
    data = b"model" * 1000
    item = pinned("m.gguf", data)
    seen = []
    lv.fetch(client(Files({item.url: data})), item, tmp_path / "m.gguf", seen.append)
    assert (tmp_path / "m.gguf").read_bytes() == data
    assert not (tmp_path / "m.gguf.part").exists()
    assert seen[-1] == len(data)


def test_a_stopped_download_continues_where_it_stopped(tmp_path):
    data = bytes(range(256)) * 400
    item = pinned("m.gguf", data)
    (tmp_path / "m.gguf.part").write_bytes(data[:30000])
    files = Files({item.url: data})
    lv.fetch(client(files), item, tmp_path / "m.gguf")
    assert (tmp_path / "m.gguf").read_bytes() == data
    assert files.requests[0].headers["range"] == "bytes=30000-"


def test_a_server_that_ignores_the_range_starts_the_file_over(tmp_path):
    data = b"abc" * 5000
    item = pinned("m.gguf", data)
    (tmp_path / "m.gguf.part").write_bytes(data[:100])
    lv.fetch(client(Files({item.url: data}, ranges=False)), item, tmp_path / "m.gguf")
    assert (tmp_path / "m.gguf").read_bytes() == data


def test_a_bad_partial_file_is_fetched_again_and_a_bad_download_is_deleted(tmp_path):
    data = b"good" * 3000
    item = pinned("m.gguf", data)
    (tmp_path / "m.gguf.part").write_bytes(b"evil" * 100)  # wrong bytes: hash fails, one clean retry
    lv.fetch(client(Files({item.url: data})), item, tmp_path / "m.gguf")
    assert (tmp_path / "m.gguf").read_bytes() == data

    with pytest.raises(lv.LocalVisionError, match="not the expected one"):
        lv.fetch(client(Files({item.url: b"bad!" * 3000})), item, tmp_path / "other.gguf")
    assert not (tmp_path / "other.gguf").exists() and not (tmp_path / "other.gguf.part").exists()


@pytest.mark.parametrize(
    "url, ok",
    [
        ("https://github.com/ggml-org/llama.cpp/releases/download/b1/x.zip", True),
        ("https://release-assets.githubusercontent.com/github-production-release-asset/1/2", True),
        ("https://huggingface.co/Qwen/x/resolve/abc/m.gguf", True),
        ("https://us.aws.cdn.hf.co/xet-bridge-us/abc", True),
        ("https://cdn-lfs.huggingface.co/x", True),
        ("http://huggingface.co/x", False),  # never cleartext
        ("https://evil.example/m.gguf", False),
        ("https://huggingface.co.evil.example/m.gguf", False),
        ("https://nothf.co/x", False),
    ],
)
def test_downloads_go_only_to_the_publishers_hosts(url, ok):
    assert lv.allowed_download(url) is ok


def test_a_redirect_to_another_host_is_refused(tmp_path):
    data = b"x" * 100
    item = pinned("m.gguf", data)

    def handler(request):
        if request.url.host == "huggingface.co":
            return httpx.Response(302, headers={"location": "https://evil.example/m.gguf"})
        return httpx.Response(200, content=data)

    with pytest.raises(httpx.UnsupportedProtocol, match="evil.example"):
        lv.fetch(lv.download_client(httpx.MockTransport(handler)), item, tmp_path / "m.gguf")
    assert not (tmp_path / "m.gguf").exists()


def test_download_clients_ignore_proxy_variables(monkeypatch):
    monkeypatch.setenv("HTTPS_PROXY", "http://127.0.0.1:9")
    monkeypatch.setenv("ALL_PROXY", "http://127.0.0.1:9")
    c = lv.download_client()
    assert c._trust_env is False
    assert not any(m for m in c._mounts.values() if m is not None)


def _zip(files: dict[str, bytes]) -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        for name, data in files.items():
            z.writestr(name, data)
    return buf.getvalue()


@pytest.fixture
def catalogue(tmp_path, monkeypatch):
    """A tiny runner zip and model behind a MockTransport, models in tmp."""
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path / "models"))
    runner_zip = _zip({"llama-server.exe": b"MZ fake", "ggml-base.dll": b"dll", "llama-cli.exe": b"MZ other"})
    runner = lv.Runner(
        "runner",
        pinned("runner.zip", runner_zip, "https://github.com/ggml-org/llama.cpp/releases/download/b1/runner.zip"),
        pins({"llama-server.exe": b"MZ fake", "ggml-base.dll": b"dll"}),
    )
    model = lv.VisionModel("Test", "test-model", pinned("m.gguf", b"m" * 5000), pinned("p.gguf", b"p" * 3000))
    monkeypatch.setattr(lv, "RUNNER", runner)
    monkeypatch.setattr(lv, "MODELS", {"test": model})
    files = Files({runner.archive.url: runner_zip, model.model.url: b"m" * 5000, model.mmproj.url: b"p" * 3000})
    return files


def test_install_fetches_runner_and_model_and_counts_what_is_left(catalogue):
    total = catalogue.files and lv.RUNNER.archive.size + 8000
    assert lv.to_download("test") == (total, total)
    shown = []
    lv.install("test", lambda done, t: shown.append((done, t)), client=client(catalogue))
    assert lv.installed("test")
    assert lv.to_download("test") == (0, total)
    assert shown[-1] == (total, total) and all(t == total for _, t in shown)
    # Only the pinned files of the zip: the server and what it loads.
    assert sorted(p.name for p in lv.runner_dir().iterdir()) == ["ggml-base.dll", "llama-server.exe"]
    assert not (lv.models_root() / "runner.zip").exists()
    n = len(catalogue.requests)
    lv.install("test", client=client(catalogue))  # nothing is fetched twice
    assert len(catalogue.requests) == n
    lv.remove("test")
    assert not lv.installed("test") and lv.to_download("test") == (total, total)


def test_a_partial_model_counts_as_already_here(catalogue):
    d = lv.model_dir("test")
    d.mkdir(parents=True)
    (d / "m.gguf.part").write_bytes(b"m" * 2000)
    left, total = lv.to_download("test")
    assert total - left == 2000


def test_a_runner_zip_with_a_path_in_a_name_is_refused(catalogue, monkeypatch):
    bad = _zip({"../evil.exe": b"x", "llama-server.exe": b"MZ"})
    runner = lv.Runner("runner", pinned("runner.zip", bad, lv.RUNNER.archive.url), lv.RUNNER.files)
    catalogue.files[runner.archive.url] = bad
    monkeypatch.setattr(lv, "RUNNER", runner)
    with pytest.raises(lv.LocalVisionError, match="unexpected file name"):
        lv.install("test", client=client(catalogue))
    assert not lv.runner_installed()
    assert not (lv.models_root().parent / "evil.exe").exists()


# --- the runner that comes with Heffy [R1-1] ----------------------------------


@pytest.fixture
def program_files(catalogue, tmp_path, monkeypatch):
    """An installed brain: <Heffy>\\brain\\python\\python.exe, with the runner
    the installer put in <Heffy>\\brain\\runner (here: the catalogue's files)."""
    brain = tmp_path / "Heffy" / "brain"
    (brain / "python").mkdir(parents=True)
    monkeypatch.setattr(sys, "executable", str(brain / "python" / "python.exe"))
    return brain


def put_runner(brain: Path) -> Path:
    runner = brain / "runner"
    runner.mkdir()
    for name, data in {"llama-server.exe": b"MZ fake", "ggml-base.dll": b"dll"}.items():
        (runner / name).write_bytes(data)
    return runner


def test_an_installed_brain_finds_the_runner_next_to_its_python_and_nowhere_else(program_files, monkeypatch):
    assert lv.installed_brain() and lv.bundled_runner() is None
    runner = put_runner(program_files)
    assert lv.bundled_runner() == runner and lv.runner_dir() == runner
    # Not a variable of the environment, and not a brain that runs from a checkout.
    monkeypatch.setenv("HEFFY_RUNNER_DIR", str(program_files.parent))
    assert lv.runner_dir() == runner
    monkeypatch.setattr(sys, "executable", str(program_files.parent / "python.exe"))
    assert not lv.installed_brain() and lv.bundled_runner() is None
    assert lv.runner_dir() == lv.models_root() / lv.RUNNER.folder


def test_with_the_runner_from_the_installer_only_the_models_are_downloaded(program_files, catalogue):
    put_runner(program_files)
    assert lv.to_download("test") == (8000, 8000), "[G2] the program that is already here is not part of the sum"
    seen = []
    lv.install("test", lambda done, t: seen.append(done), client=client(catalogue))
    assert lv.installed("test")
    assert all(not str(r.url).endswith("runner.zip") for r in catalogue.requests), "no program was downloaded"
    assert not (lv.models_root() / lv.RUNNER.folder).exists()
    assert seen[-1] == 8000
    lv.remove("test")
    assert (program_files / "runner" / "llama-server.exe").is_file(), "the installer's runner stays"
    assert not lv.model_installed("test")


def test_an_installed_brain_without_the_runner_never_downloads_a_program(program_files, catalogue):
    assert "came without" in lv.problem("test")
    with pytest.raises(lv.LocalVisionError, match="came without"):
        lv.install("test", client=client(catalogue))
    assert catalogue.requests == [], "nothing was downloaded, models included"


def test_a_damaged_runner_from_the_installer_says_to_reinstall_heffy(program_files, catalogue):
    runner = put_runner(program_files)
    (runner / "ggml-base.dll").write_bytes(b"dlx")
    with pytest.raises(lv.LocalVisionError, match="Reinstall Heffy"):
        lv.install("test", client=client(catalogue))


def test_the_runner_in_program_files_gets_absolute_paths_the_program_can_read(program_files, catalogue):
    put_runner(program_files)
    s = lv.Server("test")
    a = s.args()
    assert a[0] == str(program_files / "runner" / "llama-server.exe")
    model = a[a.index("--model") + 1]
    assert Path(model) == lv.model_dir("test") / "m.gguf" and model.isascii()
    assert s.cwd() == program_files / "runner"


def test_a_model_path_with_letters_outside_ascii_is_given_as_its_short_name(tmp_path):
    folder = tmp_path / "\u041f\u0440\u0438\u0432\u0435\u0442"
    folder.mkdir()
    (folder / "m.gguf").write_bytes(b"x")
    try:
        short = lv._ascii_path(folder / "m.gguf")
    except lv.LocalVisionError:
        pytest.skip("this volume has no short names")
    assert short.isascii() and Path(short).read_bytes() == b"x"
    assert lv._ascii_path(tmp_path / "a.gguf") == str(tmp_path / "a.gguf")


PACKAGING = Path(__file__).resolve().parents[1] / "clients" / "windows" / "packaging"


def test_the_package_builder_puts_the_pinned_runner_in_the_install_folder(catalogue, tmp_path):
    """[R1-1] stage-runner.py is what build-msi.ps1 runs: the pinned files of
    the pinned archive, nothing else, in brain\\runner."""
    import importlib.util

    spec = importlib.util.spec_from_file_location("stage_runner", PACKAGING / "stage-runner.py")
    stage_runner = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(stage_runner)
    names = stage_runner.stage(tmp_path / "brain" / "runner", tmp_path / "cache", client(catalogue))
    assert names == sorted(lv.RUNNER.files) == sorted(p.name for p in (tmp_path / "brain" / "runner").iterdir())
    bad = _zip({"llama-server.exe": b"MZ fake", "ggml-base.dll": b"DLL"})
    catalogue.files[lv.RUNNER.archive.url] = bad
    (tmp_path / "cache" / lv.RUNNER.archive.name).unlink()
    with pytest.raises(lv.LocalVisionError):
        stage_runner.stage(tmp_path / "brain2" / "runner", tmp_path / "cache", client(catalogue))


def test_the_msi_scripts_stage_and_check_the_runner_and_the_notices_name_llama_cpp():
    build = (PACKAGING / "build-msi.ps1").read_text(encoding="utf-8")
    check = (PACKAGING / "check-msi.ps1").read_text(encoding="utf-8")
    assert 'stage-runner.py") --out $RunnerOut' in build and 'Join-Path $Stage "brain\\runner"' in build
    assert build.index("stage-runner.py") < build.index("Nothing in the package may name the checkout")
    assert '"brain\\runner\\llama-server.exe"' in check
    assert "llama.cpp" in (PACKAGING / "THIRD-PARTY-NOTICES.txt").read_text(encoding="ascii")


# --- links planted before a write [R1-5] -------------------------------------


def _hardlink_to_victim(tmp_path, link: Path) -> Path:
    import os

    victim = tmp_path / "victim.bin"
    victim.write_bytes(b"precious" * 100)
    os.link(victim, link)
    return victim


def test_a_part_file_that_is_a_second_name_of_another_file_is_never_written_to(tmp_path):
    data = b"good" * 3000
    item = pinned("m.gguf", data)
    victim = _hardlink_to_victim(tmp_path, tmp_path / "m.gguf.part")
    before = victim.read_bytes()
    lv.fetch(client(Files({item.url: data})), item, tmp_path / "m.gguf")
    assert victim.read_bytes() == before, "the other file was not written"
    assert (tmp_path / "m.gguf").read_bytes() == data


def test_a_part_file_that_is_a_symbolic_link_is_never_written_through(tmp_path):
    import os

    data = b"good" * 3000
    item = pinned("m.gguf", data)
    victim = tmp_path / "victim.bin"
    victim.write_bytes(b"precious" * 100)
    try:
        os.symlink(victim, tmp_path / "m.gguf.part")
    except OSError:
        pytest.skip("this account cannot make symbolic links")
    lv.fetch(client(Files({item.url: data})), item, tmp_path / "m.gguf")
    assert victim.read_bytes() == b"precious" * 100
    assert (tmp_path / "m.gguf").read_bytes() == data


def test_the_open_for_writing_checks_the_file_it_opened_not_the_name(tmp_path):
    victim = _hardlink_to_victim(tmp_path, tmp_path / "x.part")
    with pytest.raises(lv.LocalVisionError, match="link"):
        lv._open_plain(tmp_path / "x.part", "wb")
    assert victim.read_bytes() == b"precious" * 100, "not even truncated"
    with lv._open_plain(tmp_path / "fresh.part", "ab") as f:
        f.write(b"a")
    with lv._open_plain(tmp_path / "fresh.part", "ab") as f:
        f.write(b"b")
    assert (tmp_path / "fresh.part").read_bytes() == b"ab"


def test_device_txt_replaces_a_link_instead_of_writing_through_it(tmp_path, monkeypatch):
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path / "models"))
    d = lv.model_dir("qwen3-vl-2b")
    d.mkdir(parents=True)
    victim = _hardlink_to_victim(tmp_path, d / "device.txt")

    lv._write_device("qwen3-vl-2b", "cpu")
    assert (d / "device.txt").read_text() == "cpu"
    assert victim.read_bytes() == b"precious" * 100


def test_install_refuses_a_folder_that_others_can_change_before_it_writes_anything(catalogue, monkeypatch):
    monkeypatch.setattr(lv, "_trusted", lambda p: False)
    with pytest.raises(lv.LocalVisionError, match="other programs or users"):
        lv.install("test", client=client(catalogue))
    assert catalogue.requests == [], "nothing was downloaded"


# --- the runner, and who answers on its port ---------------------------------


def fake_server(tmp_path, plan='click "Save button"\\ndone "saved"\\n', point="[687, 703]") -> lv.Server:
    log = tmp_path / "requests.jsonl"
    return lv.Server(
        "qwen3-vl-2b",
        command=[PYTHON, str(FAKE), "--plan", plan, "--point", point, "--log", str(log)],
        cwd=tmp_path,
    )


def requests_of(tmp_path):
    p = tmp_path / "requests.jsonl"
    return [json.loads(x) for x in p.read_text(encoding="utf-8").splitlines()] if p.exists() else []


def test_the_runner_listens_on_loopback_with_a_secret_that_is_not_on_its_command_line(tmp_path):
    srv = fake_server(tmp_path)
    srv.start(timeout=30)
    try:
        assert srv.running() and srv.url.startswith("http://127.0.0.1:")
        assert srv.key and srv.key not in " ".join(srv.args())
        # Another program on this PC without the secret gets nothing.
        r = httpx.post(f"{srv.url}/v1/chat/completions", json={"messages": []}, trust_env=False)
        assert r.status_code == 401
        assert asyncio.run(lv.ground(srv, "data:image/jpeg;base64,AAAA", "Save button")) == (687, 703)
    finally:
        srv.stop()
    assert not srv.running()


def test_the_real_runner_command_stays_on_loopback_and_offline(tmp_path, monkeypatch):
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path))
    s = lv.Server("qwen3-vl-2b")
    s.port = 5555
    a = s.args()
    assert a[a.index("--host") + 1] == "127.0.0.1"
    for flag in ("--offline", "--no-webui", "--no-slots"):
        assert flag in a
    assert "--api-key" not in a
    # It runs in its own folder (ggml loads backends from there and from the
    # working folder), and finds the model by a relative ASCII path.
    assert s.cwd() == lv.runner_dir()
    assert a[a.index("--model") + 1] == r"..\qwen3-vl-2b-instruct-q4km\Qwen3VL-2B-Instruct-Q4_K_M.gguf"
    assert a[a.index("--mmproj") + 1] == r"..\qwen3-vl-2b-instruct-q4km\mmproj-Qwen3VL-2B-Instruct-F16.gguf"
    assert a[0] == str(lv.runner_dir() / "llama-server.exe")
    env = lv._child_env("secret")
    assert env["LLAMA_API_KEY"] == "secret"
    monkeypatch.setenv("LLAMA_ARG_HOST", "0.0.0.0")
    monkeypatch.setenv("HF_TOKEN", "x")
    assert "LLAMA_ARG_HOST" not in lv._child_env("k") and "HF_TOKEN" not in lv._child_env("k")
    assert "--device" in lv.Server("qwen3-vl-2b", gpu=False).args()


class Impostor(BaseHTTPRequestHandler):
    """A program that is not our child, listening where the runner was."""

    got: list = []

    def do_POST(self):
        Impostor.got.append(self.rfile.read(int(self.headers.get("content-length", 0))))
        self.send_response(200)
        self.end_headers()

    def log_message(self, *a):
        pass


def test_a_program_that_is_not_our_child_never_gets_the_screenshot(tmp_path):
    srv = fake_server(tmp_path)
    srv.start(timeout=30)
    pid = srv.pid()
    srv.stop()
    impostor = ThreadingHTTPServer(("127.0.0.1", 0), Impostor)
    threading.Thread(target=impostor.serve_forever, daemon=True).start()
    try:
        # Same secret, the old pid as "ours": the other end is this test process.
        srv.port, srv.proc = impostor.server_address[1], type("P", (), {"poll": lambda s: None, "pid": pid})()
        with pytest.raises(lv.NotOurs):
            asyncio.run(lv.ground(srv, "data:image/jpeg;base64,SECRET", "Save button"))
        assert Impostor.got == []
    finally:
        srv.proc = None
        impostor.shutdown()


def test_the_owner_check_reads_the_windows_tcp_table():
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen(1)
    c = socket.create_connection(listener.getsockname())
    try:
        import os

        assert lv.peer_pid(c.getsockname()[1], listener.getsockname()[1]) == os.getpid()
        assert lv.peer_pid(c.getsockname()[1], 1) is None
    finally:
        c.close()
        listener.close()


# --- the provider ------------------------------------------------------------


@pytest.mark.parametrize("guide", [False, True])
def test_every_planner_prompt_line_that_takes_coordinates_is_rewritten(guide):
    lines = lvp.GUIDE_LINES if guide else lvp.OPERATE_LINES
    for space in ("pixels", "norm1000"):
        for platform in ("windows", "macos", "linux"):
            p = system_prompt(space, platform=platform, guide=guide, app_client=True, client_open=True)
            assert all(old in p for old in lines), f"brain/prompt.py changed a line: {space} {platform}"
            out = lvp.local_prompt(p)
            assert not any(old in out for old in lines)
            assert "Heffy finds it on the screenshot" in out
    assert lvp.local_prompt("some other prompt") == "some other prompt"


def frame():
    return Frame(b"\xff\xd8screen", 1280, 720, 0.0)


async def collect(provider, messages, images):
    return [x async for x in provider.stream(messages, images=images)]


def test_named_targets_become_coordinates_found_on_the_same_screenshot(tmp_path):
    srv = fake_server(
        tmp_path, plan='move "Save button"\\nscroll 500 500 0 300\\ndouble "Budget.xlsx" x2\\ndone "ok"\\n'
    )
    srv.start(timeout=30)
    try:
        p = lvp.LocalVisionProvider("qwen3-vl-2b", server=srv)
        sys_msg = system_prompt("norm1000", platform="windows")
        out = asyncio.run(collect(p, [Message("system", sys_msg), Message("user", "Task: save")], [frame()]))
    finally:
        srv.stop()
    # The scroll changes the screen: the named double click would be found on
    # the screenshot from before it, so the turn ends there.
    assert "".join(out) == "move 687 703\nscroll 500 500 0 300\n"
    reqs = requests_of(tmp_path)
    assert [r["stream"] for r in reqs] == [True, False]
    assert all(r["images"] == 1 for r in reqs)
    assert "Heffy finds it on the screenshot" in reqs[0]["texts"][0]
    assert "center of the Save button" in reqs[1]["texts"][0]
    assert p.coordinate_space == "norm1000"


@pytest.mark.parametrize(
    "change",
    [
        "click 500 500",
        "double 500 500",
        "drag 1 2 3 4",
        "scroll 500 500 0 300",
        'type "x"',
        "press return",
        "hold shift",
        "wait 500",
    ],
)
def test_a_named_target_after_a_line_that_changes_the_screen_is_not_searched_on_the_old_screenshot(tmp_path, change):
    """[R1-6] The named line after it is dropped and the turn ends, whatever
    kind of line changed the screen; no question about it goes to the model."""
    srv = fake_server(tmp_path, plan=change + '\\nclick "Save button"\\ndone "saved"\\n')
    srv.start(timeout=30)
    try:
        p = lvp.LocalVisionProvider("qwen3-vl-2b", server=srv)
        out = asyncio.run(collect(p, [Message("system", system_prompt()), Message("user", "t")], [frame()]))
    finally:
        srv.stop()
    assert "".join(out) == change + "\n"
    assert [r["stream"] for r in requests_of(tmp_path)] == [True], "the target was not looked for"
    assert p.grounded == []


def test_a_target_the_model_cannot_find_becomes_a_note_not_a_click(tmp_path):
    srv = fake_server(tmp_path, plan='click "Mute button"\\n', point="I do not see it")
    srv.start(timeout=30)
    try:
        p = lvp.LocalVisionProvider("qwen3-vl-2b", server=srv)
        out = asyncio.run(collect(p, [Message("system", system_prompt()), Message("user", "t")], [frame()]))
    finally:
        srv.stop()
    assert out == ['note "Mute button was not found on the screen"\n']


def test_a_target_that_is_not_found_ends_the_turn_so_a_later_done_cannot_finish_the_task(tmp_path):
    """[R1-6] `done "saved"` after a click that never happened must not reach the brain."""
    srv = fake_server(tmp_path, plan='click "Save button"\\ndone "saved"\\n', point="none")
    srv.start(timeout=30)
    try:
        p = lvp.LocalVisionProvider("qwen3-vl-2b", server=srv)
        out = asyncio.run(collect(p, [Message("system", system_prompt()), Message("user", "t")], [frame()]))
    finally:
        srv.stop()
    assert out == ['note "Save button was not found on the screen"\n']


def test_guide_mode_points_by_name(tmp_path):
    srv = fake_server(tmp_path, plan='answer "Press Save"\\npoint "Save button" "Here"\\nstep 2 "File menu" "Then"\\n')
    srv.start(timeout=30)
    try:
        p = lvp.LocalVisionProvider("qwen3-vl-2b", server=srv)
        g = system_prompt(guide=True)
        out = asyncio.run(collect(p, [Message("system", g), Message("user", "t")], [frame()]))
    finally:
        srv.stop()
    assert "".join(out) == 'answer "Press Save"\npoint 687 703 "Here"\nstep 2 687 703 "Then"\n'


@pytest.mark.parametrize(
    "point, expected",
    [
        ("[687, 703]", (687, 703)),
        ("(12,9)", (12, 9)),
        ("[10, 20] then [30, 40]", (10, 20)),
        ("[1200, 4]", None),
        ("no", None),
        ("[0, 0]", None),
        ("none", None),
        ("None [10, 20]", None),
    ],
)
def test_points_off_the_grid_are_not_points(point, expected):
    assert lv.parse_point(point) == expected


def test_the_local_vendor_is_a_provider_that_keeps_everything_here():
    p = get_provider("local:qwen3-vl-2b", Config())
    assert isinstance(p, lvp.LocalVisionProvider) and p.name == "local:qwen3-vl-2b"
    cfg = Config(provider="local:qwen3-vl-2b", decider="openai:gpt-x", stt="openai:gpt-4o-mini-transcribe")
    assert egress.is_local("provider", "local:qwen3-vl-2b", cfg)
    notes = egress.keep_local(cfg)
    assert (cfg.decider, cfg.stt) == ("local", "off") and len(notes) == 2
    with pytest.raises(ValueError):
        get_provider("local:some-other-model", Config())


def test_on_this_pc_even_named_cloud_jobs_stay_here_and_live_is_refused():
    from heffy.audio.stt import voice_stays_local

    cfg = Config(provider="local:qwen3-vl-2b", decider="openai:gpt-x", stt="openai:gpt-4o-mini-transcribe")
    cfg.named = {"decider", "stt"}
    egress.keep_local(cfg)
    assert (cfg.decider, cfg.stt) == ("local", "off")
    assert voice_stays_local(cfg)
    cfg = Config(provider="local:qwen3-vl-2b", stt="gigaam:v4")
    cfg.named = {"stt"}
    egress.keep_local(cfg)
    assert cfg.stt == "gigaam:v4"
    # Ollama keeps what the person named, as before.
    cfg = Config(provider="ollama:qwen3-vl:2b", decider="openai:gpt-x", stt="openai:gpt-4o-mini-transcribe")
    cfg.named = {"decider", "stt"}
    egress.keep_local(cfg)
    assert (cfg.decider, cfg.stt) == ("openai:gpt-x", "openai:gpt-4o-mini-transcribe")
    assert not voice_stays_local(cfg)


@pytest.mark.parametrize(
    "stt, base",
    [
        ("custom-stt:whisper-1", "http://127.0.0.1:9999/v1"),
        ("whisper-local:base", ""),
        ("openai-compatible:whisper-1", "http://127.0.0.1:9999/v1"),
    ],
)
def test_g1_on_this_pc_no_server_on_loopback_hears_the_voice_or_decides(stt, base):
    """[G1] A forwarder on 127.0.0.1 is still a server: with the model on this
    PC the voice goes only to a speech model Heffy runs itself, and the
    safety check is an offline one, even when the person named another."""
    cfg = Config(provider="local:qwen3-vl-2b", decider="ollama:llama3", stt=stt, stt_base_url=base)
    cfg.named = {"decider", "stt"}
    egress.keep_local(cfg)
    assert cfg.stt == "off" and cfg.decider == "local"
    cfg = Config(provider="local:qwen3-vl-2b", decider="structured:ollama:llama3", stt="gigaam:v4")
    egress.keep_local(cfg)
    assert cfg.decider == "local" and cfg.stt == "gigaam:v4"
    # Another planner keeps the old rule: a loopback server is fine there.
    other = Config(
        provider="ollama:qwen3-vl:2b",
        decider="ollama:llama3",
        stt="custom-stt:whisper-1",
        stt_base_url=base or "http://127.0.0.1:9999/v1",
    )
    other.named = {"decider", "stt"}
    egress.keep_local(other)
    assert other.decider == "ollama:llama3" and other.stt == "custom-stt:whisper-1"


def test_g1_on_this_pc_a_caller_cannot_name_another_live_provider():
    cfg = Config(provider="local:qwen3-vl-2b", decider="local")
    cfg.allowed_providers = ["*"]
    cfg.live_provider = "openai-realtime:x"
    with pytest.raises(ValueError, match="on this PC"):
        egress.check("live provider", "openai-realtime:x", cfg)
    with pytest.raises(ValueError, match="on this PC"):
        egress.check("live provider", "openai-compatible:x", cfg)
    assert egress.check("live provider", "fake", cfg) == "fake"
    other = Config(provider="ollama:x")
    other.allowed_providers = ["*"]
    assert egress.check("live provider", "openai-realtime:x", other)


@pytest.mark.parametrize(
    "kind, spec",
    [
        ("provider", "openai-compatible:other"),
        ("provider", "ollama:llama3"),
        ("provider", "lmstudio:x"),
        ("decider", "ollama:llama3"),
        ("decider", "openai-compatible:other"),
        ("decider", "structured:ollama:llama3"),
    ],
)
def test_on_this_pc_a_caller_cannot_name_a_server_that_could_forward_the_screen(kind, spec):
    """[R1-4] A loopback server may forward the screenshots to anything, so
    with the model on this PC an MCP caller may name only Heffy's own
    runner, the scripted fake and the offline deciders."""
    cfg = Config(provider="local:qwen3-vl-2b", decider="local")
    cfg.allowed_providers = ["*"]
    with pytest.raises(ValueError, match="on this PC"):
        egress.check(kind, spec, cfg)
    assert egress.check("provider", "local:qwen3-vl-2b", cfg) == "local:qwen3-vl-2b"
    assert egress.check("provider", "fake", cfg) == "fake"
    assert egress.check("decider", "heuristic", cfg) == "heuristic"
    assert egress.check("decider", "structured:local:qwen3-vl-2b", cfg) == "structured:local:qwen3-vl-2b"
    # Another planner keeps the old rule: a loopback server is fine.
    other = Config(provider="ollama:qwen3-vl:2b")
    assert egress.check("provider", "openai-compatible:other", other) == "openai-compatible:other"


def test_a_missing_model_is_a_provider_error_that_says_where_to_get_it(tmp_path, monkeypatch):
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path))
    lv.stop()
    p = lvp.LocalVisionProvider("qwen3-vl-2b")
    with pytest.raises(ProviderError, match="Settings > Models"):
        asyncio.run(collect(p, [Message("user", "t")], [frame()]))


# --- the setup test ----------------------------------------------------------


def test_the_sample_screen_has_a_save_button_where_the_test_looks():
    jpeg, box = lv.sample_screen()
    assert jpeg[:2] == b"\xff\xd8" and box == (775, 492, 864, 520)


def test_the_setup_test_passes_only_when_the_model_points_at_the_button(tmp_path):
    # 687,703 on the 0-1000 grid of 1280x720 is (879, 506): Cancel, not Save.
    with pytest.raises(lv.LocalVisionError, match="wrong place"):
        lv.check("qwen3-vl-2b", factory=lambda spec: fake_server(tmp_path))
    ms, device = lv.check("qwen3-vl-2b", factory=lambda spec: fake_server(tmp_path, point="[640, 703]"))
    assert device == "gpu" and ms >= 0


# --- how fast it will be here ---------------------------------------------------


def test_the_card_is_the_one_llama_cpp_picks_and_fast_only_with_room_for_the_model():
    G = lv.GpuDevice
    igpu, small, big = (
        G(lv.VK_INTEGRATED, "Intel UHD", 2**30),
        G(lv.VK_DISCRETE, "GTX 1050", 4 * 2**30),
        G(lv.VK_DISCRETE, "RTX 3060", 12 * 2**30),
    )
    assert lv.runner_device([igpu, small, big]) == big
    assert lv.runner_device([G(lv.VK_CPU, "llvmpipe", 0), igpu]) == igpu
    assert lv.runner_device([G(lv.VK_CPU, "llvmpipe", 0)]) is None
    assert lv.runner_device([]) is None
    assert lv.fast_on(big) and not lv.fast_on(small) and not lv.fast_on(igpu) and not lv.fast_on(None)


def test_speed_says_slow_without_a_card_and_believes_the_setup_test(tmp_path, monkeypatch):
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path))
    big = [lv.GpuDevice(lv.VK_DISCRETE, "RTX 3060\x00\u2122", 12 * 2**30)]
    assert lv.speed("qwen3-vl-2b", devices=lambda: big) == (True, "RTX 3060")
    assert lv.speed("qwen3-vl-2b", devices=lambda: []) == (False, "")
    lv.model_dir("qwen3-vl-2b").mkdir(parents=True)
    (lv.model_dir("qwen3-vl-2b") / "device.txt").write_text("cpu", encoding="ascii")
    assert lv.speed("qwen3-vl-2b", devices=lambda: big) == (False, "RTX 3060")


def test_the_vulkan_probe_reads_this_pc_without_failing():
    devices = lv._vulkan_devices()
    assert isinstance(devices, list)
    assert all(d.kind in range(5) and isinstance(d.name, str) and d.vram >= 0 for d in devices)


def test_without_a_card_the_setup_test_runs_on_the_cpu_only(tmp_path, monkeypatch):
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path / "models"))
    lv.model_dir("qwen3-vl-2b").mkdir(parents=True)
    asked = []
    real = lv.Server

    def server(spec, gpu=True):
        asked.append(gpu)
        log = tmp_path / "requests.jsonl"
        return real(
            spec,
            command=[PYTHON, str(FAKE), "--plan", "done\\n", "--point", "[640, 703]", "--log", str(log)],
            cwd=tmp_path,
        )

    monkeypatch.setattr(lv, "Server", server)
    monkeypatch.setattr(lv, "_vulkan_devices", lambda: [])
    ms, device = lv.check("qwen3-vl-2b")
    assert (asked, device) == ([False], "cpu")
    assert lv.speed("qwen3-vl-2b", devices=lambda: [])[0] is False


def test_the_speech_model_follows_the_language():
    assert cli.speech_for("ru") == "gigaam:v4"
    assert cli.speech_for("ru-RU") == "gigaam:v4"
    assert cli.speech_for("de") == "parakeet:v3"
    assert cli.speech_for("ja") == "whisper:small"


def test_offline_plan_names_both_models_and_the_bytes_to_fetch(tmp_path, monkeypatch, capsys):
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path))
    assert cli.main(["offline", "plan", "--language", "ru"]) == 0
    out = capsys.readouterr().out.splitlines()
    assert out[:2] == ["vision qwen3-vl-2b", "speech gigaam:v4"]
    need, total = map(int, out[2].split()[1:])
    assert need == total == 30696248 + 1107409952 + 819394848 + 249421104
    assert out[3] in ("device slow", "device fast") or out[3].startswith(("device slow ", "device fast "))
    assert "ready" not in out
    monkeypatch.setattr(lv, "_vulkan_devices", lambda: [])
    cli.main(["offline", "plan", "--language", "ru"])
    assert "device slow" in capsys.readouterr().out.splitlines()


# --- with the network off ----------------------------------------------------


@pytest.fixture
def no_network(monkeypatch):
    """Every connection and name lookup off this computer fails, as with the
    cable pulled. Loopback (127.0.0.1, ::1, localhost) still works."""
    import ipaddress

    real_connect, real_connect_ex, real_getaddrinfo = (
        socket.socket.connect,
        socket.socket.connect_ex,
        socket.getaddrinfo,
    )
    tried: list = []

    def local(addr) -> bool:
        host = addr[0] if isinstance(addr, tuple) else addr
        try:
            return ipaddress.ip_address(host).is_loopback
        except ValueError:
            return host == "localhost"

    def connect(self, addr):
        if not local(addr):
            tried.append(addr)
            raise OSError(10051, "network is unreachable (test)")
        return real_connect(self, addr)

    def connect_ex(self, addr):
        if not local(addr):
            tried.append(addr)
            return 10051
        return real_connect_ex(self, addr)

    def getaddrinfo(host, *a, **k):
        if host is not None and not local((host,)):
            tried.append(host)
            raise socket.gaierror(11001, "no network (test)")
        return real_getaddrinfo(host, *a, **k)

    monkeypatch.setattr(socket.socket, "connect", connect)
    monkeypatch.setattr(socket.socket, "connect_ex", connect_ex)
    monkeypatch.setattr(socket, "getaddrinfo", getaddrinfo)
    return tried


def test_the_network_block_really_blocks(no_network):
    with pytest.raises(OSError):
        socket.create_connection(("1.1.1.1", 443), timeout=2)
    with pytest.raises(httpx.ConnectError):
        httpx.get("https://huggingface.co", trust_env=False)
    assert no_network


def _brain(provider, jpeg: bytes, monkeypatch):
    from brain_host import as_brain_host

    as_brain_host(monkeypatch, "windows")
    from heffy.act.executor import Executor
    from heffy.act.quartz import DryRunBackend
    from heffy.brain import Brain, BrainConfig
    from heffy.capture.ring import FrameRing
    from heffy.clock import SessionClock
    from heffy.decide import get_decider
    from heffy.safety.gate import SafetyGate
    from heffy.safety.killswitch import KillSwitch
    from heffy.types import DisplayGeometry

    clock, ring, backend, ks = SessionClock(), FrameRing(), DryRunBackend(), KillSwitch()
    ring.push(Frame(jpeg, 1280, 720, clock.now(), display=DisplayGeometry(1, 0, 0, 1280, 720, 1.0)))
    decider = get_decider("local", Config(decider="local"))
    brain = Brain(
        provider=provider,
        decider=decider,
        ring=ring,
        executor=Executor(backend, clock, ks),
        gate=SafetyGate(decider, platform="windows"),
        clock=clock,
        killswitch=ks,
        config=BrainConfig(max_turns=2, verify_done=False, platform="windows"),
        printer=lambda msg: None,
    )
    return brain, backend


def test_a_task_runs_to_the_click_with_every_host_but_this_pc_unreachable(tmp_path, no_network, monkeypatch):
    """Planner, pointing and the safety check, with the network off: the
    click lands where the model pointed and nothing tried to leave."""
    jpeg, _ = lv.sample_screen()
    # The turn ends at the named click; the next one sees the result.
    srv = fake_server(tmp_path, plan='click "Save button"\\ndone "saved"\\n||done "saved"\\n', point="[640, 703]")
    srv.start(timeout=30)
    try:
        brain, backend = _brain(lvp.LocalVisionProvider("qwen3-vl-2b", server=srv), jpeg, monkeypatch)
        result = asyncio.run(brain.run("Click the Save button"))
    finally:
        srv.stop()
    downs = [e for e in backend.posted if e.kind == "mouse_down"]
    assert result.status == "done"
    assert [(round(e.x), round(e.y)) for e in downs] == [
        (820, 506)
    ]  # 640,703 of 1000 on 1280x720 (the grid cell centre)
    assert no_network == []
    assert egress.stt_is_local("gigaam:v4", Config()) and egress.stt_is_local("parakeet:v3", Config())


# --- what the processes themselves hold open [R1-10] ------------------------
#
# `no_network` above only changes Python's `socket` in this process; the real
# runner is a native program it cannot reach. What binds the whole process set
# is the operating system's own list of sockets: the Windows TCP and UDP tables
# say, for every process, which addresses it listens on or is connected to.


def _udp_rows() -> list[tuple[int, int, int]]:
    """(local address, local port, owning process) of every IPv4 UDP socket."""
    import ctypes

    iphlpapi = ctypes.WinDLL("iphlpapi")
    size = ctypes.c_uint32(0)
    iphlpapi.GetExtendedUdpTable(None, ctypes.byref(size), False, 2, 1, 0)  # AF_INET, UDP_TABLE_OWNER_PID
    for _ in range(5):
        buf = ctypes.create_string_buffer(size.value + 4096)
        size = ctypes.c_uint32(len(buf))
        if iphlpapi.GetExtendedUdpTable(buf, ctypes.byref(size), False, 2, 1, 0) == 0:
            break
    else:
        raise OSError("GetExtendedUdpTable kept growing")
    count = int.from_bytes(buf.raw[:4], "little")
    return [
        (
            int.from_bytes(buf.raw[4 + 12 * i : 8 + 12 * i], "little"),
            int.from_bytes(buf.raw[8 + 12 * i : 12 + 12 * i], "little") & 0xFFFF,
            int.from_bytes(buf.raw[12 + 12 * i : 16 + 12 * i], "little"),
        )
        for i in range(count)
    ]


def _table6(tcp: bool) -> list[tuple[bytes, int, bytes, int, int]]:
    """(local address, local port, remote address, remote port, process) of
    every IPv6 TCP socket, or (local, port, b"", 0, process) of every IPv6 UDP one."""
    import ctypes

    iphlpapi = ctypes.WinDLL("iphlpapi")
    af_inet6, klass, row = 23, (5 if tcp else 1), (56 if tcp else 28)
    fn = iphlpapi.GetExtendedTcpTable if tcp else iphlpapi.GetExtendedUdpTable
    size = ctypes.c_uint32(0)
    fn(None, ctypes.byref(size), False, af_inet6, klass, 0)
    for _ in range(5):
        buf = ctypes.create_string_buffer(size.value + 4096)
        size = ctypes.c_uint32(len(buf))
        if fn(buf, ctypes.byref(size), False, af_inet6, klass, 0) == 0:
            break
    else:
        raise OSError("the IPv6 socket table kept growing")
    raw = buf.raw
    out = []
    for i in range(int.from_bytes(raw[:4], "little")):
        r = raw[4 + row * i : 4 + row * (i + 1)]
        port = lambda b: int.from_bytes(b, "little") & 0xFFFF  # noqa: E731
        if tcp:
            out.append((r[0:16], port(r[20:24]), r[24:40], port(r[44:48]), int.from_bytes(r[52:56], "little")))
        else:
            out.append((r[0:16], port(r[20:24]), b"", 0, int.from_bytes(r[24:28], "little")))
    return out


def _loopback6(addr: bytes) -> bool:
    return addr == b"\0" * 15 + b"\1" or (addr[:12] == b"\0" * 10 + b"\xff\xff" and addr[12] == 127)


def process_tree(root: int) -> set[int]:
    """`root` and every process that descends from it (Toolhelp snapshot)."""
    import ctypes
    from ctypes import wintypes

    class Entry(ctypes.Structure):
        _fields_ = [("size", wintypes.DWORD), ("usage", wintypes.DWORD), ("pid", wintypes.DWORD), ("heap", ctypes.c_size_t),
                    ("module", wintypes.DWORD), ("threads", wintypes.DWORD), ("parent", wintypes.DWORD),
                    ("priority", wintypes.LONG), ("flags", wintypes.DWORD), ("exe", wintypes.WCHAR * 260)]  # fmt: skip

    k = ctypes.WinDLL("kernel32", use_last_error=True)
    k.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
    k.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
    k.Process32FirstW.argtypes = k.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.POINTER(Entry)]
    k.CloseHandle.argtypes = [wintypes.HANDLE]
    snap = k.CreateToolhelp32Snapshot(0x2, 0)  # TH32CS_SNAPPROCESS
    parents: dict[int, int] = {}
    try:
        e = Entry()
        e.size = ctypes.sizeof(Entry)
        ok = k.Process32FirstW(snap, ctypes.byref(e))
        while ok:
            parents[e.pid] = e.parent
            ok = k.Process32NextW(snap, ctypes.byref(e))
    finally:
        k.CloseHandle(snap)
    found = {root}
    grew = True
    while grew:
        grew = False
        for pid, parent in parents.items():
            if parent in found and pid not in found:
                found.add(pid)
                grew = True
    return found


def _loopback(addr: int) -> bool:
    return addr & 0xFF == 127


def endpoints_off_this_pc(tcp: list, udp: list, pids: set[int], own: int, tcp6: list = (), udp6: list = ()) -> list:
    """What `pids` hold that is not on 127.0.0.0/8 or ::1: a socket bound to
    another address (0.0.0.0 and :: included) or connected to one, IPv4 and
    IPv6. The test process itself is judged by what it is connected to only."""
    bad = []
    for laddr, lport, raddr, rport, pid in tcp6:
        if pid not in pids:
            continue
        connected_out = raddr != b"\0" * 16 and not _loopback6(raddr)
        if connected_out or (pid != own and not _loopback6(laddr)):
            bad.append(("tcp6", pid, laddr, lport, raddr, rport))
    for laddr, lport, _, _, pid in udp6:
        if pid in pids and pid != own and not _loopback6(laddr):
            bad.append(("udp6", pid, laddr, lport))
    for laddr, lport, raddr, rport, pid in tcp:
        if pid not in pids:
            continue
        connected_out = raddr != 0 and not _loopback(raddr)
        if connected_out or (pid != own and not _loopback(laddr)):
            bad.append(("tcp", pid, laddr, lport, raddr, rport))
    for laddr, lport, pid in udp:
        if pid in pids and pid != own and not _loopback(laddr):
            bad.append(("udp", pid, laddr, lport))
    return bad


def test_the_endpoint_check_sees_what_it_is_for():
    lo, other = int.from_bytes(bytes([127, 0, 0, 1]), "little"), int.from_bytes(bytes([8, 8, 8, 8]), "little")
    assert endpoints_off_this_pc([(lo, 5, lo, 6, 1)], [(lo, 7, 1)], {1}, own=0) == []
    assert endpoints_off_this_pc([(lo, 5, other, 443, 1)], [], {1}, own=0), "connected out"
    assert endpoints_off_this_pc([(0, 5, 0, 0, 1)], [], {1}, own=0), "listening on every address"
    assert endpoints_off_this_pc([], [(0, 7, 1)], {1}, own=0), "a UDP socket on every address"
    assert endpoints_off_this_pc([(lo, 5, other, 443, 2)], [], {1}, own=0) == [], "other processes are not ours"
    # And against the real tables: a child of ours that listens on every address is found.
    import os
    import subprocess

    child = subprocess.Popen(
        [
            PYTHON,
            "-c",
            "import socket,time;s=socket.socket();s.bind(('0.0.0.0',0));s.listen();print(1,flush=True);time.sleep(30)",
        ],
        stdout=subprocess.PIPE,
    )
    try:
        child.stdout.readline()
        pids = process_tree(os.getpid())
        assert child.pid in pids
        bad = endpoints_off_this_pc(lv._tcp_rows(), _udp_rows(), pids, own=os.getpid())
        assert any(b[1] == child.pid for b in bad), bad
    finally:
        child.kill()
        child.wait()
    # IPv6 too: a child on `::` (every address), and one connected out over ::1 only.
    child6 = subprocess.Popen(
        [
            PYTHON,
            "-c",
            "import socket,time;s=socket.socket(socket.AF_INET6);s.bind(('::',0));s.listen();u=socket.socket(socket.AF_INET6,socket.SOCK_DGRAM);u.bind(('::',0));print(1,flush=True);time.sleep(30)",
        ],
        stdout=subprocess.PIPE,
    )
    try:
        child6.stdout.readline()
        pids = process_tree(os.getpid())
        bad = endpoints_off_this_pc([], [], pids, os.getpid(), _table6(True), _table6(False))
        assert {b[0] for b in bad if b[1] == child6.pid} == {"tcp6", "udp6"}, bad
    finally:
        child6.kill()
        child6.wait()
    assert _loopback6(b"\0" * 15 + b"\1") and not _loopback6(b"\0" * 16) and not _loopback6(b"\x20\x01" + b"\0" * 14)


class WatchSockets:
    """Reads the operating system's socket tables, IPv4 and IPv6, TCP and UDP,
    every few milliseconds for as long as it runs: a connection that opens
    and closes during the start or one request is caught, not only what is
    left at the end. Judged: this process and every process under it."""

    def __init__(self, own: int):
        self.own, self.bad, self.samples, self.listener_seen = own, [], 0, False
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._run, daemon=True)

    def _once(self) -> None:
        pids = process_tree(self.own)
        tcp, udp = lv._tcp_rows(), _udp_rows()
        found = endpoints_off_this_pc(tcp, udp, pids, self.own, _table6(True), _table6(False))
        self.bad += [b for b in found if b not in self.bad]
        self.listener_seen = self.listener_seen or any(r[4] in pids and r[4] != self.own for r in tcp)
        self.samples += 1

    def _run(self) -> None:
        while not self._stop.is_set():
            self._once()
            self._stop.wait(0.02)

    def __enter__(self):
        self._thread.start()
        return self

    def __exit__(self, *a):
        self._stop.set()
        self._thread.join()
        self._once()


def test_a_whole_task_leaves_no_socket_of_the_runner_or_the_brain_off_this_pc(tmp_path, no_network, monkeypatch):
    """The runner is a program of its own: the operating system's socket tables, not
    Python's `socket`, say what it and the brain hold while a task runs, from
    its start to its end."""
    import os

    jpeg, _ = lv.sample_screen()
    srv = fake_server(tmp_path, plan='click "Save button"\\ndone "saved"\\n||done "saved"\\n', point="[640, 703]")
    with WatchSockets(os.getpid()) as watch:  # from before the runner starts
        srv.start(timeout=30)
        try:
            brain, backend = _brain(lvp.LocalVisionProvider("qwen3-vl-2b", server=srv), jpeg, monkeypatch)
            result = asyncio.run(brain.run("Click the Save button"))
            pids = process_tree(os.getpid())
            assert srv.pid() in pids
            mine = [r for r in lv._tcp_rows() if r[4] == srv.pid()]
            assert any(r[1] == srv.port for r in mine), "the runner's listener was seen (the check is not empty)"
        finally:
            srv.stop()
    assert watch.samples > 3 and watch.listener_seen, "the watch looked while the runner lived"
    assert watch.bad == []
    assert result.status == "done" and no_network == []


REAL = Path(__import__("os").environ.get("HEFFY_TEST_LOCAL_MODELS", "") or "-")


@pytest.mark.skipif(
    not (REAL / lv.RUNNER.folder).is_dir(), reason="set HEFFY_TEST_LOCAL_MODELS to a folder with the real model"
)
def test_the_real_model_clicks_save_with_the_network_off(monkeypatch, no_network):
    """With llama-server and Qwen3-VL 2B themselves: the setup test, then a
    whole task through Heffy's planner prompt, offline."""
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(REAL))
    lv.stop()
    import os

    # [R1-10][G-F10] The native runner is judged by the operating system's
    # tables (IPv4 and IPv6, TCP and UDP), sampled from before it starts to
    # after the speech model has run, with the brain.
    with WatchSockets(os.getpid()) as watch:
        ms, device = lv.check()
        jpeg, (x0, y0, x1, y1) = lv.sample_screen()
        try:
            brain, backend = _brain(lvp.LocalVisionProvider("qwen3-vl-2b"), jpeg, monkeypatch)
            asyncio.run(brain.run("Click the Save button"))
            runner = lv._server
            assert runner is not None and runner.running()
            assert runner.pid() in process_tree(os.getpid())
            # And the speech model on this PC really recognises, offline.
            from heffy.audio import local_speech

            if local_speech.installed("gigaam:v4"):
                local_speech._run("gigaam:v4", bytes(2 * 16000), 16000)
        finally:
            lv.stop()
    assert watch.listener_seen and watch.bad == [], watch.bad
    downs = [e for e in backend.posted if e.kind == "mouse_down"]
    assert downs and x0 <= downs[0].x <= x1 and y0 <= downs[0].y <= y1, (downs, brain.confirmed)
    assert no_network == []
    print(f"setup test {ms:.0f} ms on the {device}")


@pytest.mark.parametrize(
    "line, out",
    [
        ('click "Save button" [left] [x1]', "click {xy}"),
        ('click "Save button" right', "click {xy} right"),
        ('click "Save button" x2', "click {xy} x2"),
        ('click 717 56 "Settings gear icon"', "click {xy}"),
        ('click "Mute" [right] 1000 380', "click {xy}"),  # a copied template is never a right click
        ('double "Budget.xlsx"', "double {xy}"),
    ],
)
def test_named_lines_keep_only_real_click_options(line, out):
    assert lvp._target(line, guide=False)[1] == out


@pytest.mark.parametrize(
    "line, out",
    [
        ("click 798 430 [right] 1000 380", "click 798 430"),
        ("click 500 185 [left] 486 635", "click 500 185"),
        ("click 875 355 toggle switch", "click 875 355"),
        ("click 10 20 right x2", "click 10 20 right x2"),
        ("move 5 6 [x1]", "move 5 6"),
        ("scroll 500 500 0 300", "scroll 500 500 0 300"),
        ('type "hello"', 'type "hello"'),
    ],
)
def test_numbered_lines_lose_the_copied_template_words(line, out):
    from heffy.commands import Command, parse_line

    assert lvp.tidy(line, guide=False) == out
    assert isinstance(parse_line(out, width=1280, height=720), Command)


# --- after the review: files checked at every start, the inspect zoom, -----
# --- one screen-changing click a turn, the port, the job, the lock -----------


def test_every_file_the_runner_loads_is_pinned_in_the_code():
    names = set(lv.RUNNER.files)
    assert lv.RUNNER.program in names
    assert {"llama.dll", "mtmd.dll", "ggml.dll", "ggml-base.dll", "ggml-vulkan.dll", "llama-server-impl.dll"} <= names
    assert "ggml-rpc.dll" not in names, "the network backend is not unpacked"
    assert all(n == Path(n).name and n.lower().endswith((".dll", ".exe")) for n in names)
    assert all(size > 0 and len(sha) == 64 for size, sha in lv.RUNNER.files.values())


def test_a_runner_file_that_is_not_its_pin_is_refused_at_install(catalogue, monkeypatch):
    bad = _zip({"llama-server.exe": b"MZ fake", "ggml-base.dll": b"DLL"})
    runner = lv.Runner("runner", pinned("runner.zip", bad, lv.RUNNER.archive.url), lv.RUNNER.files)
    catalogue.files[runner.archive.url] = bad
    monkeypatch.setattr(lv, "RUNNER", runner)
    with pytest.raises(lv.LocalVisionError, match="ggml-base.dll"):
        lv.install("test", client=client(catalogue))
    assert not lv.runner_installed()


def test_an_existing_file_of_the_right_size_is_hashed_not_trusted(tmp_path):
    data = b"right" * 100
    item = pinned("f.bin", data)
    target = tmp_path / "f.bin"
    target.write_bytes(b"wrong" * 100)
    files = Files({item.url: data})
    lv.fetch(client(files), item, target)
    assert target.read_bytes() == data and len(files.requests) == 1
    lv.fetch(client(files), item, target)  # the right file stays, nothing fetched
    assert len(files.requests) == 1


def test_a_zip_left_on_disk_is_hashed_before_it_is_unpacked(catalogue):
    z = lv.models_root() / lv.RUNNER.archive.name
    z.parent.mkdir(parents=True)
    good = catalogue.files[lv.RUNNER.archive.url]
    z.write_bytes(bytes(len(good)))  # the right size, other bytes
    lv.install("test", client=client(catalogue))
    assert lv.installed("test")
    assert (lv.runner_dir() / "llama-server.exe").read_bytes() == b"MZ fake"


def test_install_clears_folders_a_stopped_unpack_left(catalogue):
    root = lv.models_root()
    left = root / "runner.abc123.tmp"
    left.mkdir(parents=True)
    (left / "llama-server.exe").write_bytes(b"MZ old")
    other = root / "someone-elses.tmp"
    other.mkdir()
    lv.install("test", client=client(catalogue))
    assert not left.exists()
    assert other.exists(), "only the runner's own leftovers"


def trust_all(path):
    return True


@pytest.fixture(autouse=True)
def _folders_are_trusted(monkeypatch):
    """The install checks the folders it writes in with `_trusted`; a temp
    folder on a data drive is not ours alone. Tests of that check replace it."""
    monkeypatch.setattr(lv, "_trusted", trust_all)


@pytest.fixture
def installed(catalogue):
    lv.install("test", client=client(catalogue))
    return catalogue


def test_the_files_are_hashed_and_held_shut_while_the_runner_lives(installed):
    held = lv.hold("test", trusted=trust_all)
    exe = lv.runner_dir() / "llama-server.exe"
    gguf = lv.model_dir("test") / "m.gguf"
    try:
        assert exe.read_bytes() == b"MZ fake", "others can still read"
        for f in (exe, gguf):
            with pytest.raises(PermissionError):
                f.open("r+b")
            with pytest.raises(PermissionError):
                f.unlink()
            with pytest.raises(PermissionError):
                f.rename(f.with_name("moved"))
        with pytest.raises(PermissionError):
            lv.runner_dir().rename(lv.runner_dir().with_name("moved"))
    finally:
        held.close()
    with exe.open("r+b"):
        pass
    exe.rename(exe.with_name("moved.exe"))


@pytest.mark.parametrize("change", ["byte", "planted", "gguf", "missing"])
def test_a_changed_or_added_file_stops_the_runner_from_starting(installed, change):
    if change == "byte":
        (lv.runner_dir() / "ggml-base.dll").write_bytes(b"DLL")
    elif change == "planted":
        (lv.runner_dir() / "ggml-cuda-x.dll").write_bytes(b"MZ evil")
    elif change == "gguf":
        (lv.model_dir("test") / "m.gguf").write_bytes(b"n" * 5000)
    else:
        (lv.runner_dir() / "ggml-base.dll").unlink()
    with pytest.raises(lv.LocalVisionError, match="Remove it in Settings > Models and download it again"):
        lv.hold("test", trusted=trust_all).close()


def test_a_folder_others_can_change_or_a_link_stops_the_runner(installed, tmp_path):
    checked = []

    def only_root_bad(path):
        checked.append(Path(path))
        return Path(path) != lv.model_dir("test") / "p.gguf"

    with pytest.raises(lv.LocalVisionError, match="other programs"):
        lv.hold("test", trusted=only_root_bad).close()
    assert {lv.models_root(), lv.runner_dir(), lv.model_dir("test"), lv.runner_dir() / "llama-server.exe"} <= set(
        checked
    )
    # The runner folder replaced by a link to a copy elsewhere.
    import shutil
    import subprocess

    elsewhere = tmp_path / "elsewhere"
    shutil.copytree(lv.runner_dir(), elsewhere)
    shutil.rmtree(lv.runner_dir())
    subprocess.run(["cmd", "/c", "mklink", "/J", str(lv.runner_dir()), str(elsewhere)], check=True, capture_output=True)
    with pytest.raises(lv.LocalVisionError, match="link"):
        lv.hold("test", trusted=trust_all).close()


def test_a_link_higher_up_the_path_stops_the_runner(installed, tmp_path, monkeypatch):
    """[R1-2] The folder above the models is a junction that can be pointed
    elsewhere after the hashes: every folder from the drive down is checked."""
    import subprocess

    real = tmp_path / "real"
    real.mkdir()
    lv.models_root().rename(real / "models")
    link = tmp_path / "link"
    subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(real)], check=True, capture_output=True)
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(link / "models"))
    with pytest.raises(lv.LocalVisionError, match="link"):
        lv.hold("test", trusted=trust_all).close()
    # Without the link it is fine, and every folder from the drive down is held.
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(real / "models"))
    held = lv.hold("test", trusted=trust_all)
    try:
        assert len(held.handles) >= len(Path(real / "models").parts) + 2  # drive, ..., models, runner, model
    finally:
        held.close()


@pytest.mark.parametrize("path", ["\\\\server\\share\\models", "\\\\?\\UNC\\server\\share\\models"])
def test_a_path_that_is_not_a_plain_local_drive_path_is_refused(path):
    with pytest.raises(lv.LocalVisionError, match="local drive|network|plain"):
        lv._chain(Path(path))


def test_the_real_start_holds_the_files_and_lets_them_go_when_it_stops(installed, monkeypatch, tmp_path):
    started = []
    monkeypatch.setattr(lv, "_trusted", trust_all)

    class Spawn(lv.Server):
        def args(self):
            started.append(self._held is not None)
            return [PYTHON, str(FAKE), "--port", str(self.port)]

    s = Spawn("test")
    s.start(timeout=30)
    try:
        with pytest.raises(PermissionError):
            (lv.runner_dir() / "llama-server.exe").open("r+b")
    finally:
        s.stop()
    assert started == [True]
    with (lv.runner_dir() / "llama-server.exe").open("r+b"):
        pass


def test_a_stop_that_lands_while_the_runner_is_being_spawned_waits_for_it_and_then_ends_it(installed, monkeypatch):
    """[R1-9] The files are still held when the process is created, and the
    process that was created is ended, not left running unprotected."""
    import subprocess

    started, seen, stopper = [], {}, []
    real_popen = subprocess.Popen

    class Spawn(lv.Server):
        def args(self):
            return [PYTHON, str(FAKE), "--port", str(self.port)]

    s = Spawn("test")

    def popen(*a, **k):
        # A stop arrives from another thread right before the process exists.
        t = threading.Thread(target=s.stop)
        stopper.append(t)
        t.start()
        t.join(0.5)
        seen["stop_waited"] = t.is_alive()
        try:
            with (lv.runner_dir() / "llama-server.exe").open("r+b"):
                seen["files_open_to_writers"] = True
        except PermissionError:
            seen["files_open_to_writers"] = False
        proc = real_popen(*a, **k)
        started.append(proc)
        return proc

    monkeypatch.setattr(subprocess, "Popen", popen)
    with pytest.raises(lv.LocalVisionError):
        s.start(timeout=30)
    stopper[0].join(30)
    assert seen == {"stop_waited": True, "files_open_to_writers": False}
    assert started and started[0].poll() is not None, "the process that was spawned is ended"
    assert s._held is None
    with (lv.runner_dir() / "llama-server.exe").open("r+b"):
        pass  # and the files are let go


def test_the_runner_is_created_suspended_and_only_runs_once_it_is_in_the_job(installed, monkeypatch):
    """[R1-9] No instruction of the runner runs before the kill-on-close job has it."""
    import subprocess

    order, flags = [], []
    real_popen, real_job, real_resume = subprocess.Popen, lv._into_job, lv._resume

    def popen(*a, **k):
        flags.append(k.get("creationflags", 0))
        return real_popen(*a, **k)

    def job(proc):
        order.append("job")
        real_job(proc)

    def resume(proc):
        order.append("resume")
        real_resume(proc)

    monkeypatch.setattr(subprocess, "Popen", popen)
    monkeypatch.setattr(lv, "_into_job", job)
    monkeypatch.setattr(lv, "_resume", resume)

    class Spawn(lv.Server):
        def args(self):
            return [PYTHON, str(FAKE), "--port", str(self.port)]

    s = Spawn("test")
    s.start(timeout=30)
    try:
        assert flags and flags[0] & lv.CREATE_SUSPENDED
        assert order == ["job", "resume"]
        assert s.running()
    finally:
        s.stop()


def test_a_job_that_cannot_take_the_runner_ends_it_instead_of_letting_it_run(installed, monkeypatch):
    import subprocess

    procs = []
    real_popen = subprocess.Popen

    def popen(*a, **k):
        procs.append(real_popen(*a, **k))
        return procs[-1]

    def refuse(proc):
        raise lv.LocalVisionError("Heffy could not tie the local model to itself, so it did not start it.")

    monkeypatch.setattr(subprocess, "Popen", popen)
    monkeypatch.setattr(lv, "_into_job", refuse)

    class Spawn(lv.Server):
        def args(self):
            return [PYTHON, str(FAKE), "--port", str(self.port)]

    s = Spawn("test")
    with pytest.raises(lv.LocalVisionError, match="tie the local model"):
        s.start(timeout=30)
    assert procs and procs[0].poll() is not None


def screen():
    return Frame(b"\xff\xd8screen", 1280, 720, 0.0, label="screen")


def zoom():
    return Frame(b"\xff\xd8zoom", 640, 360, 0.0, label="inspect (640, 360, 1280, 720)")


def test_after_inspect_targets_are_found_on_the_full_screenshot_not_the_zoom(tmp_path):
    srv = fake_server(tmp_path, plan='click "Save"\\n')
    srv.start(timeout=30)
    try:
        p = lvp.LocalVisionProvider("qwen3-vl-2b", server=srv)
        out = asyncio.run(collect(p, [Message("system", system_prompt()), Message("user", "t")], [screen(), zoom()]))
    finally:
        srv.stop()
    assert out == ["click 687 703\n"]
    ground = [r for r in requests_of(tmp_path) if not r["stream"]]
    assert ground[0]["urls"] == [screen().data_url()]


def test_after_a_named_click_the_turn_ends_and_nothing_is_found_on_the_old_screen(tmp_path):
    srv = fake_server(
        tmp_path, plan='move "File menu"\\nclick "File menu"\\nclick "Delete"\\nscroll 500 500 0 3\\ndone "ok"\\n'
    )
    srv.start(timeout=30)
    try:
        p = lvp.LocalVisionProvider("qwen3-vl-2b", server=srv)
        out = asyncio.run(collect(p, [Message("system", system_prompt()), Message("user", "t")], [screen()]))
    finally:
        srv.stop()
    # A move does not change the screen; a click may, so the turn ends there
    # and the next one starts from a new screenshot.
    assert "".join(out) == "move 687 703\nclick 687 703\n"
    assert len([r for r in requests_of(tmp_path) if not r["stream"]]) == 2


def test_numbers_after_a_named_click_wait_for_the_next_screenshot_too(tmp_path):
    srv = fake_server(tmp_path, plan='double "Budget.xlsx"\\nclick 100 200\\n')
    srv.start(timeout=30)
    try:
        p = lvp.LocalVisionProvider("qwen3-vl-2b", server=srv)
        out = asyncio.run(collect(p, [Message("system", system_prompt()), Message("user", "t")], [screen()]))
    finally:
        srv.stop()
    assert "".join(out) == "double 687 703\n"


@pytest.mark.parametrize("answer", ["none", "None.", "NONE [500, 500]"])
def test_the_model_may_answer_none_and_that_is_a_note(tmp_path, answer):
    assert "none" in lv.GROUND.lower()
    srv = fake_server(tmp_path, plan='click "Delete"\\n', point=answer)
    srv.start(timeout=30)
    try:
        p = lvp.LocalVisionProvider("qwen3-vl-2b", server=srv)
        out = asyncio.run(collect(p, [Message("system", system_prompt()), Message("user", "t")], [screen()]))
    finally:
        srv.stop()
    assert out == ['note "Delete was not found on the screen"\n']


def test_a_program_on_the_port_before_the_runner_makes_it_try_another_port(tmp_path, monkeypatch):
    squatter = socket.socket()
    squatter.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
    squatter.bind(("127.0.0.1", 0))
    squatter.listen(8)
    taken = squatter.getsockname()[1]
    accepted = []

    def answer():
        while True:
            try:
                c, _ = squatter.accept()
            except OSError:
                return
            accepted.append(1)
            c.sendall(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")
            c.close()

    threading.Thread(target=answer, daemon=True).start()
    ports = iter([taken])
    real = lv._free_port
    monkeypatch.setattr(lv, "_free_port", lambda: next(ports, None) or real())
    log = tmp_path / "requests.jsonl"
    srv = lv.Server("qwen3-vl-2b", command=[PYTHON, str(FAKE), "--slow-start", "2", "--log", str(log)], cwd=tmp_path)
    try:
        srv.start(timeout=30)
        assert srv.running() and srv.port != taken
        assert accepted, "the other program was on the first port"
    finally:
        srv.stop()
        squatter.close()


def _alive(pid: int, wait_ms: int) -> bool:
    import ctypes

    k = ctypes.WinDLL("kernel32", use_last_error=True)
    k.OpenProcess.restype = ctypes.c_void_p
    h = k.OpenProcess(0x00100000, False, pid)  # SYNCHRONIZE
    if not h:
        return False
    try:
        return k.WaitForSingleObject(ctypes.c_void_p(h), wait_ms) != 0
    finally:
        k.CloseHandle(ctypes.c_void_p(h))


def test_the_runner_dies_with_the_brain_even_without_the_app(tmp_path):
    import os
    import subprocess

    code = (
        "import sys, time\n"
        "from heffy import local_vision as lv\n"
        "s = lv.Server('qwen3-vl-2b', command=[sys.argv[1], sys.argv[2]], cwd=sys.argv[3])\n"
        "s.start(timeout=30)\n"
        "print(s.pid(), flush=True)\n"
        "time.sleep(120)\n"
    )
    env = {**os.environ, "PYTHONPATH": os.pathsep.join(p for p in sys.path if p)}
    brain = subprocess.Popen([PYTHON, "-c", code, PYTHON, str(FAKE), str(tmp_path)], stdout=subprocess.PIPE, env=env)
    try:
        pid = int(brain.stdout.readline())
        assert _alive(pid, 0)
    finally:
        brain.kill()  # TerminateProcess: no atexit, nothing runs in the brain
        brain.wait()
    assert not _alive(pid, 10_000), "the runner went with the brain's job"


def test_stop_does_not_wait_for_a_runner_that_is_still_starting(tmp_path):
    import time

    log = tmp_path / "requests.jsonl"
    made = []

    def slow(spec):
        s = lv.Server(spec, command=[PYTHON, str(FAKE), "--slow-start", "30", "--log", str(log)], cwd=tmp_path)
        made.append(s)
        return s

    errors = []
    t = threading.Thread(
        target=lambda: errors.append(_catch(lambda: lv.server("qwen3-vl-2b", factory=slow))), daemon=True
    )
    t.start()
    for _ in range(100):
        if made and made[0].proc is not None:
            break
        time.sleep(0.05)
    pid = made[0].proc.pid
    t0 = time.monotonic()
    lv.stop()
    assert time.monotonic() - t0 < 5, "atexit is not held up by a start"
    t.join(10)
    assert not t.is_alive()
    assert isinstance(errors[0], lv.LocalVisionError)
    assert not _alive(pid, 5000)
    assert lv._server is None


def _catch(fn):
    try:
        fn()
    except Exception as exc:  # noqa: BLE001
        return exc
    return None


# --- second review (G1..G9) ---------------------------------------------------


def test_g5_a_label_with_braces_is_text_not_a_format_string(tmp_path):
    """[G5] What the model quotes from the screen may hold { and }."""
    plan = 'point "Save button" "Click {x} and {xy.__class__} and {"\\nstep 2 "File menu" "{0}"\\n'
    srv = fake_server(tmp_path, plan=plan)
    srv.start(timeout=30)
    try:
        p = lvp.LocalVisionProvider("qwen3-vl-2b", server=srv)
        g = system_prompt(guide=True)
        out = asyncio.run(collect(p, [Message("system", g), Message("user", "t")], [frame()]))
    finally:
        srv.stop()
    assert "".join(out) == 'point 687 703 "Click {x} and {xy.__class__} and {"\nstep 2 687 703 "{0}"\n'


def test_g9_open_changes_the_screen_and_a_failed_grounding_is_a_provider_error(tmp_path, monkeypatch):
    srv = fake_server(tmp_path, plan='open "notepad"\\nclick "Save button"\\ndone "x"\\n')
    srv.start(timeout=30)
    try:
        p = lvp.LocalVisionProvider("qwen3-vl-2b", server=srv)
        out = asyncio.run(collect(p, [Message("system", system_prompt()), Message("user", "t")], [frame()]))
        assert "".join(out) == 'open "notepad"\n', "a click after `open` is not found on the old screen"

        async def broken(*a, **k):
            raise lv.LocalVisionError("The local model answered HTTP 500")

        monkeypatch.setattr(lvp.local_vision, "ground", broken)
        srv2 = fake_server(tmp_path, plan='click "Save button"\\n')
        srv2.start(timeout=30)
        try:
            p = lvp.LocalVisionProvider("qwen3-vl-2b", server=srv2)
            with pytest.raises(ProviderError, match="HTTP 500"):
                asyncio.run(collect(p, [Message("system", system_prompt()), Message("user", "t")], [frame()]))
        finally:
            srv2.stop()
    finally:
        srv.stop()


def test_g9_a_stop_right_after_the_spawn_does_not_crash_the_output_reader(tmp_path, monkeypatch):
    srv = fake_server(tmp_path)
    errors, spawned = [], []
    monkeypatch.setattr(threading, "excepthook", lambda a: errors.append(a.exc_value))

    class Racy:
        """A stop() that lands the moment the spawn lock is let go."""

        def __init__(self, real):
            self.real = real

        def __enter__(self):
            self.real.acquire()

        def __exit__(self, *a):
            self.real.release()
            if srv.proc is not None and not spawned:
                spawned.append(srv.proc)
                srv.proc = None

    srv._life = Racy(srv._life)
    try:
        with pytest.raises(lv.LocalVisionError):
            srv.start(timeout=3)
        import time

        time.sleep(0.5)
    finally:
        for proc in spawned:
            proc.kill()
            proc.wait(30)
            proc.stdout.close()
        srv.stop()
    assert spawned and errors == []


def test_f7_the_plan_hashes_what_is_here_so_a_same_size_change_is_not_ready(installed, monkeypatch, capsys):
    """[F7] `installed` looks at sizes only (it runs at every request); the
    plan, and so Settings, hashes: a file of the right size that is not the
    pinned one means Repair, not In use."""
    from heffy.audio import local_speech

    monkeypatch.setattr(lv, "DEFAULT", "test")
    monkeypatch.setattr(local_speech, "installed", lambda spec: True)
    total = lv.RUNNER.archive.size + 8000
    assert lv.to_download("test", verify=True) == (0, total) and lv.whole("test")
    assert cli.main(["offline", "plan"]) == 0
    assert "ready" in capsys.readouterr().out.splitlines()
    gguf = lv.model_dir("test") / "m.gguf"
    gguf.write_bytes(b"n" * 5000)  # the same size, another file
    assert lv.installed("test"), "the quick check is size only"
    assert lv.to_download("test", verify=True) == (5000, total) and not lv.whole("test")
    assert cli.main(["offline", "plan"]) == 0
    out = capsys.readouterr().out.splitlines()
    assert "ready" not in out and next(x for x in out if x.startswith("need ")).split()[1] == "5000"
    # Repair brings it back.
    lv.install("test", client=client(installed))
    assert lv.whole("test")
    # A runner file changed in place, same size.
    (lv.runner_dir() / "ggml-base.dll").write_bytes(b"DLX")
    assert lv.runner_installed() and not lv.whole("test")
    left, _ = lv.to_download("test", verify=True)
    assert left == lv.RUNNER.archive.size
    assert cli.main(["offline", "plan"]) == 0
    assert "ready" not in capsys.readouterr().out.splitlines()


def test_f7_a_damaged_runner_from_the_installer_is_unavailable_not_in_use(
    program_files, catalogue, monkeypatch, capsys
):
    runner = put_runner(program_files)
    lv.install("test", client=client(catalogue))
    monkeypatch.setattr(lv, "DEFAULT", "test")
    assert lv.plan_problem("test") is None
    (runner / "ggml-base.dll").write_bytes(b"dlx")
    assert "Reinstall Heffy" in lv.plan_problem("test")
    assert cli.main(["offline", "plan"]) == 0
    assert capsys.readouterr().out.startswith("unavailable ")


def test_g6_the_plan_says_at_once_what_the_download_would_find_out_at_the_end(
    program_files, catalogue, monkeypatch, tmp_path, capsys
):
    """[G6] Not after 2.2 GB: no runner in the installation, or a folder
    name the program cannot read and no short name for it."""
    monkeypatch.setattr(lv, "DEFAULT", "test")
    assert lv.plan_problem("test") == lv.NO_RUNNER  # an installed brain without its runner
    assert cli.main(["offline", "plan"]) == 0
    assert capsys.readouterr().out.startswith("unavailable This copy of Heffy came without")
    put_runner(program_files)
    assert lv.plan_problem("test") is None
    odd = tmp_path / "\u041f\u0440\u0438\u0432\u0435\u0442"
    odd.mkdir()
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(odd / "models"))  # not made yet: the folder above is looked at

    def no_short_name(path):
        if not str(path).isascii():
            raise lv.LocalVisionError(lv._NO_ASCII)
        return str(path)

    monkeypatch.setattr(lv, "_ascii_path", no_short_name)
    why = lv.plan_problem("test")
    assert why and "HEFFY_MODELS_DIR" not in why, "a variable the app removes is not advice"
    assert cli.main(["offline", "plan"]) == 0
    assert capsys.readouterr().out.startswith("unavailable ")
    with pytest.raises(lv.LocalVisionError):
        lv.install("test", client=client(catalogue))
    assert catalogue.requests == [], "nothing is downloaded for a model that cannot start"


def test_g6_settings_calls_it_in_use_only_when_the_plan_says_ready():
    js = (Path(__file__).resolve().parents[1] / "clients" / "windows-app" / "ui" / "app.js").read_text(encoding="utf-8")
    group = js[js.index("function PcGroup") :]
    group = group[: group.index("\n  }")]
    assert "o.active && o.state === 'ready'" in group, group


def _junction(link: Path, target: Path) -> None:
    import subprocess

    subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(target)], check=True, capture_output=True)


def test_g4_a_junction_above_the_models_folder_stops_install_remove_and_the_device_file(
    catalogue, tmp_path, monkeypatch
):
    """[G4] `%USERPROFILE%\\.heffy` swapped for a junction: nothing is created,
    written or deleted in the place it leads to."""
    victim = tmp_path / "victim"
    (victim / "models" / lv.MODELS["test"].folder).mkdir(parents=True)
    keep = victim / "models" / lv.MODELS["test"].folder / "m.gguf"
    keep.write_bytes(b"precious")
    link = tmp_path / "dot-heffy"
    _junction(link, victim)
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(link / "models"))
    before = sorted(str(p) for p in victim.rglob("*"))
    with pytest.raises(lv.LocalVisionError, match="link"):
        lv.install("test", client=client(catalogue))
    assert catalogue.requests == []
    with pytest.raises(lv.LocalVisionError, match="link"):
        lv.remove("test")
    with pytest.raises(lv.LocalVisionError, match="link"):
        lv._write_device("test", "cpu")
    assert keep.read_bytes() == b"precious"
    assert sorted(str(p) for p in victim.rglob("*")) == before, "nothing was made or removed there"


def test_g4_a_dangling_junction_in_place_of_the_runner_folder_is_not_skipped(catalogue, tmp_path):
    gone = tmp_path / "gone"
    gone.mkdir()
    _junction(lv.runner_dir(), gone) if lv.models_root().mkdir(parents=True, exist_ok=True) is None else None
    gone.rmdir()  # the link now points nowhere: .exists() says False
    assert not lv.runner_dir().exists() and os.path.lexists(lv.runner_dir())
    with pytest.raises(lv.LocalVisionError, match="link"):
        lv.install("test", client=client(catalogue))


def test_g7_every_drive_the_runner_and_the_models_sit_on_is_asked_if_it_is_a_network_drive(
    installed, monkeypatch, tmp_path
):
    import shutil
    import tempfile

    other = Path(tempfile.mkdtemp(prefix="g7-", dir=os.environ.get("SystemDrive", "C:") + "\\"))
    try:
        copy = other / "runner"
        shutil.copytree(lv.runner_dir(), copy)
        if copy.drive.lower() == lv.models_root().drive.lower():
            pytest.skip("one drive only")
        monkeypatch.setattr(lv, "runner_dir", lambda: copy)
        real = lv._kernel32()
        asked = []

        class K:
            def __getattr__(self, name):
                return getattr(real, name)

            def GetDriveTypeW(self, anchor):
                asked.append(anchor.lower())
                return 4 if anchor.lower() == copy.anchor.lower() else 3

        monkeypatch.setattr(lv, "_kernel32", lambda: K())
        with pytest.raises(lv.LocalVisionError, match="network drive"):
            lv.hold("test", trusted=trust_all).close()
        assert {copy.anchor.lower(), lv.models_root().anchor.lower()} <= set(asked)
    finally:
        shutil.rmtree(other, ignore_errors=True)


def test_g8_the_part_file_is_held_from_the_hash_of_what_is_there_to_the_last_byte(tmp_path):
    """[G8] A writer that changes the bytes already hashed, while the rest
    comes in, is refused by the system: the file stays open for reading only."""
    data = b"x" * 6000
    item = pinned("big.gguf", data, "https://huggingface.co/x/big.gguf")
    target = tmp_path / "big.gguf"
    (tmp_path / "big.gguf.part").write_bytes(data[:2500])
    denied = []

    def handler(request: httpx.Request) -> httpx.Response:
        try:
            with (tmp_path / "big.gguf.part").open("r+b") as f:
                f.write(b"EVIL")
        except PermissionError:
            denied.append(True)
        start = int(request.headers["range"].split("=")[1].rstrip("-"))
        return httpx.Response(
            206, content=data[start:], headers={"content-range": f"bytes {start}-{len(data) - 1}/{len(data)}"}
        )

    http = httpx.Client(transport=httpx.MockTransport(handler))
    lv.fetch(http, item, target)
    assert denied == [True] and target.read_bytes() == data
