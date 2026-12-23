"""Named clicks through a fake accessibility client and the real dispatch gate."""

import asyncio
import json
from contextlib import asynccontextmanager
from types import SimpleNamespace

import pytest
from brain_host import as_brain_host

from heffy import instant, named_control
from heffy.elements import ElementStore
from heffy.server.session import NoModel, Session
from heffy.types import Frame
from test_instant import NoNetwork
from test_talk import CAPS, STATE_CAPS, Client, make_rig


@pytest.mark.parametrize(
    ("said", "label"),
    [
        ("click Save", "Save"),
        ("click the Send button", "Send"),
        ("click the Next tab", "Next"),
        ("press on the Continue button", "Continue"),
        ("tap  Privacy   Policy link", "Privacy Policy"),
        ("hit Help", "Help"),
        ("нажми войти", "войти"),
        ("кликни по ссылке", None),
        ("кликни по ссылку Помощь", "Помощь"),
        ("тыкни на вкладку Профиль", "Профиль"),
        ("щёлкни по кнопке", None),
        ("щёлкни по кнопке Ёлка", None),
        ("щелкни по кнопку Ёлка", "Ёлка"),
        ("жми Принять", "Принять"),
        ("нажми Правка", "Правка"),
        ("нажми Язык и регион", "Язык и регион"),
        ("tap 設定", "設定"),
        ("tap " + "a" * 60, "a" * 60),
        ("click Open Recent Files FromHere Today", "Open Recent Files FromHere Today"),
        ("push Save", "Save"),
        ("нажмите Войти", "Войти"),
        ("щёлкните по кнопку Далее", "Далее"),
        ("нажми кнопку «Сохранить черновик»", "Сохранить черновик"),
        ("click “Save draft”", "Save draft"),
        # Words that also describe things, inside a name.
        ("нажми Сохранить черновик", "Сохранить черновик"),
        ("нажми Больше", "Больше"),
        ("нажми Пятница", "Пятница"),
        ("нажми Чёрный список", "Чёрный список"),
        ("нажми Последние новости", "Последние новости"),
        ("click Black Friday", "Black Friday"),
        # Only descriptions of a thing: the picture tells which one it is.
        ("нажми зелёный значок", None),
        ("нажми последний результат", None),
        ("click the last result", None),
    ],
)
def test_named_intent(said, label):
    if label is None:
        assert instant.match(said) is None
    else:
        intent = instant.match(said)
        assert (intent.kind, intent.text, intent.button, intent.count) == ("press_named", label, "left", 1)


@pytest.mark.parametrize(
    ("said", "kind"),
    [
        ("click", "click"),
        ("click here", "click"),
        ("double click", "click"),
        ("right click", "click"),
        ("нажми энтер", "press"),
        ("press control+c", "press"),
        ("press enter", "press"),
        ("press escape", "press"),
    ],
)
def test_existing_clicks_and_keys_win(said, kind):
    assert instant.match(said).kind == kind


def test_ordinary_button_labels_with_a_small_word():
    for label in ("sign in", "Log in", "Sign in with Google", "continue with email", "add to cart"):
        for said in (f"click {label}", f"click the {label} button"):
            assert instant.match(said, platform="windows") == instant.Intent("press_named", text=label, lang="en")
    for said in ("click add to my report", "click sign in and write my name", "click log in with my password"):
        assert (found := instant.match(said, platform="windows")) is None or found.kind != "press_named"


@pytest.mark.parametrize(
    "said",
    [
        "click it",
        "click that",
        "tap them",
        "hit this",
        "press those",
        "click the other one",
        "click on",
        "click on the",
        "tap the button",
        "hit the link",
        "click the tab",
        "click second result",
        "click the fourth button",
        "press the ninth link",
        "tap the 21st tab",
        "click the last result",
        "click the previous item",
        "click the button below",
        "tap the upper link",
        "click the link on the left",
        "press the middle button",
        "click the bottom result",
        "click the button beside Save",
        "tap the icon near Home",
        "click the blue button",
        "press the green button",
        "tap the orange tab",
        "hit the dark button",
        "click the tiny logo",
        "click Save and close",
        "tap Save then close",
        "hit Save, then close",
        "click Save to finish",
        "click Save from the other window",
        "click Save; close",
        "click Save. Close",
        "click Save if needed",
        "click Save that has a red icon",
        "click Save?",
        "click Save\nclick Next",
        "click a b c d e f",
        "click " + "a" * 61,
        "press control+fakekey",
        "press\tcontrol+fakekey",
        "нажми на неё",
        "жми его",
        "жми это",
        "нажми на эту кнопку",
        "кликни по ним",
        "нажми на вторую ссылку",
        "выбери третий пункт",
        "щёлкни по 4-й вкладке",
        "жми первый результат",
        "нажми на кнопку внизу",
        "жми на кнопку слева",
        "тыкни верхнюю вкладку",
        "щелкни по кнопке ниже",
        "нажми синюю кнопку",
        "кликни на зелёный значок",
        "жми большую кнопку",
        "жми красную кнопку",
        "нажми Сохранить и выйди",
        "нажми Сохранить и отправь",
        "нажми Сохранить и выйти",
        "нажми Сохранить потом открой",
        "нажми Сохранить чтобы продолжить",
    ],
)
def test_descriptions_and_multi_step_phrases_go_to_the_planner(said):
    assert instant.match(said, platform="windows") is None


