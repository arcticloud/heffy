"""The shared site catalog, spoken grammar, and direct open plans."""

import json
from pathlib import Path
from urllib.parse import quote

import pytest

from heffy import instant, sites
from heffy.commands import Rejected, parse_line, quote as quote_line
from test_early_act_wake import LAUNCH, finish, make_rig, run

CATALOG = json.loads((Path(__file__).resolve().parents[1] / "src/heffy/sites.json").read_text(encoding="utf-8"))[
    "sites"
]


@pytest.mark.parametrize("site", CATALOG, ids=lambda site: site["id"])
def test_all_site_names(site):
    url = site["url"]
    assert url.startswith("https://")
    assert sites.known_url(url)
    for name in site["names"]:
        assert sites.site_url(name.upper()) == url
        for verb, lang in (("open", "en"), ("открой", "ru")):
            assert instant.match(f"{verb} {name}.") == instant.Intent("open", text=sites.open_url(name), lang=lang)
        if template := site.get("search"):
            for spoken in site["names"] + site.get("in", []):
                assert sites.search_url(spoken, "cats & dogs") == template + "cats%20%26%20dogs"


def test_unique_names_and_installed_apps():
    names = [name for site in CATALOG for name in site["names"] + site.get("in", [])]
    assert len(names) == len(set(names))
    assert all(name == name.lower() and "ё" not in name for name in names)
    for app in ("telegram", "discord", "spotify", "steam", "notion", "figma", "whatsapp"):
        assert sites.site_url(app) is None
        assert instant.match(f"open {app}") == instant.Intent("open", text=app)
    assert sites.site_url("погода") == "https://yandex.ru/pogoda"
    assert instant.match("open weather") == instant.Intent("open", text="weather")


@pytest.mark.parametrize(
    ("said", "plain", "site"),
    [
        ("open Pin Arrest.", "open Pinterest", "pinterest"),  # Parakeet v3, measured
        ("open pin interest", "open Pinterest", "pinterest"),
        ("Please open you tube", "open Youtube", "youtube"),
        ("go to insta gram", "open Instagram", "instagram"),
        ("open Google calender", "open Google calendar", "google calendar"),
        ("open Google Meat", "open Google meet", "google meet"),
        ("открой пин терест", "открой Пинтерест", "pinterest"),
        ("а теперь открой там инста грамм", "открой Инстаграмм", "instagram"),
        ("abre pin arrest", "open Pinterest", "pinterest"),
    ],
)
def test_a_site_whose_name_was_written_by_ear(said, plain, site):
    assert instant.match(said).text == sites.site_url(site)
    # The app compares the open with these words, so they name the site as its own list does.
    assert instant.spoken_command(said) == plain
    assert instant.match(plain).text == sites.site_url(site)


def test_more_interesting_alone_is_pinterest_and_a_longer_request_is_not():
    # "Лучше открой Пинтерест" came out as "поинтереснее" and as "поинтерес" (measured).
    for heard in ("поинтереснее", "поинтерес"):
        assert instant.match(f"открой {heard}").text == sites.site_url("pinterest")
    for said in ("открой что-нибудь поинтереснее", "открой видео поинтереснее"):
        found = instant.match(said)
        assert found is None or found.text != sites.site_url("pinterest")


@pytest.mark.parametrize(
    "name",
    [
        "Revolt",  # an app, one letter from Revolut
        "Patron",
        "Google Ads",
        "Google Chat",
        "Google Play",
        "Google Earth",
        "Postman",
        "Bitwarden",
        "Photoshop Elements",
        "Sublime Text",
        "pin",
        "Notepad",
        "Discord",
    ],
)
def test_another_name_is_not_taken_for_a_site(name):
    assert sites.heard_name(name) is None
    assert not sites.known_url(instant.match(f"open {name}").text)


def test_a_name_as_near_to_two_sites_is_neither():
    assert sites.heard_name("mercadolibro") == "mercado libre"
    assert sites.heard_name("mercadolixre") is None


@pytest.mark.parametrize("verb", ["open", "go to", "visit", "open up", "launch", "start", "switch to"])
def test_english_open_forms(verb):
    assert instant.match(f"Please {verb} Google Maps, please!") == instant.Intent(
        "open", text=sites.site_url("google maps")
    )


@pytest.mark.parametrize(
    "verb",
    [
        "открой",
        "открыть",
        "запусти",
        "зайди на",
        "перейди на",
        "заходи на",
        "открой сайт",
        "открой мне",
        "зайди в",
        "заходи в",
        "зайди на сайт",
        "перейди на сайт",
        "открой мне сайт",
    ],
)
def test_russian_open_forms(verb):
    assert instant.match(f"Пожалуйста, {verb} Ютуб!") == instant.Intent(
        "open", text=sites.site_url("youtube"), lang="ru"
    )


