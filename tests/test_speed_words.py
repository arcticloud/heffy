"""Speed words: a coordinated open opens both apps while the person speaks.

"open Edge and Pinterest", "открой Edge и Pinterest", "открой Edge, потом
Pinterest": the first app opens from the first stable words of the request
(server/early_act.py); when the words after it name one more clear known
target, they inherit the open verb and open the same direct way — no planner
task ever sees a bare name, and the first app never opens twice. A rest that
is not one clear target (an alternative, a negation, a quote, free words
like "cat pictures") is never split: it goes to the planner with the whole
spoken request as a private hint. RU and EN, with the talk key and after
the name; without the earlier open the whole request stays one task.

No Cyrillic in the source: the Russian phrases come as escapes.
"""

from heffy import instant
from heffy.audio.early_words import opposed, rest_after
from test_early_act_talk import LAUNCH, WordsSTT, finish as finish_talk, make_rig as make_talk_rig, run
from test_early_act_wake import (
    finish as finish_wake,
    make_rig as make_wake_rig,
    settle,
    speak_until_started,
)

# "открой Edge", "открой Edge и Pinterest", "открой Edge, потом Pinterest"
RU_OPEN = "\u043e\u0442\u043a\u0440\u043e\u0439 Edge"
RU_AND = RU_OPEN + " \u0438 Pinterest"
RU_THEN = RU_OPEN + ", \u043f\u043e\u0442\u043e\u043c Pinterest"
RU_OPEN_PINTEREST = "\u043e\u0442\u043a\u0440\u043e\u0439 Pinterest"
# "открой эдж", "майкрософт эдж", "котики", "или"
RU_EDGE = "\u043e\u0442\u043a\u0440\u043e\u0439 \u044d\u0434\u0436"
RU_MS_EDGE = "\u043c\u0430\u0439\u043a\u0440\u043e\u0441\u043e\u0444\u0442 \u044d\u0434\u0436"
RU_CATS = "\u043a\u043e\u0442\u0438\u043a\u0438"
RU_OR = "\u0438\u043b\u0438"


# ------------------------------------------------------------ the instant parser


def test_open_head_finds_the_verb_before_the_target():
    assert instant.open_head("open Chrome") == "open"
    assert instant.open_head("open Google Chrome") == "open"
    assert instant.open_head("please open Chrome") == "open"
    assert instant.open_head("open Chrome please") == "open"
    assert instant.open_head("open example.com") == "open"
    assert instant.open_head(RU_OPEN) == "\u043e\u0442\u043a\u0440\u043e\u0439"
    assert (
        instant.open_head("\u0437\u0430\u043f\u0443\u0441\u0442\u0438 \u0431\u043b\u043e\u043a\u043d\u043e\u0442")
        == "\u0437\u0430\u043f\u0443\u0441\u0442\u0438"
    )
    # no open, or no name after the verb: nothing is inherited
    for said in ("scroll down", "open", "find cat pictures", "what can I say"):
        assert instant.open_head(said) is None, said


def test_clear_target_takes_one_word_a_link_and_a_known_name():
    assert instant.clear_target(instant.match("open Pinterest"), "Pinterest")
    assert instant.clear_target(instant.match("open example.com"), "example.com")
    known = instant.match("\u043e\u0442\u043a\u0440\u043e\u0439 " + RU_MS_EDGE)  # "открой майкрософт эдж"
    assert known is not None and known.text == "Microsoft Edge"
    assert instant.clear_target(known, RU_MS_EDGE), "a name a phrase table knows"
    free = instant.match("open cat pictures")
    assert free is not None, "the grammar alone would open it"
    assert not instant.clear_target(free, "cat pictures"), "free words are for the model"


def test_opposed_words_never_inherit_the_verb():
    for rest in ("or Chrome", "either one", "but not Pinterest", "no cats", "never Chrome"):
        assert opposed(rest), rest
    for rest in (RU_OR + " Chrome", "\u043d\u0435 Pinterest", "\u0431\u0435\u0437 Pinterest"):
        assert opposed(rest), rest
    for rest in ("Pinterest", "Google Chrome", "pinterest.com"):
        assert not opposed(rest), rest


def test_rest_after_sees_the_second_target_whole():
    assert rest_after(RU_OPEN, RU_AND) == "Pinterest"
    assert rest_after(RU_OPEN, RU_THEN) == "Pinterest"
    assert rest_after(RU_EDGE, RU_EDGE + " \u0438 " + RU_MS_EDGE) == RU_MS_EDGE


# ------------------------------------------------------------ the talk key


