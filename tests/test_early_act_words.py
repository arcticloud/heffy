"""Word helpers for acting on a request while it is still being spoken."""

from heffy.audio.early_words import (
    StableRequest,
    actionable,
    rest_after,
    stable_prefix,
    trim_connective,
    words,
)

# "открой хром и найди котиков" and its pieces, as escapes (no Cyrillic in the source)
RU_FULL = "\u043e\u0442\u043a\u0440\u043e\u0439 \u0445\u0440\u043e\u043c \u0438 \u043d\u0430\u0439\u0434\u0438 \u043a\u043e\u0442\u0438\u043a\u043e\u0432"
RU_OPEN = "\u043e\u0442\u043a\u0440\u043e\u0439 \u0445\u0440\u043e\u043c"
RU_FIND = "\u043d\u0430\u0439\u0434\u0438 \u043a\u043e\u0442\u0438\u043a\u043e\u0432"


def test_words_are_normalized():
    assert words("Open Chrome, and go to Pinterest.") == ["open", "chrome", "and", "go", "to", "pinterest"]
    assert words("[BLANK_AUDIO]") == []
    assert words("don't  stop") == ["don't", "stop"]


def test_stable_prefix_is_whole_words_only():
    assert stable_prefix("open Chr", "open Chrome") == "open"
    assert stable_prefix("open Chrome", "open Chrome and go to") == "open Chrome"
    assert stable_prefix("Chrome", "open Chrome") == ""
    assert stable_prefix("", "open Chrome") == ""
    # a written word that is only partly shared is left out whole
    assert stable_prefix("open pinterest", "open pinterest.com") == "open"


def test_stable_prefix_keeps_the_spelling_of_the_new_transcript():
    assert stable_prefix("open chrome and", "Open Chrome, and go") == "Open Chrome and"
    assert stable_prefix("open chrome", "Open Chrome, and go") == "Open Chrome"
    assert stable_prefix("go to pinterest.com and", "Go to Pinterest.com, and then") == "Go to Pinterest.com and"


def test_trim_connective_drops_dangling_words():
    assert trim_connective("open Chrome and") == "open Chrome"
    assert trim_connective("and go to Pinterest") == "go to Pinterest"
    assert trim_connective(", then, open Chrome, and,") == "open Chrome"
    assert trim_connective("and") == ""
    assert trim_connective("search for salt and pepper") == "search for salt and pepper"


def test_rest_after_returns_the_remaining_words():
    final = "Open Chrome, and go to Pinterest and find cat pictures."
    assert rest_after("open Chrome", final) == "go to Pinterest and find cat pictures"


def test_rest_after_is_empty_when_nothing_was_added():
    assert rest_after("open Chrome", "Open Chrome.") == ""
    assert rest_after("open Chrome", "open chrome okay") == ""
    assert rest_after("open Chrome", "open chrome, and") == ""


def test_rest_after_is_none_when_the_final_does_not_begin_with_the_started_text():
    assert rest_after("open Chrome", "open Chromium and search cats") is None
    assert rest_after("open Chrome", "Chrome") is None
    assert rest_after("open Chrome and go", "open Chrome") is None
    # the end of the started text falls inside one written word
    assert rest_after("open pinterest", "open pinterest.com") is None


def test_actionable_refuses_filler_stop_name_and_one_word():
    for text in ("um okay", "okay", "stop", "stop it", "Heffy", "open"):
        assert not actionable(text), text
    for text in ("open Chrome", "go to Pinterest", "search for cats"):
        assert actionable(text), text
    assert not actionable("the weather is nice today")
    assert actionable("open", min_words=1)


def test_stable_request_needs_two_agreeing_partials():
    plain = StableRequest()
    assert plain.feed("open") is None
    assert plain.feed("open Chrome") is None  # the two share only "open"
    assert plain.feed("open Chrome and go to") == "open Chrome"

    named = StableRequest("Heffy")
    fed = [named.feed(p) for p in ("Heffy", "Heffy open", "Heffy open Chrome", "Heffy open Chrome and go")]
    assert fed == [None, None, None, "open Chrome"]


def test_stable_request_answers_again_only_when_the_request_grew():
    req = StableRequest()
    assert req.feed("open Chrome") is None  # the first partial never answers
    assert req.feed("open Chrome and go to Pinterest") == "open Chrome"
    assert req.feed("open Chrome and go to Pinterest and") == "open Chrome and go to Pinterest"
    assert req.feed("open Chrome and go to Pinterest and find") is None  # same request once the "and" is trimmed
    assert req.feed("open Chrome and go to Pinterest and find cat") == "open Chrome and go to Pinterest and find"


def test_stable_request_does_not_start_on_a_half_heard_word():
    req = StableRequest()
    assert req.feed("open Chr") is None
    assert req.feed("open Chro") is None


def test_stable_request_never_starts_a_stop():
    req = StableRequest("Heffy")
    assert [req.feed(p) for p in ("Heffy stop", "Heffy stop", "Heffy stop it", "Heffy stop it")] == [None] * 4


def test_stable_request_holds_an_incomplete_multi_word_app_name():
    for first, fuller, done in (
        ("Open Microsoft", "Open Microsoft Edge", "Open Microsoft Edge and go to Pinterest"),
        ("Open Google", "Open Google Chrome", "Open Google Chrome and go to Pinterest"),
    ):
        req = StableRequest()
        assert req.feed(first) is None
        assert req.feed(fuller) is None  # the name has grown past the first word
        assert req.feed(done) == fuller.rsplit(" and", 1)[0]

    # "open Edge and Pinterest" still starts as soon as the two partials agree
    edge = StableRequest()
    assert edge.feed("open Edge") is None
    assert edge.feed("open Edge and Pinterest") == "open Edge"


def test_stable_request_holds_an_incomplete_multi_word_app_name_in_russian():
    ru_ms = "\u043e\u0442\u043a\u0440\u043e\u0439 \u043c\u0430\u0439\u043a\u0440\u043e\u0441\u043e\u0444\u0442"
    ru_ms_edge = ru_ms + " \u044d\u0434\u0436"
    ru_google = "\u043e\u0442\u043a\u0440\u043e\u0439 \u0433\u0443\u0433\u043b"
    ru_google_chrome = ru_google + " \u0445\u0440\u043e\u043c"
    for first, fuller in ((ru_ms, ru_ms_edge), (ru_google, ru_google_chrome)):
        req = StableRequest()
        assert req.feed(first) is None
        assert req.feed(fuller) is None
        assert req.feed(fuller + " \u0438 Pinterest") == fuller


def test_stable_request_in_russian():
    req = StableRequest()
    assert req.feed(RU_OPEN) is None
    assert req.feed(RU_FULL) == RU_OPEN
    assert rest_after(RU_OPEN, RU_FULL) == RU_FIND
    assert trim_connective(RU_OPEN + " \u0438") == RU_OPEN
    assert actionable(RU_OPEN)
