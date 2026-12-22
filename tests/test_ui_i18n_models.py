"""Russian Settings menu, General, Companion and Models & keys."""

from __future__ import annotations

import json
import subprocess

from i18n_helpers import APP_JS, merged, ru_files
from test_ui_i18n_panel import PANEL_DRIVER, _run_panel


def render_settings(tmp_path, lang, patches=None):
    # Use the panel's fake DOM, the real Settings page and the real language layer.
    driver = (
        PANEL_DRIVER.replace("dataset.page = 'panel'", "dataset.page = 'settings'")
        .replace("new FakeText('{}');", "new FakeText(JSON.stringify(spec.companions));")
        .replace("for (const c of e.children)", "for (const c of (e.children || []))")
        .replace(
            "  results.push(snapshot());",
            "  window.dispatchEvent(new CustomEvent('ff-nav', { detail: patch.tab }));\n  results.push(snapshot());",
        )
        .replace(
            "process.stdout.write(JSON.stringify({ results, missing }));",
            "process.stdout.write(JSON.stringify({ results, missing, errors: posted.filter(p => p.type === 'ui_error') }));",
        )
    )
    companion_dir = APP_JS.parent.parent / "companions"
    companions = []
    for path in sorted(companion_dir.glob("*.json")):
        if path.name != "mark.json":
            data = json.loads(path.read_text(encoding="utf-8"))
            data.pop("states", None)
            companions.append(data)
    settings = {
        "provider": "openrouter:google/gemini-3.1-flash-lite",
        "decider": "local",
        "live_provider": "gemini-live:gemini-4-live",
        "companion": "paper-plane",
        "countdown": 12,
        "voice_language": "auto",
        "stt": "openai:gpt-4o-mini-transcribe",
        "ui_language": lang,
        "show_buddy": True,
        "private_app": "Notepad",
        "capture_mode": "private",
    }
    view = {
        "settings": settings,
        "keys": [{"env": "OPENROUTER_API_KEY", "set": False}, {"env": "OPENAI_API_KEY", "set": True}],
        "ui": {"apps": ["Notepad"], "talk": "Ctrl+Space", "open": "Alt+Shift+Space"},
        "on_this_pc": {"total_mb": 3000, "need_mb": 3000},
    }
    views = [dict(view, tab=tab) for tab in ("general", "models", "companion")]
    if patches is not None:
        views = [dict(view, **patch) | {"settings": dict(settings, **patch.get("settings", {}))} for patch in patches]
    spec = {
        "views": views,
        "lang": lang,
        "table": merged() if lang == "ru" else {},
        "companions": {"companions": companions},
    }
    js = tmp_path / "driver.js"
    js.write_text(driver, encoding="utf-8")
    data = tmp_path / "spec.json"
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


