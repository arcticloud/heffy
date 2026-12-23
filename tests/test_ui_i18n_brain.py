"""027-ru-onboarding-brain: Russian for the "connect a brain" steps (pay, sub, provider, key, model, more, custom, local, pc)."""

from __future__ import annotations

import re

from i18n_helpers import APP_JS, merged, ru_files

REFERENCE = {
    "I already have a brain.": "Мозг у меня уже есть.",
    "First, I need a brain to think with.": "Для начала мне нужен мозг, чтобы думать.",
    "You can keep it, or pick another way below.": "Его можно оставить или выбрать другой способ ниже.",
    "The brain is an AI model. How do you want to pay for it?": "Мозгом служит ИИ-модель. Как вы хотите за неё платить?",
    "Just looking around? {demo}, which shows a plan and never acts.": "Просто осматриваетесь? {demo}: она показывает план и никогда ничего не делает сама.",
    "Try the demo model": "Попробовать демо-модель",
    "Connected: {0}": "Подключено: {0}",
    "Heffy could not run its model check: {0}": "Проверить модель не получилось: {0}",
    "That works. I’m connected.": "Всё работает, я подключён.",
    "Waiting for you to sign in.": "Жду, пока вы войдёте в аккаунт.",
    "You’re signed in.": "Вы вошли в аккаунт.",
    "Let’s use your ChatGPT plan.": "Давайте воспользуемся вашей подпиской ChatGPT.",
    "Sign in with ChatGPT": "Войти через ChatGPT",
    "Use my ChatGPT plan": "Использовать мою подписку ChatGPT",
    "Which key do you have?": "Какой у вас ключ?",
    "No key yet? OpenRouter is the quickest to get.": "Ключа ещё нет? Быстрее всего получить его в OpenRouter.",
    "Checking…": "Проверяю…",
    "This takes a few seconds.": "Это займёт несколько секунд.",
    "Which model should I think with?": "С помощью какой модели мне думать?",
    "Where is your server?": "Где находится ваш сервер?",
    "Which app runs the model?": "В каком приложении работает модель?",
    "Done. Everything stays on this PC.": "Готово. Всё остаётся на этом компьютере.",
}

MAIN = [
    "I already have a brain.",
    "First, I need a brain to think with.",
    "The brain is an AI model. How do you want to pay for it?",
    "Let’s use your ChatGPT plan.",
    "Which key do you have?",
    "Which model should I think with?",
    "Search everything {0} has.",
    "Where is your server?",
    "Which app runs the model?",
    "Done. Everything stays on this PC.",
]

PRODUCTS = ["OpenRouter", "OpenAI", "Anthropic", "Gemini", "Codex", "Ollama"]
MONEY = ["$", "₽", "USD"]
CYR = re.compile(r"[\u0400-\u04FF]")


def test_reference_entries_are_in_the_brain_table():
    table = ru_files()["brain"]
    for key, value in REFERENCE.items():
        assert table.get(key) == value, key


def test_main_screens_have_russian_values():
    table = merged()
    for key in MAIN:
        assert key in table, key
        assert CYR.search(table[key]), (key, table[key])


def test_product_names_survive_in_russian_values():
    table = ru_files()["brain"]
    for key, value in table.items():
        for name in PRODUCTS:
            if name in key:
                assert name in value, (key, value, name)


def test_the_demo_sentence_is_built_with_nodes_and_keeps_the_slot():
    js = APP_JS.read_text(encoding="utf-8")
    assert "LX.nodes(" in js
    key = "Just looking around? {demo}, which shows a plan and never acts."
    table = ru_files()["brain"]
    assert "{demo}" in key
    assert key in table
    assert "{demo}" in table[key]


def test_no_value_adds_an_amount_of_money():
    table = ru_files()["brain"]
    for key, value in table.items():
        for token in MONEY:
            if token in value:
                assert token in key, (key, value, token)
