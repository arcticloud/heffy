"""The grown spoken site catalog: more services, new Google things and strict negatives."""

import json
from pathlib import Path
from urllib.parse import urlparse

import pytest

from heffy import instant, sites

CATALOG = json.loads((Path(__file__).resolve().parents[1] / "src/heffy/sites.json").read_text(encoding="utf-8"))[
    "sites"
]

PHRASES = [
    ("открой гмейл", "https://mail.google.com"),
    ("open gmail", "https://mail.google.com"),
    ("открой почту гугл", "https://mail.google.com"),
    ("открой почту яндекс", "https://mail.yandex.ru"),
    ("открой яндекс почту", "https://mail.yandex.ru"),
    ("open yandex mail", "https://mail.yandex.ru"),
    ("открой гугл карты", "https://maps.google.com"),
    ("open google maps", "https://maps.google.com"),
    ("открой яндекс карты", "https://yandex.ru/maps"),
    ("открой погоду", "https://yandex.ru/pogoda"),
    ("открой погода", "https://yandex.ru/pogoda"),
    ("открой новости", "https://dzen.ru/news"),
    ("открой чатгпт", "https://chatgpt.com"),
    ("открой чат gpt", "https://chatgpt.com"),
    ("открой чат джипити", "https://chatgpt.com"),
    ("открой сбербанк", "https://online.sberbank.ru"),
    ("открой сбер", "https://online.sberbank.ru"),
    ("открой хх", "https://hh.ru"),
    ("открой хэдхантер", "https://hh.ru"),
    ("открой headhunter", "https://hh.ru"),
    ("открой 2гис", "https://2gis.ru"),
    ("открой дубль гис", "https://2gis.ru"),
    ("открой 2gis", "https://2gis.ru"),
    ("открой гугл диск", "https://drive.google.com"),
    ("открой диск", "https://drive.google.com"),
    ("открой таблицы", "https://sheets.google.com"),
    ("открой гугл таблицы", "https://sheets.google.com"),
    ("открой яндекс такси", "https://taxi.yandex.ru"),
    ("открой яндекс диск", "https://disk.yandex.ru"),
    ("открой тинькофф", "https://www.tbank.ru"),
    ("открой втб", "https://www.vtb.ru"),
    ("открой альфабанк", "https://alfabank.ru"),
    ("открой райффайзен", "https://www.raiffeisen.ru"),
    ("открой пейпал", "https://www.paypal.com"),
    ("open wise", "https://wise.com"),
    ("open revolut", "https://www.revolut.com"),
    ("открой ламоду", "https://www.lamoda.ru"),
    ("открой днс", "https://www.dns-shop.ru"),
    ("открой мвидео", "https://www.mvideo.ru"),
    ("открой ситилинк", "https://www.citilink.ru"),
    ("open walmart", "https://www.walmart.com"),
    ("open target", "https://www.target.com"),
    ("open etsy", "https://www.etsy.com"),
    ("открой бест бай", "https://www.bestbuy.com"),
    ("открой икею", "https://www.ikea.com"),
    ("открой temu", "https://www.temu.com"),
    ("открой shein", "https://www.shein.com"),
    ("открой slack web", "https://app.slack.com"),
    ("открой джиру", "https://www.atlassian.com/software/jira"),
    ("открой асану", "https://app.asana.com"),
    ("открой кликап", "https://app.clickup.com"),
    ("open monday.com", "https://monday.com"),
    ("открой миро", "https://miro.com"),
    ("открой эйртейбл", "https://airtable.com"),
    ("открой дропбокс", "https://www.dropbox.com"),
    ("открой onedrive web", "https://onedrive.live.com"),
    ("открой office.com", "https://www.office.com"),
    ("открой outlook web", "https://outlook.live.com"),
    ("открой zoom web", "https://zoom.us"),
    ("открой гугл мит", "https://meet.google.com"),
    ("открой гугл кип", "https://keep.google.com"),
    ("открой гугл фото", "https://photos.google.com"),
    ("открой гугл формы", "https://forms.google.com"),
    ("открой гугл презентации", "https://slides.google.com"),
    ("открой гугл новости", "https://news.google.com"),
    ("открой гитлаб", "https://gitlab.com"),
    ("open bitbucket", "https://bitbucket.org"),
    ("открой версель", "https://vercel.com"),
    ("открой netlify", "https://www.netlify.com"),
    ("открой дашборд cloudflare", "https://dash.cloudflare.com"),
    ("открой npm", "https://www.npmjs.com"),
    ("открой pypi", "https://pypi.org"),
    ("открой докер хаб", "https://hub.docker.com"),
    ("открой хагингфейс", "https://huggingface.co"),
    ("открой kaggle", "https://www.kaggle.com"),
    ("open codepen", "https://codepen.io"),
    ("открой литкод", "https://leetcode.com"),
    ("открой продакт хант", "https://www.producthunt.com"),
    ("открой грок", "https://grok.com"),
    ("открой дипсик", "https://chat.deepseek.com"),
    ("открой copilot web", "https://copilot.microsoft.com"),
    ("открой миджорни", "https://www.midjourney.com"),
    ("открой суно", "https://suno.com"),
    ("открой элевенлабс", "https://elevenlabs.io"),
    ("открой ранвей", "https://runwayml.com"),
    ("открой опенроутер", "https://openrouter.ai"),
    ("открой вимео", "https://vimeo.com"),
    ("открой саундклауд", "https://soundcloud.com"),
    ("открой эпл музыку", "https://music.apple.com"),
    ("открой ютуб музыку", "https://music.youtube.com"),
    ("открой ютуб студию", "https://studio.youtube.com"),
    ("открой дисней плюс", "https://www.disneyplus.com"),
    ("открой хулу", "https://www.hulu.com"),
    ("открой hbo max", "https://www.hbomax.com"),
    ("открой прайм видео", "https://www.primevideo.com"),
    ("открой иви", "https://www.ivi.ru"),
    ("открой окко", "https://okko.tv"),
    ("открой старт ру", "https://start.ru"),
    ("открой винк", "https://wink.ru"),
    ("открой bbc", "https://www.bbc.com"),
    ("открой cnn", "https://www.cnn.com"),
    ("открой new york times", "https://www.nytimes.com"),
    ("открой гуардиан", "https://www.theguardian.com"),
    ("открой reuters", "https://www.reuters.com"),
    ("открой рбк", "https://www.rbc.ru"),
    ("открой риа новости", "https://ria.ru"),
    ("открой лента ру", "https://lenta.ru"),
    ("открой vc.ru", "https://vc.ru"),
    ("открой гугл рейсы", "https://www.google.com/travel/flights"),
    ("открой скайсканнер", "https://www.skyscanner.com"),
    ("открой трипадвизор", "https://www.tripadvisor.com"),
    ("открой авиасейлс", "https://www.aviasales.ru"),
    ("открой ржд", "https://www.rzd.ru"),
    ("открой туту", "https://www.tutu.ru"),
    ("открой островок", "https://ostrovok.ru"),
    ("открой убер", "https://www.uber.com"),
    ("открой expedia", "https://www.expedia.com"),
    ("открой индид", "https://www.indeed.com"),
    ("открой апворк", "https://www.upwork.com"),
    ("открой фиверр", "https://www.fiverr.com"),
    ("открой гласдор", "https://www.glassdoor.com"),
    ("открой курсеру", "https://www.coursera.org"),
    ("открой юдеми", "https://www.udemy.com"),
    ("открой дуолинго", "https://www.duolingo.com"),
    ("открой хан академию", "https://www.khanacademy.org"),
    ("открой степик", "https://stepik.org"),
    ("открой квору", "https://www.quora.com"),
    ("открой тамблер", "https://www.tumblr.com"),
    ("открой threads", "https://www.threads.com"),
    ("открой блюскай", "https://bsky.app"),
    ("открой мастодон", "https://mastodon.social"),
    ("открой снапчат", "https://www.snapchat.com"),
    ("открой патреон", "https://www.patreon.com"),
    ("открой бусти", "https://boosty.to"),
    ("открой substack", "https://substack.com"),
    ("открой wordpress", "https://wordpress.com"),
    ("открой блоггер", "https://www.blogger.com"),
    ("open craigslist", "https://www.craigslist.org"),
    ("open zillow", "https://www.zillow.com"),
    ("открой yelp", "https://www.yelp.com"),
    ("открой archive.org", "https://archive.org"),
    ("открой дипл", "https://www.deepl.com"),
    ("открой граммарли", "https://www.grammarly.com"),
    ("открой weather.com", "https://weather.com"),
    ("открой accuweather", "https://www.accuweather.com"),
    ("открой timeanddate", "https://www.timeanddate.com"),
    ("открой мтс", "https://www.mts.ru"),
    ("открой билайн", "https://www.beeline.ru"),
    ("открой мегафон", "https://www.megafon.ru"),
    ("открой аэрофлот", "https://www.aeroflot.ru"),
    ("открой s7", "https://www.s7.ru"),
    ("открой яндекс еду", "https://eda.yandex.ru"),
    ("открой яндекс путешествия", "https://travel.yandex.ru"),
]