# English text captured from the Settings page before the localization edits.
ENGLISH_TEXT = [
    [
        "Heffy",
        "Connected to OpenRouter",
        "General",
        "Models & keys",
        "Voice",
        "Companion",
        "Privacy",
        "System",
        "General",
        "Behaviour",
        "Mode",
        "Shows what it would do. It still opens apps, folders and links you ask for directly.",
        "Dry-run",
        "Background",
        "Drive",
        "Guide",
        "What leaves your PC",
        "Share",
        "Whole screen sends every window on the display you use. Private mode sends one app.",
        "Whole screen",
        "Private: one app",
        "App to share",
        "Only this app’s windows are sent. Everything else is blacked out.",
        "Pick an app",
        "Notepad",
        "Refresh",
        "Let the model see Heffy",
        "When this is on, the companion, pills and panel show in the screenshots the model sees. When it is off, Heffy hides them only while it takes a screenshot for the model; your own screenshots still show Heffy.",
        "Private: Notepad only, shared with OpenRouter and OpenAI when you ask.",
        "Safety",
        "Ask before sending, deleting, paying or entering a password",
        "Everything else runs without asking. Off: Heffy never asks.",
        "Countdown",
        "How long a confirmation waits before Heffy takes it as Don’t send. 12 seconds by default; a long text waits up to 15 seconds.",
        "−",
        "12 s",
        "+",
        "Allow Drive mode",
        "Drive uses your real mouse and keyboard. Press Esc twice to stop.",
        "Stop everything",
        "Always on, in every app.",
        "Esc",
        "+",
        "Esc",
        "Startup and memory",
        "Open Heffy when I sign in",
        "Remember my recent tasks and preferences",
        "Kept on this PC. A short summary goes to your model with each request.",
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
        "Models & keys",
        "Brain",
        "I think with gemini-3.1-flash-lite (through OpenRouter).",
        " It plans every step, and it must read images, because it sees your screen.",
        "gemini-3.1-flash-lite",
        "Change",
        "Model",
        "The model I think with. I check it with the saved key when you pick another one, or choose Other… and type a name.",
        "google/gemini-3.1-flash-lite — Recommended",
        "Other…",
        "Provider",
        "No key saved",
        "How do I get a key?",
        "1.",
        "Open openrouter.ai/keys",
        " ",
        "and sign in, or create an account.",
        "2.",
        "Create a key. Give it a name, and a credit limit if you want one.",
        "3.",
        "Copy the key and paste it here. OpenRouter shows the whole key only once.",
        "The key starts with ",
        "sk-or-v1-",
        ".",
        "Some models are free, with a daily limit. For the others, add credits under Settings, Credits.",
        "OpenRouter",
        "Switch",
        "Status",
        "Connected",
        "Live mode",
        "Live talk needs a Gemini key.",
        "Add Gemini key",
        "Live model",
        "The model I talk with while Live is on.",
        "gemini-live:gemini-4-live",
        "The older Gemini Live model. Heffy uses it by itself when the newer one cannot connect.",
        "Gemini Live",
        "Gemini Live, talks and listens at once",
        "Gemini Live (older model)",
        "OpenAI Realtime",
        "Offline",
        "Keep it on this PC",
        "Heffy downloads two models, 3.0 GB in all: one reads the screen, the other hears you. After that nothing leaves this computer, and Heffy works with the internet off.",
        "Download 3.0 GB",
        "Qwen3-VL 2B",
        "Reads the screen and finds where to click",
        "Speech model",
        "Writes down what you say",
        "More",
        "Safety check and the brain",
        "The model that judges risky steps, and where the brain runs",
        "OpenRouter",
        "OPENROUTER_API_KEY",
        "How do I get a key?",
        "1.",
        "Open openrouter.ai/keys",
        " ",
        "and sign in, or create an account.",
        "2.",
        "Create a key. Give it a name, and a credit limit if you want one.",
        "3.",
        "Copy the key and paste it here. OpenRouter shows the whole key only once.",
        "The key starts with ",
        "sk-or-v1-",
        ".",
        "Some models are free, with a daily limit. For the others, add credits under Settings, Credits.",
        "Save",
        "OpenAI",
        "OPENAI_API_KEY",
        "How do I get a key?",
        "Saved",
        "Replace",
        "Remove",
        "Keys are kept in Windows Credential Manager. Heffy never shows a saved key again, and hands the keys of the model and the speech to text you picked (and the OpenAI key, if saved) only to the brain it starts on this PC, as that process’s environment: never over the network, never to files or logs. Saving a key restarts that brain.",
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
        "Companion",
        "Paper plane",
        "A folded paper plane. Its sharp nose is where it clicks.",
        "Paper crane",
        "A folded paper crane. The tip of its beak is where it clicks.",
        "Paper arrow",
        "A folded paper arrow. Its sharp point is where it clicks.",
        "Cat paw",
        "A striped cat paw. The tip of its claw is where it clicks.",
        "Dog paw",
        "A fluffy dog paw. The tip of its claw is where it clicks.",
        "Gecko",
        "A gecko's hand. The round tip of its long finger is where it clicks.",
        "Hedgehog",
        "A small hedgehog. The tip of its nose is where it clicks.",
        "Robot pincer",
        "A little robot with a pincer arm. The tip of its pincer is where it clicks.",
        "Robot glove",
        "A robot in a white glove. The tip of its finger is where it clicks.",
        "No companion",
        "Nothing next to your pointer. The panel and the tray icon still show what Heffy is doing.",
        "Real size, on a light and a dark window",
        "Idle",
        "Listening",
        "Thinking",
        "Working",
        "Asking",
        "Done",
        "Stopped",
        "Error",
        "On your screen",
        "Follow my cursor instead of resting in the corner",
        "Let Heffy draw on my screen",
        "Boxes, arrows, numbered steps and written answers. Esc clears them.",
    ],
]


# Names, model IDs and key names remain as provided.
NAMES = {
    "Jev Lindqvist",
    "OpenRouter",
    "Heffy",
    "Notepad",
    "Esc",
    "OPENROUTER_API_KEY",
    "OpenAI",
    "OPENAI_API_KEY",
    "gemini-3.1-flash-lite",
    "google/gemini-3.1-flash-lite",
    "OpenAI gpt-6-luna",
    "Gemini Live",
    "OpenAI Realtime",
    "gemini-live:gemini-4-live",
    "gsk_",
    "whisper-large-v3-turbo",
    "Groq",
    "assemblyai-stt-3-7",
    "AssemblyAI",
    "nova-3",
    "Deepgram",
    "gemini-3.5-flash-lite",
    "Gemini",
    "gpt-4o-mini-transcribe",
    "whisper-1",
    "Segoe UI Variable",
    "Atkinson Hyperlegible",
    "Lexend",
    "Source Sans 3",
    "Ctrl",
    "Space",
    "Alt",
    "Shift",
}


