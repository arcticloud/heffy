# Heffy, the desktop app for Windows

Heffy (`heffy.exe`, [heffy.dev](https://heffy.dev)) is the Windows desktop
app: a tray icon, a panel to type a request and see the
task, hold-to-talk voice, the companion overlay on every monitor, and
Settings, History and Onboarding windows. It starts its own brain (the
bundled Python in an install, `heffy` from PATH in a dev checkout) and
talks to it over the loopback WebSocket, the same way the macOS app does.
WebView2 keeps its data in `%LOCALAPPDATA%\Heffy\WebView2`. The command-line
client (`clients/windows`, installed as `heffy-cli`) stays for scripts and tests;
the app uses its backends (capture, UI Automation, input, the brain process
helpers) as a library.

This is a preview. The MSI built by `clients/windows/packaging/build-msi.ps1`
(`Heffy-<version>-x64.msi`) installs it in `Program Files\Heffy\bin\` with a
Start menu entry, **Heffy**. Heffy is its own product with its own upgrade
code, so its MSI never upgrades or removes another product's MSI. The Cargo
package keeps the name `heffy-app` (`cargo -p heffy-app`); only the
binary is called `heffy`.

Commands that need no model. Short requests like "scroll down", "next tab",
"open Downloads", "screenshot" or "what can I say" run on this PC without
the AI model, in English, Russian, Spanish, Portuguese, German, French,
Chinese, Japanese, Korean, Arabic and Hindi (the phrase tables are in
`src/heffy/instant_phrases`). The whole request has to be the command, so
"open the settings and turn on dark mode" still goes to the model. History
marks these tasks "On this PC", and the answer card says "From Heffy" when
Heffy wrote the answer itself. "Screenshot" puts the frame Heffy sees on the
clipboard (password fields are already blacked out in it), as a bitmap and
as PNG. The picture stays on this PC: it is kept out of the clipboard history
(Win+V) and the cloud clipboard. "Label Look here" draws a note at the pointer
when Settings > Let Heffy draw on my screen is on.

Routines. Type "save last 2 as search" in the panel (in Russian, "сохрани
последние 2 как поиск") and Heffy saves the last two commands it ran without
a model under that name; "delete routine search" removes it. With "with a
blank" at the end, the one "type" command among them takes the words you
say later: "run search with ferry tickets". The words count as the blank only
after "with" or a colon, so "run search hotels in Paris and book one" goes to
the model. Only what you type in the panel changes the list, and only commands
you typed or said with the talk key in this panel become its steps; a request
heard after the wake word, an MCP client or a Live model adds nothing. A
command that typed into a password field, or into a field Heffy could not
read, is never saved. Only your own request runs a routine: when an MCP
client, a Live model or a History replay asks for one, the AI model gets the
request instead. The list is a DPAPI blob of this
Windows user (`routines.json`, next to memory). It goes to the brain with
`local_routines.set` after every connect and every change, and the brain
runs each step through the safety gate and the mode like a typed command.

## What each module does

| Module | What it does |
|---|---|
| `contracts.rs` | The types the modules share: `Settings`, `AppView`, `UiAction`, `OverlayCmd`, `MicSource`, `Shortcut`. Each module only meets the others through these, so each builds and tests on its own. |
| `controller/` | The state machine, a port of the macOS `AppState`. `state.rs` turns user actions, brain and session events into `AppView` snapshots and `Effect`s for the windows; `ports.rs` holds the seams (brain, sessions, mic, speech, keys, clipboard) so it runs with fakes in tests; `brain.rs` is the brain worker; `session.rs` runs the shared core driver with the Windows backends; `book.rs` keeps task history and the planner memory; `connect.rs` runs the brain's `heffy connect` for the model step (a typed key goes only to that helper's environment) and `model_step.rs` acts on its answers: a key is saved in Credential Manager only after the provider accepted it, then Heffy switches to the checked model, and `view.connect.needed` says why no model can run; `headless.rs` is `--headless-test`; `platform.rs` has the pointer, clipboard, DPI, console and single-instance helpers (the `Local\HeffyApp` mutex; a second start of the same `heffy.exe`, by full path, opens the first one's panel). |
| `brainhost.rs` | Finds, starts and keeps the brain: `<install>\brain\python\python.exe -I -B -u -X utf8 -m heffy.cli serve ...` next to `bin\`, or `brain\` beside the exe, or `HEFFY_BRAIN_CMD` (only with `HEFFY_DEV=1`), or `heffy.exe` on an absolute PATH entry. No console window, a kill-on-close job object, and an allow-listed environment (`env_clear()`, then only the folder and machine variables in `PASSED_ENVS`; `SystemRoot`, `windir`, `SystemDrive` and `ComSpec` from Windows itself; `PATH` with the system folders first and only local absolute entries after them): no inherited key, token, secret, proxy, certificate or Python option, then the app's keys and a fresh owner token. The `speech-model` helper gets the same list without keys or token. The bundled brain runs only from folders nobody else can change. Output goes to `%LOCALAPPDATA%\Heffy\logs\brain.log` with key values redacted. |
| `owner.rs` | The owner token handshake: the app proves to the brain that it started it, and the brain proves the same back, so a program that took the port gets no session and no keys. |
| `keys.rs` | Provider API keys in Windows Credential Manager (`dev.heffy.app/<ENV_NAME>`; the key of a custom OpenAI-compatible server under `CUSTOM_<hash of its address>_API_KEY`, so a key never goes to an address it was not checked with; this user on this computer; `HEFFY_KEYCHAIN_SERVICE` overrides the service for tests, in debug builds only), and the protected copy of the safety settings (`dev.heffy.app/SETTINGS_SAFETY`, a DPAPI blob, see `seal.rs`). Values only ever reach the brain's environment. |
| `settings.rs`, `history.rs`, `seal.rs` | `%APPDATA%\Heffy\settings.json`; the safety settings (the wake word among them) also have a protected copy in Credential Manager, which wins at start over an edit made outside the app, with a notice; without a readable copy Heffy starts on the safer values and asks. `%LOCALAPPDATA%\Heffy\history.json` and `memory.json` (30 days; typed text only as its length). Written atomically; a file that does not parse is kept aside as `.bad`. |
| `autostart.rs` | "Open Heffy when I sign in": a value named `Heffy` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. The installer never sets it and removes it on uninstall. |
| `hotkeys.rs` | The talk key (a low-level keyboard hook that sees press and release, default Ctrl+Space, or Ctrl+Shift+Space on first run when a Chinese, Japanese or Korean input method owns Ctrl+Space) and the open-panel key (`RegisterHotKey`, default Alt+Shift+Space). |
| `audio/` | WASAPI microphone capture as 24 kHz mono PCM16 in 40 ms chunks with a level meter, device changes and stall detection; playback of the brain's voice; Windows voices for spoken replies; `--mic-test`. |
| `overlay/` | The companion on screen: one click-through, top-most window per monitor, left out of screen capture, drawn with Direct2D and DirectComposition. The companion you picked, the status pill, mic rings, bubbles, drawings and the question pill. The question pill uses the text size and font from Settings > Appearance and shows the whole question on one line with No and Yes, or none of it and "Open the panel": `layout.rs` measures it with DirectWrite at the monitor's DPI. The three extra faces (`fonts/`, see its README) are compiled in and loaded from memory by `fonts.rs` and `render.rs`. |
| `ui/` | The tray icon, the panel and the Settings, History and Onboarding windows, each a WebView2 page from `ui/` (`index.html`, `style.css`, `app.js`, inlined at build time under a strict CSP). The panel's question card shows, under the question, the whole text a question clipped (`confirm.request.detail`: a long typed text, an address, the line a terminal runs), as text, every hidden character escaped. `icon.rs` draws the Heffy mark (the paper plane of `companions/mark.json`) at the exact pixel size Windows asks for. |
| `companion/` | The companions you pick from (a paper plane, a paper arrow, or none): `companions/*.json`, embedded at build time (nothing is read from disk at run time), parsed and checked by `mod.rs`, drawn on screen by `overlay/render.rs` and as the tray and exe icon by `raster.rs`. The Settings and Onboarding pages get the same files inlined, so the picker shows exactly what the overlay draws. |
| `build.rs` | Writes `heffy.ico` from the same drawing code (`companion/raster.rs`) and a version resource, compiles them with the Windows SDK's `rc.exe` and links them into the exe. Without `rc.exe` the exe builds without an icon and Cargo prints a warning; `HEFFY_REQUIRE_ICON=1` (the MSI build) makes that an error. |

## Threads

- The UI thread runs the shell's message loop and owns the controller. Every
  tick it drains user actions (panel, tray, hotkeys, the overlay's
  confirmation pill, a second launch), worker messages and session events,
  then applies the controller's effects to the windows and the overlay.
- The brain worker owns `BrainHost`, because starting a brain can block for
  up to 60 s.
- The session thread runs the core driver; the capture, UI Automation and
  input backends are created on it, and it reconnects by itself.
- Audio threads capture the microphone and play voice. Chunks go straight to
  the session's sender, levels and events to the UI thread.
- The overlay thread owns the overlay windows and draws them.
- The talk-key hook runs on a thread of its own and only steps a small state
  machine and sends to a channel.
- The instance thread listens for a second launch and opens the panel.

## Build, run, test

From the repo root, with Cargo's output in a short folder (deep checkouts
hit the 260-character path limit when linking):

```powershell
$env:CARGO_TARGET_DIR = "C:\ft"
cargo build --locked --manifest-path clients/Cargo.toml -p heffy-app
cargo test --locked --manifest-path clients/Cargo.toml -p heffy-app
C:\ft\debug\heffy.exe
```

In a dev checkout the app starts `heffy serve` from PATH, so install the
brain into the active environment first (`pip install -e ".[local-stt]"`), or
set `HEFFY_DEV=1` and point `HEFFY_BRAIN_CMD` at a Python or a `heffy`
program (without `HEFFY_DEV=1` it is ignored with a warning). Options:
`--brain ws://127.0.0.1:PORT/v1/session` uses another port and `--no-brain`
never starts one (debug builds only: a release build refuses both, since a
shortcut or the sign-in entry could carry them past the sealed settings),
and `--fake` runs sessions on fake backends (nothing captured or touched).

For one part at a time, without the brain (debug builds only; a release
build refuses these, so nothing on a person's PC can start them):

- `--ui-demo`: the panel with a canned view that changes every 2 s, logging
  every action to the console it was started from. `HEFFY_UI_DEMO_OPEN`
  (`panel`, `settings`, `settings:keys`, `history`, `onboarding:voice`, ...),
  `HEFFY_UI_DEMO_PHASE` (0 to 5) and `HEFFY_UI_DEMO_SECONDS` choose
  what it shows and for how long.
- `--overlay-demo [--visible-to-capture] [--fast]`: about 30 s through every
  overlay state on every monitor. Esc twice ends it early.
- `--mic-test`: 3 s from the default microphone, then the chunk count and
  level.
- `--companion-sheet DIR [ASSET.json ...]`: every companion state, motion
  strips and overlay scenes as PNG files, drawn by the overlay's own renderer
  with no window (`companions/README.md`). `--companion-sheet DIR --pills`
  draws the question pill instead: every text size and font, the pill with a
  short question and the one that hands a long one to the panel, light and
  dark, at 100, 125, 150 and 200 %, and whole 1366 x 768 desktops.
- `--headless-test --script FILE [--out FILE] [--brain URL] [--no-brain]
  [--fake] [--timeout SECS]`: the controller with the real brain host and
  sessions but no windows, driven by a JSON script of steps (settings,
  actions, keys from the environment, audio to feed, waits). Every view,
  overlay command and session event is one JSON line on stdout and in
  `--out`. It exits 0 when every step passed. The step format is at the top
  of `src/controller/headless.rs`. Settings, History, logs and keys are its
  own, in memory and in a new folder under `%TEMP%`, as in `--self-test`: it
  never touches the person's. It is in debug builds only. `scripts\wake-e2e.ps1`
  runs the wake word this way from a debug build, offline: Windows says
  "Heffy, scroll down." into a WAV, the app feeds it through the microphone
  path, and it passes when the brain heard the name and the request became a
  task.

`--self-test [--out FILE] [--timeout SECS]` is in every build and is what
the MSI's install check runs: fixed steps (the bundled brain with a scripted
model, connect, stay up), the fake screen and input, keys in memory, and
settings, History and logs in a new folder of its own under `%TEMP%` (the
first trace line names it). It never touches the person's settings, data or
Credential Manager, so no command line can change what the app does at its
next start. `HEFFY_DEVTOOLS=1` and `HEFFY_UI_DEBUG` also count in
debug builds only.

Wake word (Settings > Voice > Wake word). A new install starts with it on in
the protected settings, but nothing downloads or listens until the person
leaves the onboarding's voice step with its box checked (`wake_setup`) or
finishes onboarding; unchecking the box turns it off first. An existing
install keeps its own choice. When the brain is
connected, is the app's own verified brain, says `wake: true` in
`session.created` and the name detector's
models (61 MB, `heffy wake-model install`, checked by SHA-256 before each
brain run uses them) are on this PC, the app sends `wake.start` and opens the
microphone only when the brain answers `wake.state {on: true}` for that name
(no answer in two minutes, an error or a lost brain close it). After a reconnect,
or a new name or sensitivity, it closes and waits for that answer again; a
name the brain refused is not asked for again until it changes or you retry.
The stream goes only to the connection that answered: it is never kept for
push to talk or sent again after a reconnect. While it is open the
tray icon has a red dot, the tray tip and the panel say so, and the idle
companion shows a faint ring. The talk key, Live, a locked Windows session or
secure desktop, and Heffy's own speech (from the moment a line is queued
until it has played out) close or mute it.

What stays on this PC: until the name is heard, the stream goes only to the
brain's local detector; nothing is transcribed, sent or written, and at most
1.5 s is kept in memory. What leaves it: what is said after the name (up to
15 s, until a pause) goes to the speech-to-text provider in Settings
(OpenAI by default, over the internet), or stays on this PC with a local
speech model; Settings > Voice names which, and offers the local model when
one is installed. Nothing is sent when nothing is said after the name, and
the brain then ignores the name for 5 s (longer when it repeats). The app
says whether this computer was playing sound meanwhile (`wake.sound`, from
the output devices' peak meters, not counting Heffy's own voice): only a
silent room starts the request hands-free; otherwise the panel and the pill
ask "Heard: ..." and only a real click on Yes starts it. The app reports the sound only for a request it heard with the microphone open and unmuted and the person at the desk, and a screenshot is taken just before that report; without one (frames held), the app's "silent" goes as "unknown" so the brain asks. A Yes while no screenshot has gone out since the request ended goes as No, reported or not, each with the reason. No client approves "Heard: ..." by itself, and a long request shows its start and end, with the whole text in the panel. The brain plans it only on a screenshot from after the request ended. Such a task never
takes an instant command, always asks before risky steps and asks before
opening a web address whose site its words did not spell out. "Heffy, stop"
always stops and the panel says a spoken stop was heard (and how often in
the last 10 minutes). Turning it on, renaming it, raising its sensitivity or
turning its chime off waits until the agent stops, and all four are in the
protected copy of the safety settings. To switch it off, turn off **Listen
for the name**; turning it off and on also retries after the microphone
failed.

The unit tests cover the state machine with fakes, the brain host with a
stand-in brain (`HEFFY_PYTHON` names a Python to run it), the hotkey state
machine, the overlay layout and the page bridge. `HEFFY_BRAIN_E2E=1` with
`OPENROUTER_API_KEY` set also runs the real brain from the dev venv and checks
the owner handshake.
