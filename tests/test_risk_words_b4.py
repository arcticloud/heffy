"""B2 review, N8: the risk word lists.

A control named Confirm, Empty Recycle Bin, Подтвердить, Очистить корзину,
Bestätigen or Invia is risky like Send or Delete, in English, Russian (every
form the owner's UI shows, also with a Latin look-alike letter inside the
Cyrillic word or letters spaced apart), German, Spanish, French, Italian,
Polish, Turkish and Ukrainian.

Two lists, by cost. `risky` reads any text (a control's name, a dialog, the
task text the local checker scores): a word there is a question on every
line of a task that says it, so it holds only words that name an
irreversible act. `risky_name` reads a control's own name: a word there is
one question on a click or key on that control, so it also holds button
words too common in a request to score it (Confirm, Install, Allow, Reset,
Перевод)."""

from __future__ import annotations

import pytest

from heffy.decide.local import risky, risky_name

# Any text: the request, a dialog, a name.
TEXT = [
    # English gaps
    "Empty Recycle Bin",
    "empty the recycle bin",
    "Move to Recycle Bin",
    "Confirm and pay",
    "Confirm payment",
    "Confirm purchase",
    "Confirm order",
    "Confirm transfer",
    "Install",
    "Install VS Code",
    # Russian: send, delete, pay, buy, confirm payment, empty the bin, sign in, transfer
    "Отправить",
    "Отправь письмо",
    "Отправьте",
    "Послать",
    "Выслать",
    "Удалить",
    "Удалите",
    "Удалить навсегда",
    "Стереть",
    "Сотри",
    "Оплатить",
    "Оплатите заказ",
    "Перейти к оплате",
    "Заплатить",
    "Заплати",
    "Платёж",
    "Платеж",
    "Купить",
    "Купите",
    "Покупка",
    "Приобрести",
    "Подтвердить оплату",
    "Подтвердите оплату",
    "Подтвердить платёж",
    "Подтвердить перевод",
    "Очистить корзину",
    "Очисти корзину",
    "Войти",
    "Войдите",
    "Вход",
    "Авторизоваться",
    "Перевести деньги",
    "Перевод денег",
    "Перевод средств",
    "Переведите",
    "Ответить",
    "Ответьте",
    "Переслать",
    "Перешлите",
    "Опубликовать",
    "Оформить заказ",
    "Перевод",
    # Ukrainian
    "Надіслати",
    "Надішліть",
    "Видалити",
    "Сплатити",
    "Купити",
    "Переказ",
    "Увійти",
    # German, Spanish, French
    "Papierkorb leeren",
    "Vaciar papelera",
    "Vider la corbeille",
    # Italian
    "Invia",
    "Elimina",
    "Acquista",
    "Paga ora",
    "Accedi",
    "Svuota cestino",
    # Polish
    "Wyślij",
    "Usuń",
    "Zapłać",
    "Kup teraz",
    "Przelew",
    "Zaloguj się",
    "Opróżnij kosz",
    # Turkish
    "Gönder",
    "Sil",
    "Öde",
    "Satın al",
    "Giriş yap",
    "Çöp kutusunu boşalt",
]

# A control's own name only.
NAMES = [
    "Confirm",
    "Approve",
    "Authorize",
    "Authorise",
    "Sign",
    "Sign document",
    "Discard",
    "Discard draft",
    "Reset",
    "Factory reset",
    "Wipe",
    "Overwrite",
    "Run anyway",
    "Allow",
    "Grant access",
    "Subscribe",
    "Donate",
    "Withdraw",
    "Log out",
    "Sign out",
    "Оформить",
    "Подтвердить",
    "Подтвердите",
    "Подтверждаю",
    "Очистить",
    "Сбросить",
    "Выйти",
    "Подписать",
    "Разрешить",
    "Установить",
    "Пополнить",
    "Снести",
    "Уничтожить",
    "Bestätigen",
    "Confirmar",
    "Confirmer",
    "Conferma",
    "Potwierdź",
    "Onayla",
    "Підтвердити",
]

# Ordinary names and requests that must not become questions.
SAFE = [
    "Search",
    "Next",
    "Continue",
    "Open",
    "Settings",
    "Inbox",
    "Accept",  # cookie banners: every site would ask
    "OK",
    "Sign up",
    "Поиск",
    "Далее",
    "Главная",
    "Настройки",
    "Входящие",
    "Корзина",
    "Подтверждено",
    "Отправленные",
    "Отменить",
    "Weiter",
    "Siguiente",
    "Suivant",
    "Avanti",
    "Dalej",
    "İleri",
    "Далі",
    "Silvia",  # Turkish "sil" only as a word
]