def control(title, *, x=12, y=18, w=40, h=22, role="button", **extra):
    return dict(title=title, role=role, x=x, y=y, w=w, h=h, **extra)


@pytest.mark.parametrize(
    ("said", "title", "role"),
    [
        ("save as", "  SaVe   As… (&S)\tCtrl+Shift+S  ", "AXButton"),
        ("еЛКА", "Ёлка:", "AXLink"),
        ("open", "Open... (&O)", "AXMenuItem"),
        ("submit", "Submit request", "button"),
        ("設定", "設定 パネル", "AXTab"),
        ("العربية", "العربية", "AXListItem"),
        ("selected", "Selected", "row"),
        ("choice", "Choice", "AXRadioButton"),
        ("choice", "Choice", "AXCheckBox"),
    ],
)
def test_pick_normalizes_names_and_keeps_unicode_word_boundaries(said, title, role):
    element = control(title, role=role)
    assert named_control.pick(said, [element]) is element


def test_exact_beats_two_prefixes_and_prefix_must_end_at_a_word_boundary():
    exact = control("Play")
    prefixes = [control("Play next", x=60), control("Play all", x=140)]
    assert named_control.pick("Play", [*prefixes, exact]) is exact
    assert named_control.pick("Play", prefixes) is None
    assert named_control.pick("Play", [control("Player")]) is None
    assert named_control.pick("Play", [control("Playlist")]) is None
    assert named_control.pick("क", [control("किताब")]) is None


@pytest.mark.parametrize(
    ("said", "title"),
    [
        ("корзину", "Корзина"),
        ("главную", "Главная"),
        ("последние новость", "Последние новости дня"),
        ("сохранить", "Save"),
        ("отмену", "Отмена"),
        ("отмена", "Cancel"),
        ("cancel", "Отмена"),
        ("окей", "OK"),
        ("войти", "Log in"),
        ("sign in", "Войти"),
        ("далее", "Next"),
    ],
)
def test_a_button_is_found_with_other_endings_and_by_its_usual_name(said, title):
    element = control(title)
    assert named_control.pick(said, [control("Help", x=90), element]) is element


def test_the_name_on_the_button_wins_over_the_usual_one():
    own, usual = control("Отмена"), control("Cancel", x=90)
    assert named_control.pick("отмена", [usual, own]) is own
    assert named_control.pick("отмена", [usual, control("Cancel", x=160)]) is None  # which one?
    assert named_control.pick("save", [control("Saved")]) is None


@pytest.mark.parametrize(
    ("name", "titles", "whole"),
    [
        ("Save", ["Save", "Cancel"], True),
        ("save", ["Save", "Cancel"], True),
        ("Save", ["Save", "Save draft"], False),  # "press Save ... draft"
        ("Save draft", ["Save", "Save draft"], True),
        ("Save", ["Save draft"], False),
        ("Save", ["Saved searches", "Save"], True),  # another word
        ("Save", ["Save", "Save"], False),  # which one?
        ("Save", ["Сохранить"], False),  # found by its usual name: the end of the utterance decides
        ("Корзина", ["Корзина", "Корзину очистить"], False),  # the same word with another ending
        ("", ["Save"], False),
    ],
)
def test_a_name_is_complete_when_no_other_label_goes_on_with_it(name, titles, whole):
    elements = [control(t, y=20 + 40 * n) for n, t in enumerate(titles)]
    assert named_control.complete(name, elements, frame=(1280, 720)) is whole


