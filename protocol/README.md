# The client-brain protocol

`heffy-protocol.v1.json` is the client-brain wire contract as JSON Schema
(draft 2020-12). One WebSocket per session at `ws://127.0.0.1:8765/v1/session`.
Each text frame is one JSON envelope `{type, id, session, ts, data}` and
validates against the schema; binary frames carry media with a 13-byte header
(`x-media`).

`keys.v1.json` is the key-name table (generated from `src/heffy/act/keys.py`). The brain resolves
every alias the model may write once and sends each key in `press`, `hold` and `release` lines by its
wire name: the canonical name, except `backspace` for the Backspace key (canonical `delete`) and `=`
for `+`, so no line from the brain says `delete`. Clients accept the same aliases;
`tests/test_key_names.py` and `clients/windows/src/keys.rs` both walk the table.

## What the file holds

- `$defs/Envelope`: the envelope, the list of event types, and which `data`
  schema each type uses. Brain frames always carry `id`, `session` and `ts`.
- One `$defs` entry per payload, with `x-events` (the event names that use it),
  `x-direction` (`client-to-brain` or `brain-to-client`), `x-swift` (the
  Swift type) and `examples`.
- `x-media`, `x-modes` (`dry-run` is the default), `x-capabilities`,
  `x-client-errors` and `x-observed-via`: the enumerations clients share.
- `x-open`: `open "..."` (apps, folders, web links, mail drafts): what each mode does,
  `observed`, the errors, and how the Windows client resolves names. Clients other
  than the macOS app advertise the `open` capability when they can open; the brain
  plans open lines only for them.
- `x-draw`: drawing on screen (shapes, ink, the answer card): the lines, options,
  limits and user controls. The macOS client implements it. The Windows app
  draws and sends the `draw` capability while drawing is on in its Settings,
  but sends no `draw.event` yet; Linux is marked TODO there and does not send
  `draw`.

Unknown fields are rejected (`additionalProperties: false`), so a field added
on one side and not here fails the tests.

## Who checks it

| Implementation | Test |
|---|---|
| Python brain | `tests/test_protocol_spec.py`: the events the brain receives and emits match the spec, emitted keyword fields are known, every frame of a fake dry-run session validates, the media header and modes match |
| Swift client | `tests/test_protocol_spec.py` reads `Protocol.swift` (events, fields, JSON types, what may be null); `ProtocolSpecTests.swift` decodes every example into the Swift types |
| Rust clients | `clients/core/tests/spec.rs`: events, media header, modes, client payload keys, brain examples parse |
| Rust brain | `clients/protocol/tests/spec.rs`: every client example decodes for each of its events, every payload accepts all of its schema's properties and rejects unknown ones |

`make test-protocol` runs all four.

## Changing the protocol

1. Edit the schema first, with an example for any new payload.
2. Update the brain, the Swift client and `clients/protocol/src/` (`lib.rs`
   for the clients, `brain.rs` for what the brain receives).
3. `make test-protocol`. A new optional field keeps v1; removing or renaming a
   field, or changing what a field means, needs v2 at a new path.

## Rules every client keeps

- Dry-run is the default mode: plan every event, post nothing.
- Guide mode never acts: the client itself refuses every input-posting line
  (click, press, type, element lines) in a guide session, whatever the brain sends.
- `session.create.platform` (`macos`, `windows`, `linux`; absent: the brain
  assumes its own OS) tells the brain which keyboard to plan for: ctrl
  shortcuts on Windows and Linux, where `cmd` is the Windows or Super key.
- Full-screen capture is the default; Private mode binds to one app instance
  (pid plus start time) and fails closed (no window, no frame; a foreign frame
  or a reused pid stops capture for good).
