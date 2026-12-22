"""Russian Voice, System, Privacy and History windows."""

from __future__ import annotations

import json
import subprocess

from i18n_helpers import APP_JS, merged, ru_files
from test_ui_i18n_models import NAMES, render_settings
from test_ui_i18n_panel import PANEL_DRIVER


SETTINGS_PATCHES = [
    {"tab": "voice", "settings": {"wake_on": True, "voice_on": True}},
    {"tab": "system"},
    {"tab": "privacy"},
]

REFERENCE = {
    "Microphone access": "Доступ к микрофону",
    "Blocked": "Запрещён",
    "System default": "Как в Windows",
    "Format": "Формат",
    "24 kHz mono, 40 ms chunks": "24 кГц, моно, порции по 40 мс",
    "Listen for the name": "Слушать имя",
    "Sensitivity": "Чувствительность",
    "Low": "Низкая",
    "Normal": "Обычная",
    "High": "Высокая",
    "Answers only a clear name. Fewer false starts.": "Откликается только на чётко сказанное имя. Ложных срабатываний меньше.",
    "Answers a quiet or quick name. More false starts.": "Откликается и на тихое или быстро сказанное имя. Ложных срабатываний больше.",
    "Normal is right for most rooms.": "Обычная подходит для большинства комнат.",
    "Sound when it hears the name": "Звук, когда имя услышано",
    "A short soft sound, then say your request.": "Короткий мягкий звук, после него говорите, что нужно.",
    "Name detector": "Модель, которая узнаёт имя",
    "Starts when you finish setting up Heffy.": "Начнёт слушать, когда вы закончите настройку Heffy.",
    "Spoken replies": "Ответы голосом",
    "Speak replies": "Читать ответы вслух",
    "Voice engine": "Чем озвучивать",
    "OpenAI (cloud)": "OpenAI (онлайн)",
    "Rate": "Скорость речи",
    "Slow": "Медленно",
    "Fast": "Быстро",
    "Default": "По умолчанию",
    "Text size": "Размер текста",
    "Small": "Мелкий",
    "Large": "Крупный",
    "Extra large": "Очень крупный",
    "Font": "Шрифт",
    "Light": "Светлая",
    "Dark": "Тёмная",
    "Preview": "Как это выглядит",
    "Setup": "Первая настройка",
    "Run setup again": "Пройти настройку заново",
    "Keys": "Клавиши",
    "Talk (hold)": "Говорить (удерживайте)",
    "Open Heffy": "Открыть Heffy",
    "Restore Ctrl+Space": "Вернуть Ctrl+Space",
    "Open source": "Открытый код",
    "Source code": "Исходный код",
    "Open on GitHub": "Открыть на GitHub",
    "Open-source licences": "Лицензии открытых программ",
    "Show licences": "Показать лицензии",
    "Diagnostics": "Диагностика",
    "Export diagnostics": "Сохранить диагностику",
    "Open folder": "Открыть папку",
    "Privacy policy": "Политика конфиденциальности",
    "Read the privacy policy": "Открыть политику",
    "Search tasks": "Поиск по задачам",
    "Tasks": "Задачи",
    "No tasks yet": "Задач пока нет",
    "No tasks match your search": "По вашему запросу ничего не нашлось",
    "Earlier": "Раньше",
    "Heard by voice": "Сказано голосом",
    "Copy log": "Скопировать журнал",
    "Replay in Dry-run": "Повторить в режиме «Только показ»",
}


def history_tasks(count=1):
    return [
        {
            "id": "one",
            "title": "Пример задачи",
            "started_at": 1766304000,
            "status": "done",
            "mode": "drive",
            "origin": "wake",
            "local": "command",
            "seconds": 2,
            "steps": ["Готово"] * count,
        },
        {
            "id": "two",
            "title": "Вторая задача",
            "started_at": 1766304000,
            "status": "stopped",
            "mode": "dry-run",
            "seconds": 12,
            "steps": ["Остановлено"],
        },
    ]