def test_a_name_that_also_describes_is_pressed_only_when_a_button_is_called_so():
    assert instant.describes("Чёрный список") and instant.describes("Black Friday")
    assert not instant.describes("Сохранить черновик")
    exact = control("Black Friday")
    assert named_control.pick("Black Friday", [exact], whole=True) is exact
    assert named_control.pick("Black Friday", [control("Black Friday deals")], whole=True) is None
    assert named_control.pick("Black Friday", [control("Black Friday deals")]) is not None


def test_empty_title_uses_accessible_label():
    element = control("…", label="Save")
    assert named_control.pick("Save", [element]) is element


def test_pick_ignores_disabled_secure_noninteractive_and_offscreen_elements():
    valid = control("Save", role="AXButton")
    ignored = [
        control("Save", x=80, enabled=False),
        control("Save", x=80, secure=True),
        control("Save", x=80, role="AXSecureTextField"),
        control("Save", x=80, role="AXStaticText"),
        control("Save", x=-90),
        control("Save", x=200),
        control("Save", y=200),
        control("Save", x=80, offscreen=True),
        control("Save", x=80, w=0),
    ]
    assert named_control.pick("Save", ignored, frame=(128, 96)) is None
    assert named_control.pick("Save", [*ignored, valid], frame=(128, 96)) is valid


def test_duplicate_names_must_represent_the_same_control():
    first = control("Save")
    near = control("Save", x=20)
    far = control("Save", x=21)
    nested = control("Save", x=13, w=10)
    assert named_control.pick("Save", [first, far]) is None
    assert named_control.pick("Save", [first, near, far]) is None
    assert named_control.pick("Save", [first, near]) is first
    assert named_control.pick("Save", [first, nested]) is nested


def test_skip_prefers_the_first_unique_name():
    skip = control("Skip")
    skip_ad = control("Skip Ad", x=90)
    omit = control("Omitir anuncio", x=150)
    assert named_control.skip_ad([omit, skip_ad, skip]) is skip
    assert named_control.skip_ad([omit, skip, control("Skip", x=60), skip_ad]) is skip_ad
    assert named_control.skip_ad([omit, control("Skip", enabled=False)]) is omit
    assert named_control.skip_ad([control("Skip forward", enabled=False), control("Continue")]) is None


@pytest.mark.parametrize("label", ["Passer la commande", "Passer en Premium", "Skip navigation", "Pular para o caixa"])
def test_skipping_an_ad_never_presses_a_button_that_only_begins_with_the_word(label):
    assert named_control.skip_ad([control(label)]) is None


def link(title, *, x=20, y=10, w=100, h=40, **kw):
    return control(title, x=x, y=y, w=w, h=h, role="AXLink", **kw)


def test_videos_on_a_search_page_prefer_the_title_link():
    first = link("Funny cats 10 minutes, 5 seconds")
    title = link("Funny cats", y=54, w=88, h=20)
    second = link("Смешные коты 10 минут 5 секунд", y=100)
    elements = [link("Promoted"), second, title, first, link("Смешные коты", y=144, enabled=False)]
    assert named_control.nth_video(1, elements) is title
    assert named_control.nth_video(2, elements) is second
    assert named_control.nth_video(3, elements) is None


def test_home_page_rows_are_ordered_left_to_right_and_ignore_the_shorts_shelf():
    left = link("Left 5 minutes", x=20, y=10)
    middle = link("Middle 20 seconds", x=140, y=25)
    right = link("Right 1 hour", x=260, y=6)
    short = link("A short 59 seconds", y=70, w=30, h=64)
    long_portrait = link("Portrait video 1 minute", y=152, w=30, h=64)
    last = link("Last 10 minutes", x=140, y=162)
    elements = [right, last, short, middle, long_portrait, left]
    assert [named_control.nth_video(n, elements) for n in range(1, 7)] == [
        left,
        middle,
        right,
        long_portrait,
        last,
        None,
    ]


def test_equal_titles_stay_separate_across_rows_and_columns():
    first = link("Highlights 4 minutes")
    second = link("Highlights 4 minutes", x=150)
    third = link("Highlights 4 minutes", y=95)
    first_title = link("Highlights", y=52, w=60, h=16)
    second_title = link("Highlights", x=150, y=52, w=60, h=16)
    third_title = link("Highlights", y=137, w=60, h=16)
    elements = [third_title, third, second_title, first, second, first_title]
    assert [named_control.nth_video(n, elements) for n in range(1, 5)] == [
        first_title,
        second_title,
        third_title,
        None,
    ]