# T-ru2 owns these strings, including the brain's shared thinksWith line.
T_RU2 = {
    "I think with gemini-3.1-flash-lite (through OpenRouter).",
    "System default",
    "Microphone access",
    "Windows asks once for desktop apps: Settings > Privacy & security > Microphone.",
    "Opens while you hold the talk keys, and stays open while Live or listening for the name is on.",
    "24 kHz mono, 40 ms chunks",
    "Format",
    "3 to 20 letters, Latin or Cyrillic. A rare name with clear sounds works best; everyday words are refused.",
    "Sensitivity",
    "Answers only a clear name. Fewer false starts.",
    "Low",
    "Normal",
    "Answers a quiet or quick name. More false starts.",
    "High",
    "Normal is right for most rooms.",
    "Sound when it hears the name",
    "A short soft sound, then say your request.",
    "Name detector",
    "Two small models, English and Russian. Downloaded once, then it works offline.",
    "Test the name",
    "Not sure I hear you? Say the name and I will tell you what I hear.",
    "Listen for the name",
    "The language you speak. Helps speech to text and the model.",
    "While you are still speaking after the name, what you said so far may go to OpenAI up to four times, so Heffy can start acting sooner, before the final transcript of the whole request. Each of those extra calls is a paid one. A model on this PC keeps your voice here.",
    "Default",
    "Speech rate",
    "Spoken by Windows on this PC: no key, nothing leaves your computer. The talk keys or Esc stop it at once.",
    "Speak replies",
    "Off by default. Answers are always written on screen; this reads them out loud too.",
    "Voice engine",
    "OpenAI (cloud)",
    "OpenAI voices are not in the Windows app yet, so Windows speaks the replies.",
    "Slow",
    "Fast",
    "Rate",
    "Spoken replies",
    "Run setup again",
    "Setup",
    "Runs the first-run setup again. Your settings and consent stay.",
    "Small",
    "Large",
    "Extra large",
    "Text size",
    "The Windows font",
    "Letters that never look alike",
    "Wide and easy to follow",
    "Narrow, fits more words",
    "Font",
    "Preview theme",
    "Light",
    "Dark",
    "Send this email to Anna Petrova?",
    "Hi Anna,\n\nHere is the March invoice from Northwind for your records. The PDF is attached.\n\nThanks,\nSam",
    "Preview of the panel",
    "Preview",
    "Every size and font fits. A long text scrolls inside its own box, and the buttons stay in view.",
    "Restore Ctrl+Space",
    "Talk (hold)",
    "Hold to talk from any app. Let go and Heffy acts.",
    "Open Heffy",
    "Opens this panel from any app, even when the tray icon is hidden.",
    "Always on and cannot be changed.",
    "Keys",
    "Shortcuts Windows already uses (Alt+Tab, Win+L, Ctrl+C and others) are refused. A shortcut another program holds is named here. ",
    "Version 0.2.5. A voice and screen assistant for Windows.",
    "Open folder",
    "Export diagnostics",
    "Open on GitHub",
    "Source code",
    "Heffy is free and open source under the MIT licence.",
    "Show licences",
    "Open-source licences",
    "The licences of Heffy and of the software it includes.",
    "Open source",
    "A zip of Heffy’s facts, settings and logs from this PC, with keys and passwords removed. You choose where it is saved; nothing is sent anywhere.",
    "Diagnostics",
    "When Heffy crashes, it sends the app version, the Windows build, the processor architecture, the error code, the stack frames with user names and file paths removed, and a random report number. Nothing is sent unless you turn this on.",
    "Read the privacy policy",
    "Privacy policy",
    "What a crash report holds, how long it is kept and how to turn it off.",
}