CREATE_PHRASES = [
    ("open a new google doc", "https://docs.new", "en"),
    ("create a google doc", "https://docs.new", "en"),
    ("create a new google doc", "https://docs.new", "en"),
    ("create a google sheet", "https://sheets.new", "en"),
    ("create a new google slide", "https://slides.new", "en"),
    ("create a google form", "https://forms.new", "en"),
    ("create a google meet", "https://meet.new", "en"),
    ("create a google keep", "https://keep.new", "en"),
    ("открой новый гугл документ", "https://docs.new", "ru"),
    ("создай гугл документ", "https://docs.new", "ru"),
    ("создай новый гугл документ", "https://docs.new", "ru"),
    ("создай новый гугл док", "https://docs.new", "ru"),
    ("создай гугл таблицу", "https://sheets.new", "ru"),
    ("создай новую гугл таблицу", "https://sheets.new", "ru"),
    ("создай гугл презентацию", "https://slides.new", "ru"),
    ("создай новую гугл презентацию", "https://slides.new", "ru"),
    ("создай гугл форму", "https://forms.new", "ru"),
    ("открой новую гугл форму", "https://forms.new", "ru"),
    ("создай встречу в google meet", "https://meet.new", "ru"),
    ("создай новую встречу в google meet", "https://meet.new", "ru"),
    ("создай гугл заметку", "https://keep.new", "ru"),
    ("создай новую гугл заметку", "https://keep.new", "ru"),
]