@pytest.mark.parametrize(
    "said,site,query,lang",
    [
        ("search YouTube for cats", "youtube", "cats", "en"),
        ("search for cats on youtube", "youtube", "cats", "en"),
        ("search for cats in Pinterest", "pinterest", "cats", "en"),
        ("find cats on Reddit", "reddit", "cats", "en"),
        ("google cats & dogs", "google", "cats & dogs", "en"),
        ("найди на ютубе котов", "youtube", "котов", "ru"),
        ("найди в гугл картах кафе", "google maps", "кафе", "ru"),
        ("найди котов на пинтересте", "pinterest", "котов", "ru"),
        ("найди статьи в википедии", "википедия", "статьи", "ru"),
        ("search Wikipedia for cats", "wikipedia", "cats", "en"),
        (
            "найди на ютубе как приготовить настоящий украинский борщ с чесноком и пампушками",
            "youtube",
            "как приготовить настоящий украинский борщ с чесноком и пампушками",
            "ru",
        ),
        ("поищи наушники в озоне", "ozon", "наушники", "ru"),
        ("загугли котов", "google", "котов", "ru"),
        ("включи музыку на ютубе", "youtube", "музыку", "ru"),
        ("please search GitHub for C++ please", "github", "C++", "en"),
        ("Пожалуйста, найди на Яндексе цветы, пожалуйста!", "yandex", "цветы", "ru"),
    ],
)
def test_search_forms(said, site, query, lang):
    url = sites.search_url(site, query)
    template = next(s["search"] for s in CATALOG if site in s["names"])
    assert url == template + quote(query, safe="")
    found = instant.match(said)
    assert found == instant.Intent("open", text=url, lang=lang)
    assert sites.known_url(url)
    assert instant.launchable(url)
    assert parse_line(instant.plan(found, 640, 480)[0]).args["text"] == url


@pytest.mark.parametrize(
    "said",
    [
        "how do I open youtube?",
        "open the pod bay doors",
        "do not open youtube",
        "как открыть ютуб",
        "search for cats",
        "find cats",
        "search for cats on an unknown site",
        "search youtube for ",
        "search youtube for " + "a" * 121,
        "search youtube for cat\ndog",
        "search youtube for cat\tdog",
        "включи музыку на реддите",
        "найди на яндекс маркете телефон",
    ],
)
def test_near_misses(said):
    assert instant.match(said) is None


def test_query_bounds_and_urls():
    assert sites.search_url("google", "a" * 120)
    assert sites.known_url("https://www.youtube.com/results?search_query=%d0%ba")
    for query in ("", " ", "a" * 121, "cat\n", "cat\t"):
        assert sites.search_url("google", query) is None
    for url in (
        "https://www.youtube.com/",
        "https://www.youtube.com.evil.example",
        "https://www.youtube.com/results?search_query=",
        "https://www.youtube.com/results?search_query=cats&other=dogs",
        "https://www.youtube.com/results?search_query=%0A",
        "https://www.youtube.com/results?search_query=%FF",
        "https://www.youtube.com/path",
    ):
        assert not sites.known_url(url)


def test_open_up_app():
    assert instant.match("open up notepad") == instant.Intent("open", text="notepad")


def test_wikipedia_language():
    assert sites.site_url("wiki") == "https://en.wikipedia.org"
    assert sites.site_url("вики") == "https://ru.wikipedia.org"
    assert sites.search_url("википедии", "кот") == "https://ru.wikipedia.org/w/index.php?search=" + quote("кот")


def test_open_text_limit():
    prefix = "https://example.com/"
    url = prefix + "a" * (800 - len(prefix))
    assert instant.launchable(url)
    assert parse_line("open " + quote_line(url)).args["text"] == url
    assert not instant.launchable(url + "a")
    assert isinstance(parse_line("open " + quote_line(url + "a")), Rejected)
    assert instant.launchable("a" * 60)
    assert not instant.launchable("a" * 61)


@pytest.mark.parametrize(
    "said",
    [
        "open YouTube",
        "найди кота на ютубе",
        "найди на ютубе как приготовить настоящий украинский борщ с чесноком и пампушками",
        "öffne youtube",
        "유튜브 열어 줘",
        "افتح يوتيوب",
        "यूट्यूब खोलो",
    ],
)
def test_wake_request_launches_once_without_a_question(monkeypatch, said):
    async def go():
        rig = await make_rig(monkeypatch, said, static="Heffy " + said, caps=LAUNCH)
        await rig.name()
        await rig.sound("silent")
        await rig.speak(30)
        await rig.end()
        await finish(rig)
        assert rig.started() == [said]
        assert rig.instants == [("open", instant.match(said).text, "wake", True)]
        assert rig.brains == []
        assert rig.asked() == []

    run(go())


@pytest.mark.parametrize("said", ["перейди на следующую вкладку", "Пожалуйста, перейди на следующую вкладку"])
def test_go_to_forms_leave_tab_phrases_to_the_tables(said):
    assert instant.match(said) == instant.Intent("press", keys=("control", "tab"), lang="ru")


@pytest.mark.parametrize("said", ["Google Chrome", "Google Chrome Canary", "Google Maps.", "google it"])
def test_a_google_name_alone_is_not_a_search(said):
    assert instant.match(said) is None
