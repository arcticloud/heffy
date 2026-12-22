"""Named clicks through a fake accessibility client and the real dispatch gate."""

import asyncio
import json
from contextlib import asynccontextmanager
from types import SimpleNamespace

import pytest
from brain_host import as_brain_host

from heffy import instant, named_control
from heffy.server.session import NoModel, Session
from heffy.types import Frame
from test_instant import NoNetwork
from test_talk import CAPS, Client, make_rig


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
        "click the first video",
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

    async def reply(self, kind, **data):
        await self.session.receive(json.dumps(dict(type=kind, data=data)))

    def screen(self, *, changed=False):
        heard = self.session.wake_heard_t or 0.0
        shown = max(self.session.clock.now(), heard + 0.000001)
        return self.session.ring.push(Frame(b"", 128, 96, shown, changed=changed))

    async def send(self, raw):
        await super().send(raw)
        if not isinstance(raw, str):
            return
        event = json.loads(raw)
        kind, data = event["type"], event["data"]
        if kind == "wake.ended" and data["heard"]:
            self.screen()
        elif kind == "ax.query" and "at" in data:
            self.points.append((data["at"]["x"], data["at"]["y"]))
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
async def client(monkeypatch, elements, *, mode="drive", supports_ax=True, names_points=False, **kw):
    # Reuse the scripted audio rig but run the real brain, gate and session job.
    as_brain_host(monkeypatch, "windows")
    caps = (*CAPS, "ax.query") if supports_ax else CAPS
    caps = (*caps, "ax.at") if names_points else caps
    rig = await make_rig(monkeypatch, caps=caps, mode=mode, front="editor.exe", early="off")
    s = rig.s
    monkeypatch.setattr(s, "brain", Session.brain.__get__(s))
    monkeypatch.setattr(s, "run_instant", Session.run_instant.__get__(s))
    monkeypatch.setattr(s, "fresh", Session.fresh.__get__(s))
    ws = rig.ws = s.ws = AxClient(s, elements, **kw)
    ws.screen()
    await ws.reply("client.state", frontmost_app="editor.exe", ax_focus=dict(role="field", title="Search"))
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
    "miss", ["none", "dangerous", "duplicate", "disabled", "old", "moved", "unsupported", "timeout"]
)
def test_lookup_miss_goes_to_the_planner_once_with_original_task(monkeypatch, miss):
    calls = []
    said = "click Delete" if miss == "dangerous" else "click Save"
    title = "Heffy, " + said

    async def run():
        elements = {
            "none": [],
            "dangerous": [],
            "duplicate": [control("Save"), control("Save", x=70)],
            "disabled": [control("Save", enabled=False)],
            "timeout": None,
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