def test_a_coordinated_open_opens_both_apps_with_no_planner_task(monkeypatch):
    async def go():
        rig = make_talk_rig(monkeypatch, WordsSTT(static=RU_OPEN, final=RU_AND), caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == [RU_OPEN], "the first app opened while the person was still speaking"
        await rig.release()
        await finish_talk(rig)
        assert rig.started() == [RU_OPEN, RU_OPEN_PINTEREST], "the second target inherited the verb"
        assert [i[:2] for i in rig.instants] == [("open", "Edge"), ("open", "https://www.pinterest.com")]
        assert all(i[2] for i in rig.instants), "both opens are launches"
        assert rig.brains == [], "no planner task for a bare name"
        assert rig.s.early_act is None

    run(go())


def test_the_russian_then_form_opens_the_second_app_too(monkeypatch):
    async def go():
        rig = make_talk_rig(monkeypatch, WordsSTT(static=RU_OPEN, final=RU_THEN), caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == [RU_OPEN]
        await rig.release()
        await finish_talk(rig)
        assert rig.started() == [RU_OPEN, RU_OPEN_PINTEREST]
        assert [i[1] for i in rig.instants] == ["Edge", "https://www.pinterest.com"]
        assert rig.brains == []

    run(go())


def test_an_english_coordinated_open(monkeypatch):
    async def go():
        rig = make_talk_rig(monkeypatch, WordsSTT(static="open Edge", final="open Edge and Pinterest"), caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == ["open Edge"]
        await rig.release()
        await finish_talk(rig)
        assert rig.started() == ["open Edge", "open Pinterest"]
        assert [i[1] for i in rig.instants] == ["Edge", "https://www.pinterest.com"]
        assert rig.brains == []

    run(go())


def test_a_coordinated_open_takes_a_link_too(monkeypatch):
    async def go():
        final = "open Edge and pinterest.com"
        rig = make_talk_rig(monkeypatch, WordsSTT(static="open Edge", final=final), caps=LAUNCH)
        await rig.audio(1500)
        await rig.release()
        await finish_talk(rig)
        assert rig.started() == ["open Edge", "open pinterest.com"]
        assert rig.instants[1][0] == "open" and "pinterest.com" in rig.instants[1][1]
        assert rig.brains == []

    run(go())


def test_the_second_app_never_repeats_the_first(monkeypatch):
    async def go(final, first, opened):
        rig = make_talk_rig(monkeypatch, WordsSTT(static=first, final=final), caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == [first]
        await rig.release()
        await finish_talk(rig)
        assert rig.started() == [first], "the app that already opened opens no second time"
        assert [i[1] for i in rig.instants] == [opened]
        assert rig.brains == []

    run(go("open Edge and Edge", "open Edge", "Edge"))
    # the said form differs, the app is the same ("открой эдж" / "майкрософт эдж")
    run(go(RU_EDGE + " \u0438 " + RU_MS_EDGE, RU_EDGE, "Microsoft Edge"))


def test_an_unclear_rest_gets_the_whole_request_as_a_private_hint(monkeypatch):
    async def go():
        final = "open Edge and cat pictures"
        rig = make_talk_rig(monkeypatch, WordsSTT(static="open Edge", final=final), caps=LAUNCH)
        await rig.audio(1500)
        assert rig.started() == ["open Edge"]
        await rig.release()
        await finish_talk(rig)
        assert rig.started() == ["open Edge", "cat pictures"], "the free words are never opened as an app name"
        assert [i[1] for i in rig.instants] == ["Edge"], "the first app opened once"
        (hint,) = rig.starts[1][1]["private_hints"]
        assert final in hint and "already opened" in hint and "cat pictures" in hint
        assert hint in rig.brains[-1].private_hints and hint in rig.brains[-1].hints
        assert rig.brains[-1].runs == ["cat pictures"]

    run(go())


def test_an_alternative_is_never_split_into_a_second_open(monkeypatch):
    async def go():
        final = "open Edge or Chrome"
        rig = make_talk_rig(monkeypatch, WordsSTT(static="open Edge", final=final), caps=LAUNCH)
        await rig.audio(1500)
        await rig.release()
        await finish_talk(rig)
        assert rig.started() == ["open Edge", "or Chrome"], "the alternative goes to the planner as it was said"
        assert [i[1] for i in rig.instants] == ["Edge"], "no second app was opened"
        assert rig.starts[1][1]["private_hints"], "the planner sees the whole spoken request"
        assert rig.brains[-1].runs == ["or Chrome"]

    run(go())


def test_a_negation_after_an_open_keeps_the_whole_request_for_the_planner(monkeypatch):
    async def go():
        final = "open Edge but not Pinterest"
        rig = make_talk_rig(monkeypatch, WordsSTT(static="open Edge", final=final), caps=LAUNCH)
        await rig.audio(1500)
        await rig.release()
        await finish_talk(rig)
        assert rig.started() == ["open Edge", "but not Pinterest"]
        assert [i[1] for i in rig.instants] == ["Edge"]
        assert rig.starts[1][1]["private_hints"]
        assert rig.brains[-1].runs == ["but not Pinterest"]

    run(go())


def test_a_quoted_rest_is_never_split(monkeypatch):
    async def go():
        final = 'open Chrome and "Pinterest and cats"'
        rig = make_talk_rig(monkeypatch, WordsSTT(static="open Chrome", final=final), caps=LAUNCH)
        await rig.audio(1500)
        await rig.release()
        await finish_talk(rig)
        assert rig.started() == ["open Chrome", '"Pinterest and cats"'], "the quoted payload stays whole"
        assert [i[1] for i in rig.instants] == ["Chrome"]
        assert rig.starts[1][1]["private_hints"]

    run(go())


def test_without_the_early_launch_the_coordinated_request_is_one_task(monkeypatch):
    async def go():
        # A client without `open.launch.early`: no open starts while the keys are held, and the
        # whole coordinated request is one planner task, exactly as before.
        caps = ("open", "open.launch", "open.launch.direct")
        rig = make_talk_rig(monkeypatch, WordsSTT(static=RU_OPEN, final=RU_AND), caps=caps)
        await rig.audio(1500)
        assert rig.starts == [], "no early open without the client's early authority"
        await rig.release()
        await finish_talk(rig)
        assert rig.started() == [RU_AND], "one task for the whole request"
        assert rig.instants == []
        assert rig.brains[-1].runs == [RU_AND]

    run(go())


# ------------------------------------------------------------ after the name


def test_after_the_name_the_second_app_opens_through_the_wake_route(monkeypatch):
    async def go():
        rig = await make_wake_rig(monkeypatch, static="Heffy " + RU_OPEN, final="Heffy " + RU_AND, caps=LAUNCH)
        await rig.name()
        await speak_until_started(rig)
        await settle()
        assert rig.started() == [RU_OPEN]
        assert rig.instants == [("open", "Edge", "wake", True)]
        await rig.speak(30)
        await rig.end()
        await finish_wake(rig)
        assert rig.started() == [RU_OPEN, RU_OPEN_PINTEREST]
        assert rig.instants == [("open", "Edge", "wake", True)], "one launch authority: no second instant open"
        # The rest keeps the wake origin and goes through the regular planner, with the
        # inherited verb as its request and both private hints: the person's whole
        # spoken request, and that the first open is already handled.
        (text, kw), *_ = [s for s in rig.starts if s[0] == RU_OPEN_PINTEREST]
        assert kw["origin"] == "wake" and kw["provider"] == rig.s.cfg.provider, "the planner plans it"
        whole, handled = kw["private_hints"]
        assert RU_AND in whole and "already opened" in whole
        assert "already handled" in handled and "never duplicate" in handled
        assert rig.brains[-1].runs == [RU_OPEN_PINTEREST]
        assert rig.brains[-1].private_hints == list(kw["private_hints"])
        assert rig.heard_ends() == [True], "one terminal wake.ended for the one request"
        assert rig.asked() == [], "nothing dangerous was asked"

    run(go())


def test_after_the_name_an_unclear_rest_reaches_the_planner_with_the_hint(monkeypatch):
    async def go():
        final = "Heffy " + RU_OPEN + " \u0438 " + RU_CATS
        rig = await make_wake_rig(monkeypatch, static="Heffy " + RU_OPEN, final=final, caps=LAUNCH)
        await rig.name()
        await speak_until_started(rig)
        await settle()
        assert rig.started() == [RU_OPEN]
        await rig.speak(30)
        await rig.end()
        await finish_wake(rig)
        assert rig.started() == [RU_OPEN, RU_CATS]
        assert [i[1] for i in rig.instants] == ["Edge"], "the first app opened once"
        (hint,) = rig.starts[1][1]["private_hints"]
        assert (RU_OPEN + " \u0438 " + RU_CATS) in hint and "already opened" in hint
        assert hint in rig.brains[-1].private_hints and hint in rig.brains[-1].hints
        assert rig.brains[-1].runs == [RU_CATS]

    run(go())


def test_after_the_name_without_a_direct_launcher_nothing_opens_early(monkeypatch):
    async def go():
        # An older `open.launch` client: the early open needs the direct contract, and the
        # coordinated request (no single launch target) starts as one planner task.
        rig = await make_wake_rig(
            monkeypatch,
            static="Heffy " + RU_OPEN,
            final="Heffy " + RU_AND,
            caps=("open", "open.launch"),
        )
        await rig.name()
        await rig.speak(60)
        assert rig.starts == [] and rig.heard_ends() == []
        await rig.end()
        assert rig.asked() == [], "the coordinated request is no single launch request: no question"
        await finish_wake(rig)
        assert rig.started() == [RU_AND], "one task for the whole request"
        assert rig.instants == []
        assert rig.brains[-1].runs == [RU_AND]

    run(go())
