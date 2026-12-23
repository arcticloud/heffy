from __future__ import annotations

import json
import os
import stat
import zipfile

import pytest

from heffy import datadir, diagnostics_export, learned_words
from heffy.config import Config
from heffy.learned_words import FILE_NAME, MAX_CHARS, MAX_ENTRIES, LearnedWords


def test_round_trip_reads_once_and_writes_only_the_private_file(tmp_path, monkeypatch):
    monkeypatch.setattr(learned_words.time, "time", lambda: 10.5)
    folder = tmp_path / "data"
    store = LearnedWords.in_data_dir(folder)
    assert store.find("сделай чуть тише") is None
    assert not folder.exists()
    assert store.learn("Пожалуйста, сделай чуть тише!", "volume_down")
    assert list(folder.iterdir()) == [store.path]
    raw = store.path.read_text(encoding="utf-8")
    assert "сделай чуть тише" in raw
    assert json.loads(raw) == {
        "version": 1,
        "words": [{"said": "сделай чуть тише", "rule": "volume_down", "used": 10.5}],
    }
    if os.name != "nt":
        assert stat.S_IMODE(folder.stat().st_mode) == 0o700
        assert stat.S_IMODE(store.path.stat().st_mode) == 0o600

    reopened = LearnedWords.in_data_dir(folder)
    assert reopened.find("СДЕЛАЙ ЧУТЬ ТИШЕ.") == "volume_down"
    store.clear()
    assert reopened.find("сделай чуть тише") == "volume_down"
    assert store.find("сделай чуть тише") is None
    assert not store.path.exists()
    store.clear()


def test_learning_evicts_the_oldest_use_and_refresh_keeps_the_rule(tmp_path, monkeypatch):
    store = LearnedWords.in_data_dir(tmp_path)
    monkeypatch.setattr(learned_words.time, "time", lambda: now)
    for now in range(MAX_ENTRIES):
        assert store.learn(f"a phrase {now}", "volume_down")

    now = MAX_ENTRIES
    store.used("a phrase 0")
    assert store.learn("Please, A PHRASE 1!", "volume_up")
    assert store.learn("a new phrase", "volume_up")

    reopened = LearnedWords(store.path)
    assert reopened.find("a phrase 0") == "volume_down"
    assert reopened.find("a phrase 1") == "volume_down"
    assert reopened.find("a phrase 2") is None
    assert reopened.find("a new phrase") == "volume_up"
    assert len(json.loads(store.path.read_bytes())["words"]) == MAX_ENTRIES


@pytest.mark.parametrize(
    "contents",
    [b"{", b"[]", b"\xff", b'{"version": 2, "words": []}', b'{"version": true, "words": []}'],
)
def test_broken_or_foreign_files_are_empty_and_can_be_replaced(tmp_path, contents):
    path = tmp_path / FILE_NAME
    path.write_bytes(contents)
    store = LearnedWords(path)
    assert store.find("make it a bit quieter") is None
    assert store.learn("make it a bit quieter", "volume_down")
    assert LearnedWords(path).find("make it a bit quieter") == "volume_down"


def test_read_keeps_only_valid_rows_up_to_the_limit(tmp_path):
    path = tmp_path / FILE_NAME
    rows = [{"said": f"a phrase {i}", "rule": "volume_down", "used": i} for i in range(MAX_ENTRIES + 1)]
    rows.extend(
        [
            6,
            {"said": 5, "rule": "volume_up", "used": 301},
            {"said": "bad rule", "rule": ["volume_up"], "used": 301},
            {"said": "wrong time", "rule": "volume_up", "used": True},
            {"said": "a" * (MAX_CHARS + 1), "rule": "volume_up", "used": 301},
        ]
    )
    path.write_text(json.dumps({"version": 1, "words": rows}), encoding="utf-8")
    store = LearnedWords(path)
    assert store.find("a phrase 0") is None
    assert store.find("a phrase 1") == "volume_down"
    assert store.find(f"a phrase {MAX_ENTRIES}") == "volume_down"
    assert store.find("bad rule") is None
    assert store.find("wrong time") is None
    assert store.find("a" * (MAX_CHARS + 1)) is None


