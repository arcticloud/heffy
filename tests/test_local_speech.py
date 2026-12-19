"""On-device speech-to-text: catalog and install, offline."""

import ast
import asyncio
import hashlib
import os
import re
import subprocess
import sys
import tomllib
from types import SimpleNamespace
from pathlib import Path

import httpx
import pytest

from heffy.audio import local_speech
from heffy.audio.stt import make_stt
from heffy.cli import main
from heffy.config import Config

SPEC = "whisper:small"


@pytest.fixture
def files(monkeypatch, tmp_path):
    data = {"a.onnx": b"a" * 5000, "vocab.txt": b"b" * 10}
    remote = {"a.onnx": "onnx/a.onnx", "vocab.txt": "vocab.txt"}
    files = {n: (remote[n], len(d), hashlib.sha256(d).hexdigest()) for n, d in data.items()}
    monkeypatch.setitem(
        local_speech.MODELS, SPEC, local_speech.LocalModel("tiny", "org/tiny", "abc123", files, "whisper", "int8")
    )
    monkeypatch.setattr(local_speech, "other_copies", lambda: [])
    monkeypatch.setenv("HEFFY_MODELS_DIR", str(tmp_path / "models"))
    return data


def web(data, seen=None):
    def handler(request):
        name = request.url.path.rsplit("/", 1)[-1]
        if seen is not None:
            seen.append(str(request.url))
        return httpx.Response(200, content=data[name]) if name in data else httpx.Response(404)

    return httpx.Client(transport=httpx.MockTransport(handler))


def test_install_downloads_a_pinned_revision_and_reports_progress(files):
    seen, steps = [], []
    assert not local_speech.installed(SPEC)
    folder = local_speech.install(SPEC, steps.append, http=web(files, seen))
    assert local_speech.installed(SPEC) and (folder / "a.onnx").read_bytes() == files["a.onnx"]
    assert all(u.startswith("https://huggingface.co/org/tiny/resolve/abc123/") for u in seen)
    assert steps == sorted(steps) and steps[-1] == 1.0
    local_speech.remove(SPEC)
    assert not local_speech.installed(SPEC)


def test_overlapping_speech_installs_keep_each_download_intact(files):
    second_folder = None

    def progress(_):
        nonlocal second_folder
        if second_folder is None:
            # Pause the first write while the other installer completes.
            with web(files) as other_client:
                second_folder = local_speech.install(SPEC, http=other_client)

    with web(files) as client:
        folder = local_speech.install(SPEC, progress, http=client)

    assert folder == second_folder
    assert all((folder / name).read_bytes() == data for name, data in files.items())
    assert not list(folder.glob("*.part"))


def test_a_wrong_or_failed_download_never_looks_installed(files):
    with pytest.raises(local_speech.LocalSpeechError, match="not the expected"):
        local_speech.install(SPEC, http=web({**files, "a.onnx": b"x" * 5000}))
    with pytest.raises(
        local_speech.LocalSpeechError, match="answered HTTP 404 for vocab.txt, so nothing was installed"
    ):
        local_speech.install(SPEC, http=web({"a.onnx": files["a.onnx"]}))
    assert not local_speech.installed(SPEC) and not list(local_speech.model_dir(SPEC).glob("*.part"))