@pytest.mark.parametrize(
    "title",
    [
        "Goats 1 minute and 5 seconds",
        "Коты 1 минута 5 секунд",
        "Gatos 1 minuto y 5 segundos",
        "Cães 1 minuto e 5 segundos",
        "Katzen 1 Minute und 5 Sekunden",
        "Chats 1 minute, 5 secondes",
        "猫1分钟5秒",
        "猫1分5秒",
        "고양이 1분 5초",
        "قطط ١ دقيقة، و٥ ثوانٍ",
        "बिल्लियाँ 1 मिनट 5 सेकंड",
    ],
)
def test_duration_words_in_each_language(title):
    video = link(title, w=30, h=60)
    assert named_control.nth_video(1, [video]) is video


def test_no_video_without_a_visible_enabled_nonsecure_link_ending_in_a_duration():
    elements = [
        link("Search 10 minutes of highlights"),
        link("Promoted"),
        control("Preview 10 minutes"),
        link("A 10 minutes", enabled=False),
        link("B 10 minutes", offscreen=True),
        link("C 10 minutes", secure=True),
        link("D 10 minutes", y=100),
    ]
    assert named_control.nth_video(1, elements, frame=(128, 96)) is None


def test_video_order_is_unknown_when_the_list_is_cut_at_600():
    first = link("Highlights 4 minutes")
    others = [link(f"Other link {n}") for n in range(named_control.CUT_AT - 1)]
    assert named_control.nth_video(1, [first, *others[:-1]]) is first
    assert named_control.nth_video(1, [first, *others]) is None


class AxClient(Client):
    def __init__(self, session, elements, *, frame_size=(128, 96), answer=False):
        super().__init__()
        self.session = session
        self.elements = elements
        self.frame_size = frame_size
        self.answer = answer
        self.queried = asyncio.Event()
        self.under = None  # what stands at the point right before the click
        self.points = []
        self.move_on_query = None  # pixels the control moves with each reading of a changing screen
        self.new_picture = True  # the app sends a picture right after it took the request
        self.picture_at_point = False  # another picture comes while the control is looked at once more

    async def reply(self, kind, **data):
        await self.session.receive(json.dumps(dict(type=kind, data=data)))

    def screen(self, *, changed=False):
        heard = self.session.wake_heard_t or 0.0
        shown = max(self.session.clock.now(), heard + 0.000001)
        s = self.session
        meta = dict(hold_generation=s._frame_generation if s.frames_held is None else -1)  # as Session.frame does
        return s.ring.push(Frame(b"", 128, 96, shown, changed=changed, meta=meta))

    async def send(self, raw):
        await super().send(raw)
        if not isinstance(raw, str):
            return
        event = json.loads(raw)
        kind, data = event["type"], event["data"]
        if kind == "wake.ended" and data["heard"]:
            if self.new_picture:
                self.screen()
        elif kind == "ax.query" and "at" in data:
            self.points.append((data["at"]["x"], data["at"]["y"]))
            if self.picture_at_point:
                self.screen()
            await self.reply("ax.result", query_id=data["query_id"], elements=[], at=self.under)
        elif kind == "ax.query":
            self.queried.set()
            if self.move_on_query is not None:
                self.screen(changed=True)
                self.elements = [dict(e, x=e["x"] + self.move_on_query) for e in self.elements]
            if self.elements is not None:
                await self.reply("ax.result", query_id=data["query_id"], frame=self.frame_size, elements=self.elements)
        elif kind == "confirm.request":
            await self.reply("confirm.reply", confirm_id=data["confirm_id"], approved=self.answer)
        elif kind == "computer.commands":
            results = [dict(cmd_id=c["cmd_id"], ok=True, at=self.session.clock.now()) for c in data["cmds"]]
            await self.reply("computer.command.results", results=results)

    @property
    def clicks(self):
        return [
            c["line"]
            for e in self.of("computer.commands")
            for c in e["cmds"]
            if c["mode"] != "dry-run" and c["line"].startswith("click ")
        ]