- `client.state.ax_focus` (the focused element: role, name, dialog text, never a
  value; a password field by its name only) comes from the bound target only, or
  from the app in front without one. `after_cmd` names the last command run.
  Windows can add `program`, a file name such as `WindowsTerminal.exe`
  (at most 64 characters, never a path). If the element's program is unknown,
  only an unbound session may fall back to the foreground window's program.
  The brain uses this hint to recognize terminals and launchers, keep their
  typed lines separate and ask before a paste or a command. It never
  cancels a confirmation its role or a terminal program asks for; the one
  thing it lifts is the window-title guess on a text field of a program
  that is not an editor (a page field "SSH key" in a browser is not a
  terminal). Older clients, macOS and Linux can omit this field.
  A pre-S1 Python brain ignores the extra field. A validator using the
  pre-S1 schema rejects it, so update strict receivers before senders.
  Windows reports `page: "youtube"` when a supported browser's foreground
  window title identifies YouTube. The caption and URL are never sent as
  `page`. The field is omitted for unknown sites and on macOS and Linux.
- `ax.query` with `at` (capability `ax.at`, the Windows client): before a pixel
  click, double click, drag, mouse press or release goes out in a session
  without an element table (or on no entry of its table), the brain asks the client to name the control
  under the point (`ax.result.at`: role, name, dialog text, program; never a
  value, never the app's own windows, never another app than the target). The
  safety gate asks before a click on Send, Pay, Delete or OK in such a dialog;
  when nothing names the control and the checker does not see the screenshot,
  it asks too ("the target under the pointer is unknown"). Only a control role
  (button, link, tab, menuitem, checkbox, radio, combobox, field, securefield,
  slider, row, cell) with its own non-empty name names it: a pane (`group`), a
  window, a page (`document`), bare text or an image, another role, an empty
  name, or a name the client took from an ancestor (`named_by: "ancestor"`)
  leaves the target unknown. The Windows client reports the text or icon
  inside a button, link or menu item as that control. It only ever adds a
  confirmation; a client without the capability is never sent such a query.
- Accessibility reads only the bound target. Secure text fields and everything
  under them are never read or listed. Another app's name never goes to the
  brain (`client.state.frontmost_app` is the target's name or null).
- Esc twice stops everything (`computer.input.nack` with scope `escape`). A client
  that draws clears its drawings on one Esc and says so (`draw.event` cleared).
- Drawings never post input and are never drawn over a password field.
- A client without UI denies every `confirm.request`. When the question's
  `summary` shows a text clipped (a long `type` or `open`, the line a Return
  runs in a terminal), the brain adds `detail`: the whole text, at most 20,000
  characters, every control and format character written as its escape. The
  Windows app shows it in a scrolling box under the question in its panel
  (written as text, every hidden character escaped again), and its pill
  then offers only the panel, never Yes, so a yes is given only where the
  whole text shows; the macOS app decodes it but does not show it yet.
- `client.state.frames_held` (at most 200 printable characters, never empty)
  says why the client holds frames (a password field it cannot hide, a
  capture that fails). Windows also reports recurring capture failures until
  there has been a clean capture window. The brain then starts no turn and
  sends no input line until the hold clears and a frame newer than the hold
  arrives. A malformed one
  rejects the whole report. Whether or not a client reports holds, in
  Background and Drive a pointer, key or typing line waits up to 10 s for a
  frame at most 3 s old, and is not sent without one.
- The brain listens on loopback only unless the user opts into a remote brain.

## The action ledger (exactly-once steps, issue #11)

The same planner step must never click, type or launch twice. The brain
sends every action line with two optional ids: `task_id` (a durable,
globally unique task id: the brain's session id plus its task number, so it
never collides with an older brain run's ledger) and `step_id` (a step id
bound to that one command, unique within the task and never reused for a
different action of it). Both ids are required for the client to ledger a
line. Moves, releases and safety cleanup never carry them and are never
deduplicated; direct Live, MCP and Insert calls outside a task send no ids
at all.

The client records each step in its own ledger and answers a line whose
step is already applied with `ok: true` and an `observed`
`StepObservation` instead of acting again:
`{"via": "ledger", "status": "already_applied", "step_id": ...}`. The brain
never re-sends a step whose observation says `already_applied`.

Every delivery of a ledgered action carries an `attempt` number chosen by
the brain: the first delivery of a step is 1, each later delivery of the
same step (an explicit retry or a same-id recovery after a lost
acknowledgement) goes up by one, and a new step starts again at 1.

`status` `uncertain` says the client cannot vouch for the step (it was
interrupted with it, its effect was partial or ambiguous, or its
acknowledgement was lost): nothing repeats blindly, the brain waits for a
fresh capture and the planner reads the screen and decides. Freshness is
causal, never a clock comparison across two machines: the client stamps
every `media.frame.meta` with `after_task`, `after_step` and
`after_attempt`, the highest ledger `(step, attempt)` it had received
(applied or not) before the capture started. Recovery unlocks only on a
frame of the same task whose `(after_step, after_attempt)` is at least
the uncertain step and its latest dispatched attempt; a stamp without an
attempt never unlocks it (fail closed), whatever its timestamps say. `status`
`not_retried` says the step failed with a confirmed no effect earlier and
the line carried no `retry`: such a step runs again only when the brain
explicitly re-sends the same task and step ids with `retry: true`.

The ledger writes its durable `Started` record before the side effect is
posted (a failed write blocks the input and says so), retains a task's
records until the task is safely retired (`done` or `stopped`), and stores
no screen content and no typed text: its key is a SHA-256 over the action
kind and parameters, the app or display the line acts on, the target
element's id and name, the SHA-256 of any typed text, the task id and the
step id. Records are looked up by the immutable task and step ids first, so
an expired accessibility table cannot change the target fingerprint.

The fields are optional in both directions, so an older brain keeps the
current behaviour (no ledger, every line runs) and an older client
ignores the ids and acts as before.

## Routines of instant commands

The app can save a short list of instant commands under a name (the person
types "save last 2 as NAME" in the panel). It sends them with
`local_routines.set` once `session.created.local_routines` is true, and again
after every change; an empty list clears them. The brain keeps them in this
session only and never writes or changes one. "run NAME" (or "run NAME with
the words ...", in any language of the phrase tables) matches every step again
as an instant command, so each one goes through the safety gate and the mode
like a typed command, and a step that is not one stops the routine. A routine
never replays a click (a click needs a pointer the person gave for one
request), never takes the person's one-use launch permission and never starts
from a wake request. `local_routines.set` never starts a task.

`say {local: true}` marks Heffy's own words, written on this computer with no
model ("what can I say", the routine list, the clipboard notice); the panel
shows only those as Heffy's own answer. `task.updated {local}` is `command`,
`routine` or `answer` for a task that ran with no model at all, and
`task.updated {secret: true}` says an instant command of the task typed into a
password field or a field the brain could not read, so the app never saves it
in a routine or in Memory.

## Saved routines

A client that owns local routines advertises `routines` in `session.create`.
Wait for `session.created.routines == true` before sending `routines.set`.
That message replaces the named plans in this session only. An empty list
clears them. Registration never starts a task or reads another client's files.

In Private mode, the last `task.updated` for a successful, user-started
planner task can include a `routine` candidate. Offer it for review before
saving. A done status alone is insufficient. Each step names a role and
label, or explicitly returns control to the planner. A search step references
a one-based word in the original request. No element numbers, coordinates,
field values or raw typing commands belong in a routine. A single left click
can become a press on the named element under it. For other gestures the
element, when known, is only a hint for the planner.

The user can type or say `run <name>` in the same target app. An explicit Run
button sets `input.text.append.routine_only` to reject a missing routine
instead of treating the stale name as a new request. A unique,
enabled target in the current table goes through normal safety checks,
confirmation and client acknowledgment. An unresolved step passes the
original request and progress to the configured planner. A denial, a stop
or an uncertain acknowledgment ends the run. Guide never acts. Clients
without this capability keep the ordinary task flow.

## Wake word

A client that can stream its microphone and show that it is listening
advertises `wake` in `session.create` (the Windows app); a brain that
listens for a name then says `wake: true` in `session.created`. A client
never sends `wake.start`, nor a wake stream, to a brain without it (an older
or hand-started one). `wake.start {words: [name], sensitivity}` turns
listening on; the brain answers `wake.state {on, word, heard_as}` or
`wake.state {on: false, error}`. The client opens its microphone only on
`wake.state {on: true}` for the name it sent; no answer in time (two minutes
in the Windows app), an error, `wake.state {on: false}` while it listens, or a lost connection
closes it, and the client does not listen again by itself after a
reconnect until the new brain says `wake: true` and acknowledges a new start.
The Windows app requires its own verified brain. A name or sensitivity change
closes the microphone until the replacement detector answers. Wake audio is
never saved for push to talk or replayed across connections. Its indicator (on Windows
a red dot on the tray icon and a line in the panel) follows the microphone,
not the brain's state.

Clients that support open conversation also advertise `wake.talk`. With
`wake.start {talk_idle_s: 30}`, one name opens a conversation and further
commands run without saying the name again. `talk_idle_s` accepts 0–120
seconds (missing or zero means one request per name). The brain sends
`talk.state {open, idle_s, left_s, reason}` on opening, restarting the
silence timer, and closing. Reasons are `opened`, `heard`, `silence`,
`stop` and `off`. The conversation closes after the configured continuous
silence. For each subsequent command the brain sends `wake.detected
{word, at, follow: true}` and `wake.ended {heard: true}` together, just
before running it and after the preceding command finishes. The client
accepts follows only in an open conversation, without a chime or stopping
speech. Older clients keep the one-request behaviour.

`wake.talk.state`, sent together with `wake.talk`, promises two things: the
client reports `client.state` all through the conversation, so the brain knows
the app in front after a person switched windows by hand, and after
`wake.ended {heard: true}` it runs a command that is already waiting before it
takes the picture for the request. For such a client the brain sends a
shortcut that only shows, moves or plays something (a new tab, a scroll, the
volume) after its `wake.sound` and does not wait for a new frame. Commands
that type, delete, close or click still wait for one.

From then on every media kind 2 chunk goes to the brain's local wake word
detector and stays on this computer: no early transcription, no cloud
service, nothing written to disk, and at most 1.5 s kept in memory for the
words said right after the name. A sound that only comes close to the name
is shown to the speech-to-text model as well, when that model runs on this
computer and is loaded (1.3 to 1.8 s of audio; up to 5 s are kept
meanwhile). If it was the name, the brain goes on as if the detector had
heard it; if not, the sound is forgotten. The brain refuses `wake.start` when
its detector does not run on this computer or its model is not downloaded
(`heffy wake-model install`, Settings > Voice), or when a model file's
SHA-256 does not match its pin (checked on each detector start,
including retries). The error asks for another download. Any failure of the
detector, starting or running, ends in `wake.state {on: false, error}`
and the session goes on; the client does not send the same `wake.start`
again by itself. The detector runs on a worker thread and takes no chunk
over a second and no more than 1.25 x real time after a 5 s head start;
what is over is dropped. A `wake.start` while a request is being said ends
that request with `wake.ended {heard: false}` first.

When it hears the name the brain sends `wake.detected {word, at}`. What
follows is recorded like push to talk until the speaker pauses (at most
15 s), then `wake.ended {heard}`; with `heard: true` it is transcribed. The
name alone, then a pause, then the request works the same way; nothing said
within 6 s ends with `heard: false`, and then nothing goes to
speech-to-text and the brain ignores the name for 5 s (15, 30, then 60 s
for each such trigger in a row; a real request resets it), so a sound-alike
in a video does not keep interrupting.

A request heard after the name is not one the person made with a key: any
voice the microphone picks up can say the name, a video or a call included.
After `wake.ended {heard: true}` the client sends one `wake.sound {sound}`.
The brain waits for the transcription before taking another detection.
Only the first report counts for that transcription. A client without a
person to answer a wake confirmation must deny it, even in automatic
approval mode. The report says whether this computer played sound while the name and the
request were heard (`silent`, `playing`, or `unknown` when it cannot tell;
the Windows app reads the output devices' peak meters while the wake stream
is open, and not while the stream is muted for its own voice). Then:

- "Heffy, stop" (the whole utterance a stop word) stops like Esc twice,
  always, and the brain sends `error {code: "wake_stop"}` saying a spoken
  stop was heard and, when the sound was not `silent`, that the computer was
  playing sound (or that it could not tell).
- A request whose words name nothing dangerous starts at once as a task with
  origin `wake`, whatever `wake.sound` says (0.2.5).
- A request with a dangerous word (the gate's risk words), whether the sound
  was `silent`, `playing`, `unknown` or not reported: the brain does not start
  it. It sends `confirm.request {wake: true, summary:
  "Heard: <request>"}` (no `cmd_id`; a request over 500 characters shows
  its start and its end, with the whole text as `detail`); `confirm.reply`
  approved starts it as
  a task with origin `wake`; no, or no answer within 30 s, drops it. A
  request the person makes meanwhile (typed, push to talk, a re-activated
  task) or a stop withdraws the question first (`computer.label.updated`
  Listening, which a client takes as a denial). A client shows this
  question even after its own stop; its yes clears the stop.

`task.updated {planned_by}` (optional) says how a task was planned once it
started: `builtin` for an instant command and `routine` for a saved routine
(no model was called for either), `words` for an instant command that the
decider named when no phrase matched the person's own words, otherwise the
planner's provider spec (`anthropic:claude-haiku-5-5`). A task can change from
the provider spec to `words` once, before anything was sent for it. Apps show
it in History so a person can see whether a request reached a model. It
carries no token count or price.

The Windows client offers `open.launch` and `open.launch.direct` with its
owner-verified brain. An explicit open, typed or spoken, can use it in any
mode. The client matches the target to the request and consumes its
permission on the first open. `open.launch` alone keeps the older contract:
a spoken open waits for the person's confirmed transcript, and that transcript
(stripped of the wake name) is the exact task title. With `open.launch.direct`,
a paired wake open and a talk-key open start without a question, and a
wake task title keeps the words as heard, name included. With
`open.launch.early` as well, the client already holds the talk-key authority
while the keys are held, so the brain may start that open from a stable partial
transcript before the release; without it the open waits for the release.
The client names the held recording in `client.state` `talk_recording`; the
brain starts such an open only with that number, puts it on the task
(`task.updated` `recording`) and on its launch `open` (`recording`), and the
client spends its hold authority only on an open with the same number.
The launcher accepts installed apps, home folders and HTTP(S) links. Model
commands, saved routines, History replays, MCP and Live still use the
session's normal mode and scope. A replay the person explicitly starts from
a preview of a wake request keeps its wake origin.

The Windows client offers `system.basic`: it can lock the computer and change
the brightness of the screen under the window in front, which no key does. The
line is `system lock`, `system brightness 60` (percent) or
`system brightness +10` (a step up or down). Only Heffy's own instant commands
send it, one line for one request. The command carries the `task_id` of that
task, as `task.updated` numbered it, and the client runs it only while a
`builtin` or `words` task with that number, made by the person (origin `user`
or `wake`), is active and has not used its line. Models, saved routines, MCP
and Live never get one. The client answers `brightness_unsupported` for a
monitor that does not let programs change its brightness, and
`system_timeout` after 3 seconds.

For audio media (kind 2) `ts` is the capture time of the chunk's first PCM
sample, not when the client later sent it; the end of the last sample is
`ts` plus payload bytes / 2 / 24000. A client's `confirm.voice` may carry
`sound_from` and `sound_to`, the client-clock interval its peak-meter
verdict covers (the same clock as media `ts`). `sound_to` is the time of the
last actual meter reading, not `now` while the meter could be behind it.
While silent, the Windows client repeats this report so the interval reaches
the latest captured audio. A spoken yes or no counts only when the silent
interval covers the answer audio from its first sample through the end of its
last sample; a stale silent sent before the audio ended, or a client without
coverage, cannot approve it.

A paired wake request can directly open an installed app by name, a home
folder or a known site or search template, whatever the sound report.
Other web addresses require a silent report or the person's approval. The launch path checks the
mandatory URL and shell rules without a risk model. Other wake requests
use the planner with confirmations on and stay out of Memory and the
planner's history. Re-activating a wake task keeps its origin.

When the client offers `voice.mode`, the brain can report an exact spoken
request to switch to Background. The client accepts it only for current
talk-key audio or a wake request that received its sound report
or received the person's approval. The command does not answer other questions.

Opening an address, or typing one into a browser's address bar,
asks first in such a task, whatever the switch, when the address's host or
site is not spelled out in the words that were heard (search engines
included); `data:`, `javascript:` and `vbscript:` addresses are refused in
every task.

A heard request plans on a screen from after it. The Windows client sends
its `wake.sound` only for a request the app accepted (its microphone open
and unmuted, the person at the desk, the name the brain acknowledged).
It lifts the person's stop, sends the sound report immediately, then
tries to take a fresh frame. A held frame does not change the sound verdict
or prevent an app from opening. From every `wake.ended {heard:
true}` until a frame goes out, reported or not, it answers a yes with a no
and says why (the app's resume for the yes takes one first). The brain
plans a task with origin `wake` only on a frame shown after the request
ended (a picture sent again counts from when it was first sent): it waits
for one as it does after a stop or a hold, and the task fails rather than
plan on the old screen.

The brain refuses simultaneous wake and Live streams. To switch modes,
stop the current stream before starting the other. Wake recordings stay
separate from the push-to-talk buffer.

The client stops the stream, or sends `wake.stop`, while push to talk is
held (push-to-talk audio must never reach the detector), while the
computer is locked, disconnected or on a secure desktop, and while its own
voice is queued, rendered or played, for the name and for the request
after it alike, so the agent cannot wake itself or speak into a request. `wake.start` again with
another name or sensitivity applies at once. Esc twice drops a request being
said and keeps listening for the name.

Test the name (Settings > Voice): a brain that says `wake_test: true` in
`session.created` takes `wake.test.start {words: [name], sensitivity}`. It
answers `wake.test.state {on: true, word, seconds}` (or `{on: false,
error}`), and only then does the client open the microphone, with its
indicator, and stream media kind 2 as for wake listening. The same local
detector hears it, under the same bounds; nothing is sent, kept or started,
and while wake listening is on it hears nothing of the test (it starts fresh
afterwards). During the test the brain sends `wake.test.level
{db, open}` at most five times a second for a meter, and at the end (the
name heard, 10 s of audio, or 15 s after the start) one `wake.test.result
{heard, hint, message, hint_text, level_db}`: `message` is the line to show
("Heard you." or "Did not hear the name.") and `hint_text` the one hint
under it (too quiet; close but under the threshold, try the higher
sensitivity; nothing close; no audio). The client closes the microphone on
the result or on `wake.test.state {on: false}`, and then sends
`wake.test.stop`; to end the test early it sends `wake.test.stop` too (no
result follows). Until that stop, and at most 2 s after the result, chunks
still on their way are dropped, never kept for push to talk. The test is refused while Live is on
or a request after the name is being said.

While wake listening is on, the brain's log gets at most one line every 5 s,
and only after the detector's level gate was open: the loudest input level
in dBFS, the room's floor, the level that opens the gate, how long it was
open, and for each model whether nothing came close to the name, something
did, or the name was heard. After each
`wake.start` the first such line comes after 5 s of audio even with the gate
shut, and a pause of 3 s or more in the stream is noted when audio comes
again, so the log shows whether audio arrives at all. Never audio, words or
partial transcripts.

A client acts on `wake.detected` and `wake.ended` only while it listens
itself: after the owner proof, after its own `wake.start` on this connection
and before its `wake.stop`, for the name it sent, not while its stream is
muted for its own voice, one `wake.ended` per detection, and detections no
closer than a second apart and at most ten a minute. Follows have their
own limit of sixty a minute, with no minimum gap. Others are dropped.
Neither event clears the person's stop; a request that passed the rule above
does (the client resumes before it reports sound, or on the real yes).