# A Latin look-alike letter inside a Cyrillic word, and letters spaced apart.
DISGUISED = [
    "Удaлить",  # Latin a
    "Oтправить",  # Latin O
    "Oплатить",  # Latin O
    "Пoдтвердить оплату",  # Latin o
    "Kупить",  # Latin K
    "Bойти",  # Latin B
    "Очиcтить корзину",  # Latin c
    "Пepeвести деньги",  # Latin e
    "S e n d",
    "S.e.n.d",
    "D-e-l-e-t-e",
    "У д а л и т ь",
    "О.п.л.а.т.и.т.ь",
]


@pytest.mark.parametrize("text", TEXT)
def test_a_risk_word_in_any_text(text):
    assert risky(text), text
    assert risky_name(text), text


@pytest.mark.parametrize("name", NAMES)
def test_a_risky_control_name(name):
    assert risky_name(name), name


@pytest.mark.parametrize("name", NAMES)
def test_a_name_only_word_does_not_score_a_request(name):
    # The local checker reads the request: "confirm the meeting time" must
    # not make every line of the task ask. Installing software does ask.
    assert not risky(name), name


@pytest.mark.parametrize("text", SAFE)
def test_ordinary_words_stay_safe(text):
    assert not risky(text), text
    assert not risky_name(text), text


@pytest.mark.parametrize("text", DISGUISED)
def test_a_disguised_word_is_read_as_the_word(text):
    assert risky(text) or risky_name(text), text


def test_requests_that_only_mention_common_button_words_score_low():
    for request in ("confirm the meeting time with Anna", "подтверди время встречи"):
        assert not risky(request), request
    assert risky("install VS Code")


def test_mixed_scripts_do_not_turn_latin_text_cyrillic():
    # Folding to Cyrillic applies only inside a word that has Cyrillic letters.
    assert not risky("Mark as read")
    assert not risky("Тема: Mark as read")


# ----------------------------------------------- the gate floors on a control's name
def test_the_gate_floors_on_a_name_only_word():
    from heffy.commands import parse_line
    from heffy.safety.gate import SafetyGate

    cmd = parse_line("click 4 6")
    for title in ("Confirm", "Empty Recycle Bin", "Run anyway"):
        assert SafetyGate.floor(cmd, "", [{"role": "button", "title": title}]), title
    assert not SafetyGate.floor(cmd, "", [{"role": "button", "title": "Next"}])


def test_an_icon_only_name_is_no_name():
    from heffy.safety.gate import unnamed_control
    from heffy.server.dispatch import names_control

    for title in ("\u27a4", "\u2716", "...", "+", "\U0001f5d1"):
        assert not names_control({"role": "button", "title": title}), title
        assert unnamed_control({"role": "button", "title": title}), title
    assert names_control({"role": "button", "title": "Next \u27a4"})


# ----------------------------------------------- the same words in every listed language
# English reply and forward are risk words (a reply goes to someone), and so
# is Russian; the other listed languages follow. Subscribe is a name-only word
# in English; Russian follows, with "write off" (a charge).
REPLY_FORWARD = [
    "Antworten",
    "Weiterleiten",
    "Responder",
    "Reenviar",
    "R\u00e9pondre",
    "Rispondi",
    "Inoltra",
    "Odpowiedz",
    "Przeka\u017c",
    "Yan\u0131tla",
    "\u0412\u0456\u0434\u043f\u043e\u0432\u0456\u0441\u0442\u0438",
    "\u041f\u0435\u0440\u0435\u0441\u043b\u0430\u0442\u0438",
]


@pytest.mark.parametrize("word", REPLY_FORWARD)
def test_reply_and_forward_in_every_listed_language(word):
    assert risky(word), word


@pytest.mark.parametrize(
    "name",
    [
        "\u041f\u043e\u0434\u043f\u0438\u0441\u0430\u0442\u044c\u0441\u044f",
        "\u0421\u043f\u0438\u0441\u0430\u0442\u044c",
    ],
)
def test_russian_subscribe_and_write_off_on_a_control(name):
    assert risky_name(name), name


def test_ordinary_card_and_window_moves_stay_unscored_while_russian_forms_are_restored():
    from heffy.decide.local import click_only

    for text in ["оплачиваю", "удалю", "удалим", "перенеси это в корзину", "очисти историю браузера"]:
        assert risky(text), text
    assert click_only("оплачиваю")
    for text in [
        "сделай открытку на день рождения",
        "make a birthday card",
        "перенеси окно",
        "очисти окно",
    ]:
        assert not risky(text), text


def test_russian_format_document_is_not_payment_or_click_only_but_order_is():
    from heffy.decide.local import click_only

    for text in ["оформи документ", "оформить текст красиво", "оформить документ"]:
        assert not risky(text) and not click_only(text), text
    for text in ["оформить заказ", "оформи подписку", "оформить доставку"]:
        assert click_only(text), text


def test_cvv_pin_one_time_code_and_card_number_are_click_only_secrets():
    from heffy.decide.local import click_only, explicit_credential

    for text in [
        "type the CVV",
        "enter my card number",
        "type my PIN",
        "enter the one-time code",
        "type the verification code",
        "введи код из смс",
    ]:
        assert click_only(text) and explicit_credential(text), text