def render_history(tmp_path, lang, counts=(1,), extra_views=()):
    driver = (
        PANEL_DRIVER.replace("dataset.page = 'panel'", "dataset.page = 'history'")
        .replace("for (const c of e.children)", "for (const c of (e.children || []))")
        .replace(
            "const results = [];",
            """// Fix the date and time formatting for stable snapshots on any PC.
const dateFormat = Date.prototype.toLocaleDateString;
const timeFormat = Date.prototype.toLocaleTimeString;
Date.prototype.toLocaleDateString = function (locale, opts) { return dateFormat.call(this, locale || 'en-US', {...opts, timeZone: 'UTC'}); };
Date.prototype.toLocaleTimeString = function (locale, opts) { return timeFormat.call(this, locale || 'en-US', {...opts, timeZone: 'UTC'}); };
const results = [];""",
        )
        .replace(
            "  results.push(snapshot());",
            """  if (patch.selectSecond) findAll(appEl, (e) => e.classList.contains('hrow'))[1].dispatchEvent({ type: 'click' });
  if (patch.query) {
    const search = findAll(appEl, (e) => e.getAttribute('type') === 'search')[0];
    search.value = patch.query;
    search.dispatchEvent({ type: 'input' });
  }
  results.push(snapshot());""",
        )
        .replace(
            "process.stdout.write(JSON.stringify({ results, missing }));",
            "process.stdout.write(JSON.stringify({ results, missing, errors: posted.filter(p => p.type === 'ui_error') }));",
        )
    )
    spec = {
        "views": [{"recent": []}, *[{"recent": history_tasks(n)} for n in counts], *extra_views],
        "lang": lang,
        "table": merged() if lang == "ru" else {},
    }
    js = tmp_path / "history_driver.js"
    js.write_text(driver, encoding="utf-8")
    data = tmp_path / "history_spec.json"
    data.write_text(json.dumps(spec), encoding="utf-8")
    result = subprocess.run(
        ["node", str(js), str(APP_JS), str(data), str(APP_JS.parent / "i18n.js")],
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=120,
    )
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)


