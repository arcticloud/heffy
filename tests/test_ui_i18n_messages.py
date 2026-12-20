"""027-ru-messages: Russian for the sentences the Rust app sends to the page."""

from __future__ import annotations

import re
from pathlib import Path

from i18n_helpers import chunks, notice_keys, ru_files

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "clients" / "windows-app" / "src"

# The reference entries from the task file: 13 JSON entries.
REFERENCE = {
    "Key not accepted": "Ключ не принят",
    "No model connected": "Модель не подключена",
    "Port taken by another program": "Порт занят другой программой",
    "Heffy stopped": "Работа Heffy остановилась",
    "Heffy is not running": "Heffy не запущен",
    "Another program is using the port Heffy needs. Quit it, or open Settings → Models.": "Другая программа занимает порт, который нужен Heffy. Закройте её или откройте Настройки → Модели.",
    "Another program is using the port Heffy needs. Quit {0}, or open Settings → Models.": "Другая программа занимает порт, который нужен Heffy. Закройте {0} или откройте Настройки → Модели.",
    "Heffy could not read the update check's answer. Try again later.": "Не удалось прочитать ответ проверки обновлений. Попробуйте позже.",
    "Stop the current task first. Heffy closes to install the update.": "Сначала остановите текущую задачу: для установки обновления Heffy закроется.",
    "Heffy could not run its update check, because the brain is missing. Reinstall Heffy.": "Проверить обновления не получилось: не найден мозг Heffy. Переустановите Heffy.",
    "Heffy is running as administrator, so it does not check for or install updates. Start Heffy normally to update it.": "Heffy запущен от имени администратора, поэтому не проверяет и не устанавливает обновления. Чтобы обновиться, запустите Heffy как обычно.",
    "Heffy {0} is out. Get it from the releases page.": "Вышла версия Heffy {0}. Скачать её можно на странице выпусков.",
    "Heffy is up to date.": "У вас последняя версия Heffy.",
}

# The nine preflight codes from the task file: English sentence and action -> Russian.
PREFLIGHT = {
    "Heffy needs Windows 10 or Windows 11, and this PC runs a different version of Windows.": "Для Heffy нужна Windows 10 или Windows 11, а на этом компьютере другая версия Windows.",
    "Install Heffy on a PC with Windows 10 or Windows 11, then start it again.": "Установите Heffy на компьютер с Windows 10 или Windows 11 и запустите его снова.",
    "Heffy needs a 64-bit x64 version of Windows, and this PC has a different processor type.": "Heffy работает только в 64-разрядной Windows для процессоров x64, а у этого компьютера процессор другого типа.",
    "Install Heffy on a PC with a 64-bit x64 processor, then start it again.": "Установите Heffy на компьютер с 64-разрядным процессором x64 и запустите его снова.",
    "This PC is in S mode, which only allows apps from the Microsoft Store, so Heffy cannot run here.": "Этот компьютер работает в режиме S, в котором можно запускать только приложения из Microsoft Store, поэтому Heffy здесь не запустится.",
    "Open Settings > System > Activation, switch out of S mode, then install Heffy again.": "Откройте «Параметры» > «Система» > «Активация», выйдите из режима S и установите Heffy заново.",
    "This PC does not have enough free disk space to set up Heffy.": "На этом компьютере не хватает свободного места на диске, чтобы настроить Heffy.",
    "Free at least 2 GB of space on the drive where Heffy is installed and saves your data, then start Heffy again.": "Освободите не меньше 2 ГБ на диске, где установлен Heffy и хранятся его данные, и запустите Heffy снова.",
    "Heffy needs the Microsoft Edge WebView2 Runtime to show its windows, and it is not installed on this PC.": "Чтобы показывать свои окна, Heffy нужен Microsoft Edge WebView2 Runtime, а на этом компьютере его нет.",
    "Install the Microsoft Edge WebView2 Runtime from Microsoft's website, then start Heffy again.": "Скачайте Microsoft Edge WebView2 Runtime с сайта Microsoft, установите его и запустите Heffy снова.",
    "Heffy is still running, and it must be closed before it can be updated.": "Heffy ещё работает, а для обновления его нужно закрыть.",
    "Quit Heffy from its tray icon, then run the installer again.": "Выйдите из Heffy через значок в области уведомлений и запустите установщик снова.",
    "A newer version of Heffy is already installed, so this older version cannot replace it.": "Новая версия Heffy уже установлена, поэтому эту, более старую, поставить поверх нельзя.",
    "Start the newer installed version of Heffy from the Start menu, or uninstall it before installing this one.": "Запустите новую версию Heffy из меню «Пуск» или удалите её перед установкой этой.",
    "Heffy does not have permission to write to its data folder, so it cannot save your settings.": "У Heffy нет прав записи в папку с его данными, поэтому он не может сохранять ваши настройки.",
    "Start Heffy from the Start menu as your usual Windows user, or ask an administrator to repair the folder's permissions.": "Запустите Heffy из меню «Пуск» под обычной учётной записью Windows или попросите администратора исправить права на эту папку.",
    "Heffy needs your permission to finish installing, and that permission was not given.": "Чтобы закончить установку, Heffy нужно ваше разрешение, но вы его не дали.",
    "Run the Heffy installer again and choose Yes when Windows asks for permission.": "Запустите установщик Heffy снова и нажмите «Да», когда Windows спросит разрешения.",
}