def match(said):
    return instant.match(said, platform="windows", app="msedge.exe")


@pytest.mark.parametrize("said,url", PHRASES)
def test_known_sites_open_in_both_languages(said, url):
    found = match(said)
    assert found is not None and found.kind == "open" and found.text == url, said


@pytest.mark.parametrize("said,url,lang", CREATE_PHRASES)
def test_new_google_things_open_at_once(said, url, lang):
    found = match(said)
    assert found == instant.Intent("open", text=url, lang=lang), said


def test_catalog_size_includes_regional_sites():
    # The original catalog, nine groups of 5-10 local sites, and five Wikipedias.
    assert 240 <= len(CATALOG) <= 305


def test_every_name_is_unique_across_all_rows():
    names = [name for site in CATALOG for name in site["names"] + site.get("in", [])]
    assert len(names) == len(set(names))
    assert all(name == name.lower() and "ё" not in name for name in names)


def test_every_url_is_https_and_parses():
    for site in CATALOG:
        parsed = urlparse(site["url"])
        assert parsed.scheme == "https" and parsed.netloc, site["id"]
        if "search" in site:
            assert site["search"].startswith("https://") and "?" in site["search"], site["id"]


@pytest.mark.parametrize(
    "said",
    [
        "открой почту",
        "открой сберегательный счёт",
        "зайди в банк и переведи деньги",
        "what is amazon",
        "create a folder",
        "создай папку",
        "открой карты",
    ],
)
def test_ambiguous_or_risky_requests_stay_none(said):
    assert match(said) is None, said


@pytest.mark.parametrize(
    "app",
    [
        "whatsapp",
        "telegram",
        "discord",
        "spotify",
        "slack",
        "zoom",
        "teams",
        "notion",
        "steam",
        "word",
        "excel",
        "outlook",
    ],
)
def test_installed_apps_still_open_as_apps(app):
    assert sites.site_url(app) is None
    found = match(f"open {app}")
    assert found is not None and found.kind == "open" and found.text.casefold() == app
    assert match(f"открой {app}").text.casefold() == app


@pytest.mark.parametrize(
    "name",
    [
        "старт",
        "архив",
        "тему",
        "ленту",
        "max",
        "макс",
        "copilot",
        "копилот",
        "onedrive",
        "docker",
        "докер",
        "monday",
        "офис",
        "dns",
    ],
)
def test_common_words_and_installed_apps_are_not_sites(name):
    assert sites.site_url(name) is None


@pytest.mark.parametrize(
    "text",
    [
        "create a report",
        "make a google doc about cats",
        "создай папку",
        "создай документ",
        "сделай сайт",
        "create youtube",
    ],
)
def test_create_opens_only_a_new_google_page(text):
    found = instant.match(text)
    assert found is None or not found.text.endswith(".new")


@pytest.mark.parametrize(
    "text, url",
    [
        ("open google doc", "https://docs.google.com"),
        ("open a google sheet", "https://sheets.google.com"),
        ("открой гугл документ", "https://docs.google.com"),
        ("открой гугл таблицу", "https://sheets.google.com"),
        ("open a new google doc", "https://docs.new"),
    ],
)
def test_opening_a_google_page_creates_one_only_when_asked_for_a_new_one(text, url):
    assert instant.match(text).text == url
