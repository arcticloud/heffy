"""Speed: a Windows direct open waits briefly for the client's sound report.

The wake.sound report can bless exactly one thing: a direct launchable open
heard on Windows (the client said its platform is windows), after that
request's terminal wake.ended, while the report window is still open. The
server waits at most 350 ms for the report. "silent" starts the exact request
with no question at all; "unknown" or "playing" asks the existing "Heard:
..." question first: a spoken yes is permitted when the client could not
tell, while "playing" needs a physical answer, because the microphone is
hearing the computer's own sound and a spoken yes cannot be trusted. The
report itself never answers the question, and nothing starts before the
person's yes.
"""

import asyncio
import time

from test_speed_heard import FakeHost


class WindowsHost(FakeHost):
    """The Heard fake host as a Windows client: open.launch.direct (and the
    older open.launch too), its platform is windows, and the terminal
    wake.ended of the request just heard is behind it."""

    def __init__(self, *, approve=None):
        super().__init__(approve=approve, launch_direct=True, launch_request=True)
        self.platform = "windows"
        self._wake_terminal = True


def test_windows_direct_open_waits_for_delayed_silent_report_and_starts_silently():
    async def run():
        host = WindowsHost()
        task = asyncio.create_task(host.wake_heard_request("open the browser"))
        await asyncio.sleep(0.05)  # the server is inside its brief sound wait
        assert host.starts == [] and host.asked == [], "the direct open waits for the report"
        host.wake_sound_reported({"sound": "silent"})
        await task
        ((text, kw),) = host.starts
        assert text == "open the browser"
        assert kw.get("origin") == "wake"
        assert host.asked == [] and host.wake_question is None

    asyncio.run(run())


def test_windows_direct_open_unknown_waits_briefly_then_asks_with_voice_yes():
    async def run():
        host = WindowsHost(approve=None)
        t0 = time.monotonic()
        await host.wake_heard_request("open the browser")  # no report in time: unknown
        assert time.monotonic() - t0 < 2.0, "the wait for the sound report stays brief"
        assert host.wake_question is not None
        await host.wake_question
        ((event, _, question),) = host.asked
        assert event == "confirm.request"
        assert question["summary"] == "Heard: open the browser"
        assert question["wake"] is True
        assert question["voice"] is True, "a client that could not tell still permits a spoken yes"
        assert host.starts == [], "no task starts on unknown before the person's yes"

    asyncio.run(run())


def test_windows_direct_open_playing_report_asks_for_a_physical_answer():
    async def run():
        host = WindowsHost(approve=None)
        task = asyncio.create_task(host.wake_heard_request("open the browser"))
        await asyncio.sleep(0.05)
        assert host.starts == [] and host.asked == []
        host.wake_sound_reported({"sound": "playing"})
        await task
        if host.wake_question is not None:
            await host.wake_question
        ((event, _, question),) = host.asked
        assert event == "confirm.request"
        assert question["summary"] == "Heard: open the browser"
        assert question["wake"] is True
        assert question["voice"] is False, "the mic hears the computer's own sound: a click, not a spoken yes"
        assert host.starts == []

    asyncio.run(run())


def test_windows_direct_open_decline_and_approve_on_the_exact_request():
    async def run():
        declined = WindowsHost(approve=False)
        await declined.wake_heard_request("open the browser")
        await declined.wake_question
        ((_, _, question),) = declined.asked
        assert question["summary"] == "Heard: open the browser"
        assert declined.starts == [], "a decline starts nothing"

        approved = WindowsHost(approve=True)
        await approved.wake_heard_request("open the browser")
        await approved.wake_question
        ((text, kw),) = approved.starts
        assert text == "open the browser", "the exact request as heard is what starts"
        assert kw.get("origin") == "wake"

    asyncio.run(run())