def test_a_file_gone_from_the_pinned_commit_comes_from_main_checked(files):
    """The publisher rewrote history (Parakeet v3, Canary): the pinned commit
    answers 404, the same bytes on main install, other bytes never do."""
    seen = []

    def moved(request):
        seen.append(str(request.url))
        name = request.url.path.rsplit("/", 1)[-1]
        if "/resolve/abc123/" in str(request.url):
            return httpx.Response(404)
        return httpx.Response(200, content=files[name])

    local_speech.install(SPEC, http=httpx.Client(transport=httpx.MockTransport(moved)))
    assert local_speech.installed(SPEC)
    assert any("/resolve/main/" in u for u in seen)
    local_speech.remove(SPEC)

    def swapped(request):
        if "/resolve/abc123/" in str(request.url):
            return httpx.Response(404)
        return httpx.Response(200, content=b"x" * 10)

    with pytest.raises(local_speech.LocalSpeechError, match="not the expected"):
        local_speech.install(SPEC, http=httpx.Client(transport=httpx.MockTransport(swapped)))
    assert not local_speech.installed(SPEC)

    # A server error is not a moved file: no second try at main.
    seen.clear()

    def down(request):
        seen.append(str(request.url))
        return httpx.Response(503)

    with pytest.raises(local_speech.LocalSpeechError, match="answered HTTP 503"):
        local_speech.install(SPEC, http=httpx.Client(transport=httpx.MockTransport(down)))
    assert not any("/resolve/main/" in u for u in seen)


def test_no_connection_says_so_and_names_the_server(files):
    def offline(request):
        raise httpx.ConnectError("no route", request=request)

    with pytest.raises(local_speech.LocalSpeechError, match=r"No connection to the download server \(huggingface.co\)"):
        local_speech.install(SPEC, http=httpx.Client(transport=httpx.MockTransport(offline)))


def test_an_install_of_an_earlier_pin_still_counts(files, monkeypatch):
    """A complete set an earlier catalogue pinned (LocalModel.legacy) is
    installed: an update never makes a working model download again."""
    old = {"a.onnx": b"o" * 4000, "vocab.txt": b"b" * 10}
    legacy = {n: (n, len(d), hashlib.sha256(d).hexdigest()) for n, d in old.items()}
    m = local_speech.MODELS[SPEC]
    monkeypatch.setitem(
        local_speech.MODELS,
        SPEC,
        local_speech.LocalModel(m.folder, m.repo, m.revision, m.files, m.kind, m.variant, legacy=(legacy,)),
    )
    folder = local_speech.model_dir(SPEC)
    folder.mkdir(parents=True)
    for n, d in old.items():
        (folder / n).write_bytes(d)
    assert local_speech.installed(SPEC)

    def nothing(request):
        raise AssertionError("no download for an intact earlier pin")

    assert local_speech.install(SPEC, http=httpx.Client(transport=httpx.MockTransport(nothing))) == folder
    # A damaged earlier set is not trusted: the current files are fetched.
    (folder / "a.onnx").write_bytes(b"z" * 4000)
    local_speech.install(SPEC, http=web(files))
    assert (folder / "a.onnx").read_bytes() == files["a.onnx"]


def test_install_reuses_a_verified_copy(files, tmp_path):
    other = tmp_path / "other"
    (other / "tiny/onnx").mkdir(parents=True)
    (other / "tiny/onnx/a.onnx").write_bytes(files["a.onnx"])
    (other / "tiny/vocab.txt").write_bytes(b"z" * 10)  # right size, wrong content
    seen = []
    local_speech.install(SPEC, copies=[other], http=web(files, seen))
    assert local_speech.installed(SPEC) and [u.rsplit("/", 1)[-1] for u in seen] == ["vocab.txt"]


def test_speech_model_command(files, monkeypatch, capsys):
    monkeypatch.setattr(local_speech, "python_supported", lambda: True)
    monkeypatch.setattr(local_speech, "runtime_available", lambda: True)
    assert main(["speech-model", "status"]) == 0
    out = capsys.readouterr().out
    assert f"{SPEC} missing\n" in out and "needs-runtime" not in out
    monkeypatch.setattr(local_speech, "installed", lambda spec: True)
    monkeypatch.setattr(local_speech, "runtime_available", lambda: False)
    assert main(["speech-model", "status"]) == 0
    out = capsys.readouterr().out  # a model without the extra cannot run, so it is offered again
    assert out.startswith("needs-runtime\n") and f"{SPEC} missing\n" in out
    monkeypatch.setattr(local_speech, "python_supported", lambda: False)
    assert main(["speech-model", "status"]) == 0 and capsys.readouterr().out == "unavailable\n"
    assert (
        main(["speech-model", "install", SPEC]) == 1
        and "error On-device speech needs Python 3.12" in capsys.readouterr().out
    )