REFERENCE = {
    "General": "Общие",
    "Models & keys": "Модели и ключи",
    "Privacy": "Конфиденциальность",
    "System": "Система",
    "No brain connected": "Мозг не подключён",
    "A new version of Heffy is available": "Вышла новая версия Heffy",
    "Brain model": "Модель мозга",
    "Provider": "Сервис",
    "Switch": "Сменить",
    "Status": "Состояние",
    "Connected": "Подключено",
    "Connected, not verified": "Подключено, но не проверено",
    "Decider": "Кто проверяет риск",
    "Safety decider": "Проверка на риск",
    "Live model": "Модель для живого разговора",
    "On this PC (no key)": "На этом компьютере, ключ не нужен",
    "The planner model": "Та же модель, что и мозг",
    "Save": "Сохранить",
    "Saved": "Сохранено",
    "Paste the key": "Вставьте ключ",
    "No key saved": "Ключа нет",
    "Key saved in Credential Manager": "Ключ сохранён в Диспетчере учётных данных",
    "For developers": "Для разработчиков",
    "Where the app finds its brain": "Где приложение ищет свой мозг",
    "Brain URL": "Адрес мозга",
    "Offline": "Без интернета",
    "More": "Ещё",
    "Start the brain automatically": "Запускать мозг автоматически",
    "On your screen": "На вашем экране",
    "Let Heffy draw on my screen": "Разрешить Heffy рисовать на экране",
    "Play all": "Показать все",
    "Paper plane": "Бумажный самолётик",
    "Paper crane": "Бумажный журавлик",
    "Paper arrow": "Бумажная стрелка",
    "Cat paw": "Кошачья лапа",
    "Dog paw": "Собачья лапа",
    "Gecko": "Геккон",
    "Hedgehog": "Ёжик",
    "Robot pincer": "Робот с клешнёй",
    "Robot glove": "Робот в перчатке",
    "Right now I only show what I would do; I do nothing myself.": "Сейчас я только показываю, что можно сделать, а сам ничего не нажимаю.",
    "Want me to do tasks on your screen instead of only showing the steps? I still ask before anything dangerous.": "Хотите, чтобы я выполнял задачи на вашем экране, а не только показывал шаги? Перед всем опасным я по-прежнему спрошу.",
    "Switch to Do it": "Включить «Сделай»",
}


def test_reference_entries_are_verbatim():
    table = ru_files()["models"]
    assert {key: table[key] for key in REFERENCE} == REFERENCE


def test_english_settings_text_is_unchanged(tmp_path):
    result = render_settings(tmp_path, "en")
    assert result["errors"] == []
    assert [tab["texts"] for tab in result["results"]] == ENGLISH_TEXT


def test_settings_have_no_missing_russian_in_our_tabs(tmp_path):
    result = render_settings(tmp_path, "ru")
    assert result["errors"] == []
    unknown = set(result["missing"]) - NAMES - T_RU2
    assert not unknown, sorted(unknown)
    general, models, companion = [tab["texts"] for tab in result["results"]]
    assert "Общие" in general
    assert "12 с" in general
    assert "Подключено к OpenRouter" in general
    assert "Модели и ключи" in models
    assert "Сохранить" in models and "Сохранено" in models
    assert "Модель для живого разговора" in models
    assert "Спутник" in companion and "Бумажный самолётик" in companion
    for tab in result["results"]:
        assert not (set(tab["texts"]) | set(tab["titles"])) & REFERENCE.keys()


def test_models_with_missing_unverified_and_local_brains(tmp_path):
    patches = [
        {"tab": "models", "settings": {"provider": ""}, "brain": {"state": "stopped"}},
        {"tab": "models", "brain_unverified": True, "keys": [{"env": "OPENROUTER_API_KEY", "set": True}]},
        {"tab": "models", "settings": {"provider": "local:vision"}, "on_this_pc": {"active": True, "state": "missing"}},
        {
            "tab": "models",
            "settings": {"provider": "local:vision"},
            "on_this_pc": {"active": True, "state": "unavailable"},
        },
    ]
    result = render_settings(tmp_path, "ru", patches)
    assert result["errors"] == []
    missing, unverified, repair, unavailable = [tab["texts"] for tab in result["results"]]
    assert "Мозг не подключён" in missing
    assert "Не подключено" in missing
    assert "OpenRouter, не подключено" in unverified
    assert "Подключено, но не проверено" in unverified
    assert "Ключ сохранён в Диспетчере учётных данных" in unverified
    assert "Модель на этом компьютере нужно восстановить" in repair
    assert "Модель на этом компьютере не запускается" in unavailable


def test_panel_mode_hint_uses_ui_language():
    view = {
        "settings": {"voice_language": "en"},
        "background_hint": "confirm/test",
        "confirm": {"id": "test", "summary": "Send this?", "seconds_left": 12, "voice": True},
    }
    russian_voice = dict(view, settings={"voice_language": "ru"})
    preview = {
        "settings": {"voice_language": "en"},
        "background_hint": "task/test",
        "dry_run": {"task_id": "test", "line": "Example."},
    }
    english = _run_panel([view, russian_voice, preview])["results"]
    russian = _run_panel([view, russian_voice, preview], lang="ru", table=merged())["results"]
    question = (
        "Want me to do tasks on your screen instead of only showing the steps? I still ask before anything dangerous."
    )
    assert question in english[0]["texts"]
    assert "Turn it on" in english[0]["texts"]
    assert (
        "Хотите, чтобы я делал задачи на вашем экране, а не только показывал шаги? Перед опасным я всё равно спрошу."
        in english[1]["texts"]
    )
    for tab in russian[:2]:
        assert REFERENCE[question] in tab["texts"]
        assert "Включить" in tab["texts"]
    outcome = "Right now I only show what I would do; I do nothing myself."
    assert outcome in english[2]["texts"]
    assert REFERENCE[outcome] in russian[2]["texts"]
