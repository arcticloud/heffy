"""Exact spoken site alias: Pinterest / Пинтерест / Пинтерес opens the site.

Only the whole unquoted target after an open verb (English "open" or the
Russian open verbs of the phrase table), with optional sentence final period
and existing politeness, becomes the fixed https://www.pinterest.com open.
Bare names, quotes, appended words/commands, negation, other targets and
normal domains keep their old handling. No Cyrillic in the source: Russian
phrases come as escapes.
"""

from heffy import instant
from test_early_act_talk import LAUNCH, WordsSTT, finish, make_rig, run

URL = "https://www.pinterest.com"

RU_OPEN = "\u043e\u0442\u043a\u0440\u043e\u0439"  # открой
RU_OPEN_INF = "\u043e\u0442\u043a\u0440\u044b\u0442\u044c"  # открыть
RU_LAUNCH = "\u0437\u0430\u043f\u0443\u0441\u0442\u0438"  # запусти
RU_PLEASE = "\u043f\u043e\u0436\u0430\u043b\u0443\u0439\u0441\u0442\u0430"  # пожалуйста
PINTEREST = "\u041f\u0438\u043d\u0442\u0435\u0440\u0435\u0441\u0442"  # Пинтерест
PINTERES = "\u041f\u0438\u043d\u0442\u0435\u0440\u0435\u0441"  # Пинтерес
RU_NE = "\u043d\u0435"  # не
RU_AND = "\u0438"  # и
RU_THEN = "\u043f\u043e\u0442\u043e\u043c"  # потом
RU_SITE = "\u0441\u0430\u0439\u0442"  # сайт
RU_CHROME = "\u0425\u0440\u043e\u043c"  # Хром


def test_aliases_after_open_become_the_fixed_https_site():
    positives = (
        ("open Pinterest", "en"),
        ("Open PINTEREST.", "en"),
        ("open Pinterest!", "en"),
        ("please open Pinterest", "en"),
        ("hey heffy, open Pinterest please", "en"),
        ("can you open pinterest.", "en"),
        (f"{RU_OPEN} {PINTERES}.", "ru"),
        (f"{RU_OPEN} {PINTEREST}", "ru"),
        (f"{RU_OPEN} Pinterest.", "ru"),
        (f"{RU_OPEN.upper()} {PINTERES.upper()}", "ru"),
        (f"{RU_PLEASE}, {RU_OPEN} {PINTERES}", "ru"),
        (f"{RU_OPEN} {PINTERES} {RU_PLEASE}.", "ru"),
        (f"{RU_OPEN_INF} {PINTEREST}", "ru"),
        (f"{RU_LAUNCH} {PINTERES}.", "ru"),
        (f"{RU_OPEN} {PINTERES}!", "ru"),
        (f"{RU_PLEASE}, {RU_OPEN} {PINTEREST}!", "ru"),
    )
    for said, lang in positives:
        intent = instant.match(said)
        assert intent == instant.Intent("open", text=URL, lang=lang), said
        assert instant.launchable(intent.text), said
        lines = instant.plan(intent, 640, 400)
        assert len(lines) == 1 and lines[0].startswith("open ") and URL in lines[0], said


def test_bare_names_quotes_and_appended_requests_never_alias():
    for said in (
        "Pinterest",
        PINTEREST,
        PINTERES,
        'open "Pinterest"',
        f'{RU_OPEN} "{PINTERES}"',
        "open Pinterest and Chrome",
        "open Pinterest then type hello",
        "open Pinterest and type hello",
        "open Pinterest; open Chrome",
        f"{RU_OPEN} {PINTERES} {RU_AND} Chrome",
        f"{RU_OPEN} {PINTERES}, Chrome",
        f"{RU_OPEN} {PINTERES} {RU_THEN} Chrome",
        f"{RU_OPEN} {RU_NE} {PINTERES}",
        f"{RU_NE} {RU_OPEN} {PINTERES}",
    ):
        assert instant.match(said) is None, said
    for said in (
        "open not Pinterest",
        f"{RU_OPEN} \u00ab{PINTERES}\u00bb",
        f"{RU_OPEN} \u201c{PINTERES}\u201d",
        f"{RU_OPEN} {PINTERES} {RU_AND}",
        f"{RU_OPEN} {PINTERES} {RU_PLEASE} {RU_THEN}",
    ):
        intent = instant.match(said)
        assert intent is None or intent.text != URL, said


def test_marks_a_kind_word_and_please_do_not_hide_the_site():
    for said in (
        "open Pinterest site",
        f"{RU_OPEN} {PINTERES} {RU_SITE}",
        f"{RU_OPEN} {PINTERES}?",
        f"{RU_OPEN} {PINTERES}??",
        f"{RU_OPEN} {PINTERES}..",
        f"{RU_OPEN} {PINTERES}!!",
        f"{RU_OPEN} {PINTERES}?!",
        f"{RU_PLEASE} {RU_OPEN} {PINTERES}",
    ):
        assert instant.match(said).text == URL, said


def test_normal_domains_and_other_targets_keep_their_own_open():
    cases = (
        ("open pinterest.com", "https://pinterest.com", "en"),
        ("open pinterest.com.", "https://pinterest.com", "en"),
        ("open https://www.pinterest.com/path", "https://www.pinterest.com/path", "en"),
        ("open notpinterest.com", "https://notpinterest.com", "en"),
        (f"{RU_OPEN} pinterest.com", "https://pinterest.com", "ru"),
        (f"{RU_OPEN} pinterest.com.", "https://pinterest.com", "ru"),
    )
    for said, want, lang in cases:
        assert instant.match(said) == instant.Intent("open", text=want, lang=lang), said
    assert instant.match("open Chrome") == instant.Intent("open", text="Chrome")
    assert instant.match(f"{RU_OPEN} {RU_CHROME}") == instant.Intent("open", text="Google Chrome", lang="ru")


def test_the_alias_keeps_one_launch_grant(monkeypatch):
    async def go():
        said = f"{RU_OPEN} {PINTERES}"
        rig = make_rig(monkeypatch, WordsSTT(static=said, final=said), caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == [said], "the alias starts once while the person speaks"
        await rig.release()
        await finish(rig)
        assert rig.started() == [said], "the completed request does not open a second time"
        assert len(rig.instants) == 1, "one launch grant"
        kind, target, launch = rig.instants[0]
        assert (kind, target) == ("open", URL)
        assert launch, "the exact site alias is one direct launch"
        assert rig.brains == [], "no planner task for the exact site alias"

    run(go())