@pytest.fixture
def no_extra(monkeypatch):
    """A brain without the local-stt extra. Any attempt to install Python
    packages at runtime fails the test: the extra ships with the brain."""
    monkeypatch.setattr(local_speech, "python_supported", lambda: True)
    monkeypatch.setattr(local_speech, "runtime_available", lambda: False)
    for module, name in (
        (subprocess, "run"),
        (subprocess, "Popen"),
        (subprocess, "call"),
        (subprocess, "check_call"),
        (subprocess, "check_output"),
        (os, "system"),
        (asyncio, "create_subprocess_exec"),
        (asyncio, "create_subprocess_shell"),
    ):
        monkeypatch.setattr(module, name, lambda *a, _n=name, **k: pytest.fail(f"{_n} ran {a[:1]!r} at runtime"))


def test_without_the_extra_install_says_so_and_installs_nothing(files, no_extra, monkeypatch, capsys):
    monkeypatch.setattr(local_speech, "install", lambda *a: pytest.fail("downloaded a model that cannot run"))
    assert main(["speech-model", "install", SPEC]) == 1
    out = capsys.readouterr().out
    assert out.startswith("error On-device speech is not part of this brain")
    # The source-install hint for this platform: make app on macOS and Linux, pip on Windows.
    assert ('pip install -e ".[local-stt]"' if sys.platform == "win32" else "make app") in out


def test_nothing_installs_python_packages_at_runtime():
    for name in ("install_runtime", "runtime_pins", "_installer"):
        assert not hasattr(local_speech, name), name


# An installer in an argv list ("pip", "-m", "ensurepip", "uv") or a shell
# command line that starts with one. Hints such as "... needs pip install ..."
# in an error message are words in a sentence and do not match.
INSTALLER_ARG = {"pip", "pip3", "uv", "ensurepip", "get-pip.py"}
INSTALLER_SHELL = re.compile(r"^\s*(\S*/)?(pip3?|uv|python3?\s+-m\s+(pip|ensurepip))(\s|$)")


def installer_uses(source: str) -> list[str]:
    found = []
    for node in ast.walk(ast.parse(source)):
        if isinstance(node, ast.Import | ast.ImportFrom):
            names = [a.name for a in node.names] + [getattr(node, "module", None) or ""]
            found += [f"import {n}" for n in names if n.split(".")[0] in {"pip", "ensurepip"}]
        elif isinstance(node, ast.Constant) and isinstance(node.value, str):
            if node.value in INSTALLER_ARG or INSTALLER_SHELL.match(node.value):
                found.append(repr(node.value))
    return found


def test_the_guard_catches_an_installer_in_code_and_skips_hints():
    assert installer_uses('subprocess.run([sys.executable, "-m", "pip", "install", "x"])') == ["'pip'"]
    assert installer_uses('os.system("uv pip install x")') == ["'uv pip install x'"]
    assert installer_uses("import ensurepip") == ["import ensurepip"]
    assert installer_uses('raise RuntimeError("needs the extra: pip install x")') == []


def test_no_brain_code_runs_an_installer():
    # The brain ships its extras; no code path may install packages at
    # runtime, whatever it would call (subprocess, os.system, asyncio).
    src = Path(__file__).parents[1] / "src"
    hits = [
        f"{p.relative_to(src)}: {u}"
        for p in sorted(src.rglob("*.py"))
        for u in installer_uses(p.read_text(encoding="utf-8"))
    ]
    assert hits == []


def test_a_missing_extra_is_explained(files, no_extra, capsys):
    with pytest.raises(local_speech.LocalSpeechError, match="not part of this brain .the local-stt extra."):
        local_speech._run(SPEC, b"")
    assert main(["run", "--voice-file", "x.wav", "--stt", SPEC, "--provider", "fake:demo"]) == 2