# Visible English text captured before the localization edits.
ENGLISH_SETTINGS = [
    [
        "Heffy",
        "Connected to OpenRouter",
        "General",
        "Models & keys",
        "Voice",
        "Companion",
        "Privacy",
        "System",
        "Voice",
        "Microphone",
        "Microphone",
        "Opens while you hold the talk keys, and stays open while Live or listening for the name is on.",
        "System default",
        "Format",
        "24 kHz mono, 40 ms chunks",
        "Wake word",
        "Listen for the name",
        "Say “Heffy, open the browser”. A small model on this PC listens for the name, and nothing leaves your computer until you say it.",
        "Starts when you finish setting up Heffy.",
        "Name",
        "3 to 20 letters, Latin or Cyrillic. A rare name with clear sounds works best; everyday words are refused.",
        "Sensitivity",
        "Normal is right for most rooms.",
        "Low",
        "Normal",
        "High",
        "Keep listening after the last phrase",
        "Off (one request per name)",
        "10 s",
        "20 s",
        "30 s",
        "60 s",
        "120 s",
        "Sound when it hears the name",
        "A short soft sound, then say your request.",
        "Name detector",
        "Two small models, English and Russian. Downloaded once, then it works offline.",
        "Download",
        "Speech to text",
        "Language",
        "The language you speak. Helps speech to text and the model.",
        "Detect automatically",
        "English",
        "Spanish",
        "French",
        "German",
        "Portuguese (Brazil)",
        "Arabic",
        "Hindi",
        "Chinese",
        "Japanese",
        "Korean",
        "Russian",
        "Now: OpenAI.",
        "On this PC",
        "Your voice never leaves the computer. Needs a download and a reasonably fast PC.",
        "With an API key",
        "For a slow or older PC: the service does the work. Your voice goes to the company you pick, only while you talk.",
        "Groq",
        "whisper-large-v3-turbo",
        "Free plan with usage limits",
        " · ",
        "Prices",
        "No key",
        "AssemblyAI",
        "assemblyai-stt-3-7",
        "$50 free credit when you sign up, no card needed",
        " · ",
        "Prices",
        "No key",
        "Deepgram",
        "nova-3",
        "$200 free credit when you sign up, no card needed",
        " · ",
        "Prices",
        "No key",
        "Gemini",
        "gemini-3.5-flash-lite",
        "Free tier with usage limits",
        " · ",
        "Prices",
        "No key",
        "OpenAI",
        "gpt-4o-mini-transcribe",
        "Needs paid credits",
        " · ",
        "Prices",
        "Key saved",
        "Replace",
        "Remove",
        "Check the key",
        "How do I get a key?",
        "The key is kept in Windows Credential Manager and goes only to the brain on this PC.",
        "While you are still speaking after the name, what you said so far may go to OpenAI up to four times, so Heffy can start acting sooner, before the final transcript of the whole request. Each of those extra calls is a paid one. A model on this PC keeps your voice here.",
        "Key saved",
        "Your own server",
        "Your own server",
        "Any OpenAI-compatible speech server, like a Whisper server on your network. Your voice goes only there.",
        "Spoken replies",
        "Speak replies",
        "Off by default. Answers are always written on screen; this reads them out loud too.",
        "Voice engine",
        "OpenAI voices are not in the Windows app yet, so Windows speaks the replies.",
        "On this PC",
        "OpenAI (cloud)",
        "Voice",
        "Default",
        "Rate",
        "Slow",
        "Fast",
        "Spoken by Windows on this PC: no key, nothing leaves your computer. The talk keys or Esc stop it at once."
    ],
    [
        "Heffy",
        "Connected to OpenRouter",
        "General",
        "Models & keys",
        "Voice",
        "Companion",
        "Privacy",
        "System",
        "System",
        "App language",
        "Language of Heffy’s windows",
        "Automatic follows the display language of Windows. A change applies to every open window at once.",
        "Automatic (as in Windows)",
        "English",
        "Русский",
        "Text size",
        "Default",
        "A",
        "A",
        "Small",
        "Default",
        "Large",
        "Extra large",
        "Font",
        "Segoe UI Variable",
        "The Windows font",
        "Atkinson Hyperlegible",
        "Letters that never look alike",
        "Lexend",
        "Wide and easy to follow",
        "Source Sans 3",
        "Narrow, fits more words",
        "Every size and font fits. A long text scrolls inside its own box, and the buttons stay in view.",
        "Preview",
        "Light",
        "Dark",
        "Heffy",
        "Waiting for you",
        "24",
        "Heffy asks first",
        "Send this email to Anna Petrova?",
        "Hi Anna,\n\nHere is the March invoice from Northwind for your records. The PDF is attached.\n\nThanks,\nSam",
        "Don’t send",
        "Allow",
        "Click Allow. Voice can’t approve this.\nNo answer counts as No.",
        "Keys",
        "Talk (hold)",
        "Hold to talk from any app. Let go and Heffy acts.",
        "Ctrl",
        "+",
        "Space",
        "Change",
        "Open Heffy",
        "Opens this panel from any app, even when the tray icon is hidden.",
        "Alt",
        "+",
        "Shift",
        "+",
        "Space",
        "Change",
        "Stop everything",
        "Always on and cannot be changed.",
        "Esc",
        "+",
        "Esc",
        "Shortcuts Windows already uses (Alt+Tab, Win+L, Ctrl+C and others) are refused. A shortcut another program holds is named here. ",
        "Updates",
        "Heffy 0.2.5",
        "Heffy has not checked for updates yet.",
        "Check now",
        "This copy was not installed with the Heffy installer, so it cannot update itself. Check now still tells you when a new version is out.",
        "Heffy installs an update only when it is signed with Heffy’s own key and every byte matches what that key signed.",
        "Releases",
        "Every version with its notes and SHA256SUMS.",
        "Open releases",
        "Heffy",
        "Version 0.2.5. A voice and screen assistant for Windows.",
        "Open source",
        "Source code",
        "Heffy is free and open source under the MIT licence.",
        "Open on GitHub",
        "Open-source licences",
        "The licences of Heffy and of the software it includes.",
        "Show licences",
        "Diagnostics",
        "Export diagnostics",
        "A zip of Heffy’s facts, settings and logs from this PC, with keys and passwords removed. You choose where it is saved; nothing is sent anywhere.",
        "Export diagnostics",
        "Setup",
        "Setup",
        "Runs the first-run setup again. Your settings and consent stay.",
        "Run setup again"
    ],
    [
        "Heffy",
        "Connected to OpenRouter",
        "General",
        "Models & keys",
        "Voice",
        "Companion",
        "Privacy",
        "System",
        "Privacy",
        "Send anonymous crash reports",
        "When Heffy crashes, it sends the app version, the Windows build, the processor architecture, the error code, the stack frames with user names and file paths removed, and a random report number. Nothing is sent unless you turn this on.",
        "Privacy policy",
        "What a crash report holds, how long it is kept and how to turn it off.",
        "Read the privacy policy"
    ]
]

ENGLISH_HISTORY = [
    {
        "texts": [
            "History",
            "No tasks yet",
            "No tasks yet. Ask Heffy for something and it shows up here."
        ],
        "titles": [
            "Search tasks",
            "placeholder:Search tasks",
            "Tasks"
        ]
    },
    {
        "texts": [
            "History",
            "Earlier",
            "Пример задачи",
            "08:00 AM · Drive · Heard by voice · On this PC",
            "2.0 s",
            "Вторая задача",
            "08:00 AM · Dry-run",
            "12 s",
            "Пример задачи",
            "Done",
            "Dec 21 08:00 AM",
            "·",
            "Drive",
            "·",
            "Heard by voice",
            "·",
            "On this PC",
            "·",
            "1 step",
            "·",
            "2.0 s",
            "1",
            "Готово",
            "Replay in Dry-run",
            "Copy log"
        ],
        "titles": [
            "Search tasks",
            "placeholder:Search tasks",
            "Tasks",
            "Heard after the wake word, not typed or said with the talk key. Any voice near the microphone can say the name.",
            "Heffy ran this command itself. No AI model was asked.",
            "Runs the same request again as a dry run: it plans and clicks nothing."
        ]
    }
]