@asynccontextmanager
async def client(
    monkeypatch, elements, *, mode="drive", supports_ax=True, names_points=False, caps=CAPS, front="editor.exe", **kw
):
    # Reuse the scripted audio rig but run the real brain, gate and session job.
    as_brain_host(monkeypatch, "windows")
    caps = (*caps, "ax.query") if supports_ax else caps
    caps = (*caps, "ax.at") if names_points else caps
    rig = await make_rig(monkeypatch, caps=caps, mode=mode, front=front, early="off")
    s = rig.s
    monkeypatch.setattr(s, "brain", Session.brain.__get__(s))
    monkeypatch.setattr(s, "run_instant", Session.run_instant.__get__(s))
    monkeypatch.setattr(s, "fresh", Session.fresh.__get__(s))
    ws = rig.ws = s.ws = AxClient(s, elements, **kw)
    ws.screen()
    await ws.reply("client.state", frontmost_app=front, ax_focus=dict(role="field", title="Search"))
    try:
        yield rig, ws
    finally:
        await s.close()


@pytest.mark.parametrize(
    ("said", "element", "mode", "asks"),
    [
        ("click Next", "Next", "drive", 0),
        ("click Save", "Save changes", "background", 0),
        ("нажми ёлка", "Елка…", "drive", 0),
        ("нажми войти", "Войти", "drive", 0),
        ("click log in", "Log in", "drive", 0),
        ("нажми подписаться", "Подписаться", "background", 0),
        ("click Delete", "Delete", "drive", 1),
        ("click Pay", "Pay", "drive", 1),
        ("click the Send button", "Send", "drive", 1),
        ("click Buy", "Buy", "drive", 1),
        ("нажми Отправить", "Отправить", "background", 1),
        ("нажми Оплатить", "Оплатить", "background", 1),
        ("нажми Удалить", "Удалить", "background", 1),
        ("click Confirm", "Confirm order", "drive", 1),
    ],
)
def test_named_clicks_from_wake_run_the_real_gate_without_a_model(monkeypatch, said, element, mode, asks):
    offline = NoNetwork(monkeypatch)

    async def run():
        async with client(monkeypatch, [control(element)], mode=mode, answer=True) as (rig, ws):
            await rig.name()
            await rig.say(said)
            await rig.quiet(1.5)
            await rig.until(lambda: rig.s.job is not None)
            await asyncio.wait_for(rig.s.job, 7)
            assert ws.clicks == ["click 32 29"], ws.of("error")
            questions = ws.of("confirm.request")
            assert len(questions) == asks
            assert all("Heard:" not in q["summary"] for q in questions)
            if element in {"Pay", "Оплатить"}:
                assert questions[0]["voice"] is False
            assert len(ws.of("ax.query")) == 1
            assert offline.calls == []

    asyncio.run(run())


@pytest.mark.parametrize(
    ("said", "line"),
    [
        ("новая вкладка", "press control+t"),
        ("прокрути вниз", "scroll "),
        ("нажми войти", "click 32 29"),
        ("открой Edge", "open "),
    ],
)
@pytest.mark.parametrize("held", [False, True], ids=["old picture", "pictures held"])
def test_what_looks_at_no_picture_is_done_before_a_new_one_comes(monkeypatch, said, line, held):
    async def run():
        async with client(monkeypatch, [control("Войти")], names_points=True, caps=STATE_CAPS, front="chrome.exe") as (
            rig,
            ws,
        ):
            ws.new_picture = False  # the newest one is from before the name
            ws.under = dict(role="button", title="Войти")
            if held:
                rig.s.note_frames_held("a private window is in front")
            await rig.name()
            await rig.say(said)
            await rig.quiet(1.5)
            await rig.until(lambda: rig.s.job is not None)

            def done():
                return [c["line"] for e in ws.of("computer.commands") for c in e["cmds"]]

            if held:  # nothing is done over a picture the app holds back, and it is not done twice afterwards
                await rig.settle(300)
                assert done() == []
                rig.s.note_frames_held(None)
                ws.screen()
            await asyncio.wait_for(rig.s.job, 3)
            assert len(done()) == 1 and done()[0].startswith(line), ws.of("error")

    asyncio.run(run())