def test_the_extra_stays_out_of_the_default_install():
    project = tomllib.loads((Path(__file__).parents[1] / "pyproject.toml").read_text(encoding="utf-8"))["project"]
    extra = {p.split("==")[0] for p in project["optional-dependencies"]["local-stt"]}
    assert {"onnx-asr", "onnxruntime", "numpy"} <= extra
    assert not extra & {p.split("==")[0] for p in project["dependencies"]}


def test_local_speech_needs_no_key():
    from heffy.cli import serve_notes

    cfg = Config(provider="fake:demo", decider="local", stt="parakeet:v3")
    assert serve_notes(cfg) == [] and cfg.stt == "parakeet:v3"


def test_the_catalog_is_pinned_and_each_spec_makes_a_recognizer():
    for spec, m in local_speech.MODELS.items():
        assert len(m.revision) == 40 and all(len(sha) == 64 and size > 0 for _, size, sha in m.files.values())
        assert make_stt(spec, Config()).name == spec
    assert len({m.folder for m in local_speech.MODELS.values()}) == len(local_speech.MODELS)


def test_the_app_catalogue_and_the_command_match_the_brain():
    """The Windows app lists the brain's models (spec, folder, size) and the
    `speech-model` command takes exactly those specs."""
    from heffy.cli import build_parser

    src = (Path(__file__).resolve().parents[1] / "clients/windows-app/src/controller/speech.rs").read_text(
        encoding="utf-8"
    )
    entries = re.findall(r'spec: "([^"]+)",\s*name: "[^"]+",\s*folder: "([^"]+)",\s*size_mb: ([0-9.]+),', src)
    assert {spec: folder for spec, folder, _ in entries} == {s: m.folder for s, m in local_speech.MODELS.items()}
    for spec, _, size in entries:
        total = sum(n for _, n, _ in local_speech.MODELS[spec].files.values()) / 1e6
        assert abs(float(size) - total) / total < 0.02, (spec, size, total)
    sub = next(
        a
        for a in build_parser()._actions
        if a.dest == "cmd" or getattr(a, "choices", None) and "speech-model" in a.choices
    )
    speech = sub.choices["speech-model"]
    model = next(a for a in speech._actions if a.dest == "model")
    assert set(model.choices) == set(local_speech.MODELS)


def test_gigaam_is_the_russian_model_and_needs_no_language():
    m = local_speech.MODELS["gigaam:v4"]
    assert m.kind == "gigaam-v4-e2e-rnnt" and m.languages == ()
    assert make_stt("gigaam:v4", Config(stt_language="ru")).name == "gigaam:v4"


def test_language_follows_the_user(monkeypatch):
    monkeypatch.setenv("HEFFY_SPEECH_LANGUAGE", "fr-FR")
    assert local_speech.language(("en", "de", "es", "fr")) == "fr"


def test_removing_a_loaded_model_lets_it_go_first(files, monkeypatch):
    local_speech.install(SPEC, http=web(files))
    loaded = SimpleNamespace(spec=SPEC)
    other = SimpleNamespace(spec="parakeet:v3")
    monkeypatch.setattr(local_speech, "_model", loaded)
    local_speech.remove(SPEC)
    assert local_speech._model is None and not local_speech.installed(SPEC)
    monkeypatch.setattr(local_speech, "_model", other)
    local_speech.remove(SPEC)  # already gone: no error, another loaded model stays
    assert local_speech._model is other


def test_a_missing_cpp_runtime_on_windows_names_the_download(monkeypatch):
    import builtins

    real = builtins.__import__

    def no_dll(name, *a, **k):
        if name == "onnxruntime":
            raise ImportError("DLL load failed while importing onnxruntime_pybind11_state")
        return real(name, *a, **k)

    monkeypatch.setattr(sys, "platform", "win32")
    monkeypatch.setattr(builtins, "__import__", no_dll)
    with pytest.raises(local_speech.LocalSpeechError) as err:
        local_speech._import_runtime()
    assert len(str(err.value)) <= 40 and "vc_redist.x64.exe" in err.value.detail