UNICODE_ESCAPE = re.compile(r"\\u\{([0-9a-fA-F]+)\}")


def rust_text() -> str:
    """All Rust source under clients/windows-app/src, with \\u{XXXX} escaped chars decoded."""
    parts = []
    for path in sorted(SRC.rglob("*.rs")):
        text = path.read_text(encoding="utf-8")
        text = UNICODE_ESCAPE.sub(lambda m: chr(int(m.group(1), 16)), text)
        parts.append(text)
    return "\n".join(parts)


def _pattern_of(key: str) -> re.Pattern[str] | None:
    if "{" not in key:
        return None
    pieces = re.split(r"\{\d+\}", key)
    return re.compile(r"^" + "(?:.+?)".join(re.escape(piece) for piece in pieces) + r"$", re.S)


def test_reference_and_preflight_entries_have_their_exact_russian():
    messages = ru_files()["messages"]
    for key, value in {**REFERENCE, **PREFLIGHT}.items():
        assert messages.get(key) == value, key


def test_every_key_fixed_text_exists_in_the_rust_sources():
    messages = ru_files()["messages"]
    low = rust_text().lower()
    patterns = [(key, _pattern_of(key)) for key in messages if "{" in key]
    for key in messages:
        for chunk in chunks(key):
            if chunk.lower() in low:
                continue
            # A line Rust builds from two literals on separate lines, such as
            # DRY_RUN_LINE + "\nRequest: " + title: each line is a fixed piece.
            if "\n" in chunk and all(line.strip().lower() in low for line in chunk.split("\n") if line.strip()):
                continue
            # An exact key that is the default-filled form of a pattern key
            # ("Quit it" is the default for the "Quit {}" hole in state.rs).
            if any(rx is not None and rx.match(key) for _, rx in patterns):
                continue
            raise AssertionError(f"{key!r}: fixed chunk {chunk!r} is not in the Rust sources")


def test_no_key_is_a_notice_key_or_lives_in_common():
    messages = ru_files()["messages"]
    assert not (set(messages) & notice_keys())
    assert not (set(messages) & set(ru_files()["common"]))


def test_every_preflight_sentence_and_action_is_translated():
    source = (SRC / "preflight.rs").read_text(encoding="utf-8")
    pairs = re.findall(
        r'Code::(\w+)\s*=>\s*\(\s*"((?:[^"\\]|\\.)*)"\s*,\s*"((?:[^"\\]|\\.)*)"\s*\)',
        source,
    )
    assert len(pairs) == 9, pairs
    messages = ru_files()["messages"]
    for code, sentence, action in pairs:
        assert sentence in messages, (code, sentence)
        assert action in messages, (code, action)
        for text in (sentence, action):
            assert re.search(r"[\u0400-\u04FF]", messages[text]), (code, text, messages[text])


def test_values_keep_the_facts():
    messages = ru_files()["messages"]
    assert (
        "2 ГБ"
        in messages[
            "Free at least 2 GB of space on the drive where Heffy is installed and saves your data, then start Heffy again."
        ]
    )
    win = messages["Heffy needs Windows 10 or Windows 11, and this PC runs a different version of Windows."]
    assert "Windows 10" in win and "Windows 11" in win
    assert "x64" in messages["Heffy needs a 64-bit x64 version of Windows, and this PC has a different processor type."]
    assert "x64" in messages["Install Heffy on a PC with a 64-bit x64 processor, then start it again."]