@pytest.mark.parametrize("said", ["play the first one", "открой первое видео", "skip the ad", "скип рекламу"])
def test_video_commands_from_wake_recheck_the_control_and_click_once(monkeypatch, said):
    offline = NoNetwork(monkeypatch)

    async def run():
        if instant.match(said).kind == "skip_ad":
            target = control("Pular anúncio")
            elements = [target]
        else:
            target = link("Highlights", y=53, w=56, h=18)
            elements = [link("Highlights 4 minutes"), target]
        async with client(monkeypatch, elements, names_points=True) as (rig, ws):
            ws.under = {"role": target["role"], "title": target["title"]}
            ws.move_on_query = 0  # the screen changes during each query, but the target stays put
            await rig.name()
            await rig.say(said)
            await rig.quiet(1.5)
            await rig.until(lambda: rig.s.job is not None)
            await asyncio.wait_for(rig.s.job, 7)
            x, y = named_control.center(target)
            assert ws.clicks == [f"click {x} {y}"]
            assert len([query for query in ws.of("ax.query") if "at" not in query]) == 2
            assert ws.points and set(ws.points) == {(x, y)}
            assert ws.of("confirm.request") == ws.of("error") == offline.calls == []
            assert ws.of("task.updated")[-1]["state"] == "done"

    asyncio.run(run())


@pytest.mark.parametrize(
    ("said", "message"),
    [("skip ad", "There's no skip button yet."), ("пропусти рекламу", "Кнопки пропуска пока нет.")],
)
def test_missing_skip_button_gets_one_local_answer_with_no_model(monkeypatch, said, message):
    offline = NoNetwork(monkeypatch)

    def planner(*args, **kwargs):
        pytest.fail("skip ad must never call the planner when the button is missing")

    async def run():
        async with client(monkeypatch, [control("Next")]) as (rig, ws):
            monkeypatch.setattr("heffy.server.session.get_provider", planner)
            await rig.s.wake_heard_request(said)
            await asyncio.wait_for(rig.s.job, 2)
            assert ws.of("say") == [{"text": message, "local": True}]
            assert ws.clicks == ws.of("confirm.request") == ws.of("error") == offline.calls == []

    asyncio.run(run())


@pytest.mark.parametrize(
    "miss",
    ["none", "dangerous", "duplicate", "disabled", "old", "moved", "unsupported", "timeout", "video", "cut_video"],
)
def test_lookup_miss_goes_to_the_planner_once_with_original_task(monkeypatch, miss):
    calls = []
    said = {"dangerous": "click Delete", "video": "play the second one", "cut_video": "open the first video"}.get(
        miss, "click Save"
    )
    title = "Heffy, " + said

    async def run():
        elements = {
            "none": [],
            "dangerous": [],
            "duplicate": [control("Save"), control("Save", x=70)],
            "disabled": [control("Save", enabled=False)],
            "timeout": None,
            "video": [link("Highlights 4 minutes")],
            "cut_video": [link("Highlights 4 minutes")] + [control("Other")] * (named_control.CUT_AT - 1),
        }.get(miss, [control("Save")])
        async with client(
            monkeypatch,
            elements,
            supports_ax=miss != "unsupported",
            frame_size=(100, 80) if miss == "old" else (128, 96),
        ) as (rig, ws):
            s = rig.s
            ws.move_on_query = 5 if miss == "moved" else None

            async def fake_run(request):
                calls.append((s.current, s.tasks.get(s.current).title, request))
                return SimpleNamespace(status="done", summary="planned")

            def brain(*args, planning=False, **kwargs):
                b = real_brain(*args, planning=planning, **kwargs)
                if planning:
                    b.run = fake_run
                return b

            real_brain = s.brain
            monkeypatch.setattr(s, "brain", brain)
            monkeypatch.setattr("heffy.server.session.get_provider", lambda *a: NoModel())
            await s.wake_heard_request(said, title=title)
            task_id = s.current
            await asyncio.wait_for(s.job, 2)
            assert calls == [(task_id, title, said)]
            assert ws.clicks == []
            assert len(ws.of("ax.query")) == {"unsupported": 0, "moved": 3}.get(miss, 1)
            assert ws.of("confirm.request") == ws.of("error") == []
            assert not s.pending

    asyncio.run(run())


def test_a_changing_screen_does_not_stop_a_click_on_a_control_that_stays(monkeypatch):
    async def run():
        async with client(monkeypatch, [control("Next")]) as (rig, ws):
            ws.move_on_query = 0  # a video plays beside the button
            await rig.s.wake_heard_request("click Next", title="Heffy, click Next")
            await asyncio.wait_for(rig.s.job, 7)
            assert ws.clicks == ["click 32 29"], ws.of("error")
            assert len(ws.of("ax.query")) == 2
            assert ws.of("confirm.request") == []

    asyncio.run(run())