@pytest.mark.parametrize(
    ("text", "rule"),
    [
        ("Delete the file", "volume_down"),
        ("Удали файл", "volume_down"),
        ("Please!", "volume_down"),
        ("a" * (MAX_CHARS + 1), "volume_down"),
        ("turn it down", ""),
        ("turn it down", "Volume-down"),
        ("turn it down", "a" * 41),
    ],
)
def test_learn_refuses_risky_words_and_invalid_phrases_or_rules(tmp_path, text, rule):
    store = LearnedWords.in_data_dir(tmp_path)
    assert not store.learn(text, rule)
    assert store.find(text) is None
    assert not store.path.exists()


def test_used_writes_only_with_the_next_change(tmp_path, monkeypatch):
    store = LearnedWords.in_data_dir(tmp_path)
    now = 10
    monkeypatch.setattr(learned_words.time, "time", lambda: now)
    assert store.learn("turn it down", "volume_down")
    assert store.learn("turn it up", "volume_up")
    before = store.path.read_bytes()
    mtime = store.path.stat().st_mtime_ns

    now = 20
    store.used("Turn it down!")
    store.used("nothing learned here")
    assert store.path.read_bytes() == before
    assert store.path.stat().st_mtime_ns == mtime
    assert not store.forget("nothing learned here")
    assert store.forget("Please, turn it up!")
    assert json.loads(store.path.read_bytes())["words"] == [{"said": "turn it down", "rule": "volume_down", "used": 20}]
    assert LearnedWords(store.path).find("turn it up") is None


def test_replace_failure_preserves_memory_and_cleans_up(tmp_path, monkeypatch):
    store = LearnedWords.in_data_dir(tmp_path)
    assert store.learn("turn it down", "volume_down")
    before = store.path.read_bytes()

    def refuse(*args):
        raise PermissionError(13, "Access is denied")

    monkeypatch.setattr(learned_words.os, "replace", refuse)
    assert not store.learn("turn it up", "volume_up")
    assert not store.forget("turn it down")
    assert store.find("turn it up") is None
    assert store.find("turn it down") == "volume_down"
    assert store.path.read_bytes() == before
    assert list(tmp_path.iterdir()) == [store.path]


def test_doctor_counts_valid_words_and_names_invalid_json(tmp_path):
    store = LearnedWords.in_data_dir(tmp_path)
    assert store.learn("make it a bit quieter", "volume_down")
    lines = "\n".join(datadir.report(tmp_path))
    assert FILE_NAME in lines and "words you use for commands (1)" in lines
    assert "make it a bit quieter" not in lines

    store.path.write_text("{", encoding="utf-8")
    lines = "\n".join(datadir.report(tmp_path))
    assert FILE_NAME in lines and "is not valid JSON (delete it; Heffy learns again)" in lines


def test_diagnostics_export_keeps_learned_words_private(tmp_path, monkeypatch):
    monkeypatch.setattr(diagnostics_export, "_desktop_snapshot", lambda: None)
    monkeypatch.setattr(diagnostics_export, "_control_endpoint", lambda: None)
    monkeypatch.setattr(diagnostics_export, "_sockets_available", lambda: False)
    data = tmp_path / "data"
    store = LearnedWords.in_data_dir(data)
    assert store.learn("make it a bit quieter", "volume_down")
    cfg = Config(provider="fake:demo", decider="local", stt="off", data_dir=str(data))

    path = diagnostics_export.export_bundle(tmp_path / "diagnostics.zip", cfg=cfg, local_dir=tmp_path / "local")

    assert FILE_NAME in diagnostics_export._PRIVATE_NAMES
    with zipfile.ZipFile(path) as archive:
        assert "doctor.txt" in archive.namelist()
        for name in archive.namelist():
            assert FILE_NAME not in name
            assert b"make it a bit quieter" not in archive.read(name)