@pytest.mark.parametrize(
    "under, clicks",
    [
        (dict(role="button", title="Next"), 1),
        (dict(role="text", title="Next page", named_by="ancestor"), 1),
        (dict(role="button", title="Delete everything"), 0),
        (dict(role="securefield", title="Next"), 0),
        (None, 0),
    ],
)
def test_the_control_is_looked_at_again_right_before_the_click(monkeypatch, under, clicks):
    async def run():
        async with client(monkeypatch, [control("Next")], names_points=True) as (rig, ws):
            ws.under = under
            # The Demo provider cannot plan: the person hears that the button is not there.
            monkeypatch.setattr("heffy.server.session.scripted", lambda spec: True)
            monkeypatch.setattr(rig.s, "scripted_ok", lambda mode: False)
            await rig.s.wake_heard_request("click Next", title="Heffy, click Next")
            await asyncio.wait_for(rig.s.job, 7)
            assert len(ws.clicks) == clicks
            assert ws.points[0] == (32, 29)
            told = [e for e in ws.of("error") if "button named" in e["message"]]
            assert len(told) == 1 - clicks, (ws.of("error"), rig.s.cfg.provider)

    asyncio.run(run())


def test_a_picture_that_comes_just_before_the_click_does_not_hold_it_up(monkeypatch):
    async def run():
        async with client(monkeypatch, [control("Next")], names_points=True) as (rig, ws):
            ws.under = dict(role="button", title="Next")
            ws.picture_at_point = True
            waited, wait_for = [], ElementStore.wait_for

            async def timed(self, *args, **kw):
                start = asyncio.get_running_loop().time()
                table = await wait_for(self, *args, **kw)
                waited.append(asyncio.get_running_loop().time() - start)
                return table

            monkeypatch.setattr(ElementStore, "wait_for", timed)
            await rig.s.wake_heard_request("click Next", title="Heffy, click Next")
            await asyncio.wait_for(rig.s.job, 7)
            assert ws.clicks == ["click 32 29"], ws.of("error")
            assert waited and sum(waited) < 0.2, "the controls were read a moment ago: no other table comes"
            assert len(ws.points) == 1, "the click is judged by the control that was read"

    asyncio.run(run())


def test_a_full_list_of_controls_is_not_trusted(monkeypatch):
    many = [control("Next"), *(control(f"b{i}") for i in range(named_control.CUT_AT))]

    async def run():
        async with client(monkeypatch, many) as (rig, ws):
            await rig.s.wake_heard_request("click Next", title="Heffy, click Next")
            await asyncio.wait_for(rig.s.job, 7)
            assert ws.clicks == []

    asyncio.run(run())


def test_stop_cancels_query_without_a_click_or_planner(monkeypatch):
    offline = NoNetwork(monkeypatch)

    async def run():
        async with client(monkeypatch, None) as (rig, ws):
            await rig.s.wake_heard_request("click Save")
            await asyncio.wait_for(ws.queried.wait(), 2)
            job = rig.s.job
            await rig.s.stop()
            assert job.cancelled()
            assert not rig.s.pending
            assert ws.clicks == ws.of("confirm.request") == ws.of("error") == offline.calls == []

    asyncio.run(run())


def test_dry_run_resolves_the_name_and_posts_no_input(monkeypatch):
    offline = NoNetwork(monkeypatch)

    async def run():
        async with client(monkeypatch, [control("Next")], mode="dry-run") as (rig, ws):
            await rig.s.start("click Next", user=True)
            await asyncio.wait_for(rig.s.job, 2)
            assert len(ws.of("ax.query")) == 1
            assert ws.clicks == ws.of("confirm.request") == ws.of("error") == offline.calls == []
            assert all(c["mode"] == "dry-run" for e in ws.of("computer.commands") for c in e["cmds"])

    asyncio.run(run())


def test_wake_named_click_requires_safe_focus_and_a_whole_utterance(monkeypatch):
    async def run():
        async with client(monkeypatch, [control("Save")]) as (rig, ws):
            s = rig.s
            split = s._talk_split("click Save and scroll down")
            assert not split.commands and split.rest == "click Save and scroll down"
            assert s.wake_nav_intent(instant.match("click Save"), "click Save", "editor.exe", s.mode)
            await ws.reply("client.state", ax_focus=dict(role="AXSecureTextField", title="Password"))
            assert not s.wake_nav_intent(instant.match("click Save"), "click Save", "editor.exe", s.mode)

    asyncio.run(run())
