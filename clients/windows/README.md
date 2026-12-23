# Heffy's command-line client for Windows

The Windows client: the shared Rust core (`../core`) plus real Windows
backends. One binary talks to the brain over the loopback WebSocket like the
app does. The installer puts it on PATH as `heffy-cli`; a source build makes
the same program as `heffy-windows.exe` (the Cargo name changes with the
code rename).

```
heffy-cli [--brain ws://127.0.0.1:8765/v1/session] [--text "..."]
          [--mode dry-run|background|guide] [--private APP] [--seconds N]
heffy-cli --fake ...      # fake backends, any OS: nothing captured or touched
```

Dry-run is the default for `heffy-cli` (the desktop app's setup recommends Background after the user's OK). Full screen is the default capture scope; `--private
APP` (the executable name, e.g. `notepad`) binds the session to the topmost
running instance of that app (pid plus process creation time). Background
mode needs `--private APP`: it only acts on the bound app, and a full-screen
session binds none. The client prints what it shares before the first
frame, and Windows draws its yellow capture border around it while the run
lasts. `--private WindowsTerminal` is refused: its tabs can hold other
programs, so the agent could see or type into the wrong one. Start a shell in
a console window of its own (`conhost.exe powershell`) and name the shell.
Esc twice stops everything.

Command results and replies go to stdout. The exit status is 0 when the task
is done, when you stopped it with Esc twice, or when there was no `--text`
(a connection check); 1 when the brain stopped the task, `--seconds` ran out
first or the run failed (no brain, for one), with the reason on stderr; 2 for bad arguments, including a blank
`--text`. The Linux client (`heffy-linux`) shares this runner.

Three more commands are for coding agents (`src/agent.rs`, walkthrough in
`skills/heffy/SKILL.md`):

```
heffy-cli mcp [--http 127.0.0.1:8766]        # Heffy's MCP server, on stdio by default
heffy-cli mcp --print-config [--client claude|codex|cursor|opencode]
heffy-cli doctor [--json] [--port N]         # is the running app's brain ready
```

`mcp` and `doctor` run the installed brain's own commands with its Python
(`brain\python\python.exe -I -B -m heffy.cli ...`), after the same checks
the client makes before it starts that brain. A copy of the program without
the brain next to it says so and exits 1. `--print-config` only prints the
entry, with this program's absolute path, and starts nothing. `doctor` exits
0 when Heffy is ready and 1 when it is not; `--json` prints schema 1, which
SKILL.md documents.

If every build script fails on Windows with `LNK1104: cannot open file
...build_script_build-*.exe`, the checkout path is too long: files under
`clients\target` add about 130 characters, and the linker cannot open paths
over 260. Clone to a shorter path, or point Cargo at a short folder for the
session:

```powershell
$env:CARGO_TARGET_DIR = "C:\ft"
```

## What each part does

| Part | Windows API | Decisions (tested on any OS) |
|---|---|---|
| Process identity, window list | `OpenProcess` + `GetProcessTimes` (exited processes refused), `EnumWindows`, `IsWindowVisible`, `IsIconic`, `DWMWA_CLOAKED`, `DWMWA_EXTENDED_FRAME_BOUNDS`; Heffy's own overlay windows (class `HeffyOverlay`, `OVERLAY_CLASS`, drawn by this process; the class in another process is an ordinary window) are never listed | `winlist.rs` |
| Capture, full screen | Windows.Graphics.Capture item for the monitor under the pointer (`GetCursorPos`, read every frame; a gap between monitors counts as the nearest), D3D11 staging readback, WIC JPEG; one monitor session open at a time, so the yellow border follows the pointer; frame metadata names that monitor | `frame.rs` (crop, downscale to 1920 wide), `winlist.rs` (`display_at`) |
| Capture, Private mode | one capture item per top-level window of the target, composited on black; no window or a failed window capture means no frame; `Frame.owner` is the target | `frame.rs` (composite), `winlist.rs` (paint order) |
| Accessibility | `IUIAutomation`, `ElementFromHandleBuildCache` on the target's windows, one cache request (control view, subtree). The session waits for this read, so a window has 1.5 s to answer, and one that did not is left alone for 2 s, then for twice as long each time, up to 30 s; an app's windows get 3 s together, the topmost first. An app's window around a web view (WebView2: WhatsApp, Teams) is walked without entering the page, and the page is asked directly: through the app's own process WhatsApp took 19 s and then failed. The focused element (`ax_focus`) and, for `ax.query` with `at` (capability `ax.at`), the control under a point (`ElementFromPoint` on the 0.3 s client) are reported the same way: role, name or else the nearest named ancestor (then `named_by: "ancestor"`), the dialog's title and text and the program's file name, never a value; text or an icon inside a button, link or menu item counts as that control; nothing for one of Heffy's own windows or, in Private mode, another process than the target | `uia.rs` (`to_ax`, `focus_report`, rect mapping, re-locating an element), `win/ax.rs` (`focused`, `at`) |
| Secure fields | `IsPassword` cached; the value is never in the cache request and is read afterwards for plain fields only, never for a password field or under one; a password field is never acted on by element | `uia.rs` (`reads_value`, `plan_act`) |
| Password fields in frames | before JPEG, every window the frame shows that is not scanned where it is now is scanned first (the frame waits up to 4 s for the foreground window and 0.5 s for the others; the scan starts while the person still speaks, `Capture::prepare`); the focused element is read before and after the pixels: a password field is painted black (2 px padding); `IsPassword` unreadable or not supported counts as a password field unless the control never takes text; a focused element that may be one is blacked out by its bounds, and holds the frame only when they are unusable; each window has its own scan (front 1 s, others 5 s, longer for a window that is slow to scan: up to 15 s and 30 s; three scan threads, one of them only for the foreground window; UIA timeouts 1 s on them and 300 ms for the focus; the WebView2 pages inside an app's window are asked directly, not through the app), and a window whose scan failed or is not in yet is blacked out where it shows; an unreadable window list holds the frame | `secure.rs` (`verdict`, `black_out`), `win/secure.rs` |
| Heffy's own windows | in drive, any capture mode: a point whose top-level window (`GA_ROOT`) is Heffy's or its brain's, or a key while one is in front, refuses the batch (`off_target_window: Heffy's own window`); `open` never starts or brings them forward; `ax_focus` never reports them | `keys.rs` (`require_not_own`), `winlist.rs` (`is_own_image`), `win/probe.rs` (`is_own_window`) |
| Act, background | `InvokePattern`, `TogglePattern`, `SelectionItemPattern`, `ExpandCollapsePattern`, `ValuePattern.SetValue`, `SetFocus`; raw lines as messages posted to the target's own windows (`WindowFromPoint` checked against the target, looking through Heffy's overlay windows, the confirmation pill included, to the window below in z-order and its deepest child; keys go to the target thread's focus window, or, when Windows reports none because the app is in the background, its caret window, active window, then topmost window). The pointer never moves. Shortcuts with modifiers need drive mode. | `uia.rs` (`plan_act`), `background.rs`, `winlist.rs` (`first_window`) |
| Act, drive | `SendInput`, every record tagged `EVENT_TAG` in `dwExtraInfo`; typed text goes one character per call with a 15 ms pause at every length (one burst lost and repeated characters in Windows 11 Notepad, and squeezing long lines down to 6 ms still corrupted 2,000-character runs, public #939); the brain refuses a Drive `type` line over 1,000 characters (about 15 s) and tells the model to split it; before each character after the first, a user key or button press, a scroll, lost hooks, a held modifier or another window in front stops the line and lets go of held keys; refused while the user holds left or right Shift, Ctrl, Alt or Win (keys the agent holds itself are left out); in Private mode every point and press must be on the target's window (seen through a click-through Heffy overlay, never through one that takes clicks, which a real click would hit) and keys go out only while it is in front; punctuation through `VkKeyScanExW` on the foreground layout; in Private mode no Win key, no key or click under a held Win, and no Alt+Tab, Alt+Esc, Ctrl+Esc or Ctrl+Shift+Esc, judged by the key a character becomes on that layout, and no control character as a key name | `keys.rs` (`drive`, `pace_typing`, `modifier_guard`, `require_on_target`, `require_no_system_keys`), `winlist.rs` (`hit_top_level`) |
| Held keys and buttons | what the agent holds (`hold control`, `hold mouse`) is tracked and let go of on Esc twice, takeover, `release all`, a `SendInput` that Windows cuts short (including a character left half typed) and exit; `computer.input.nack` lists what was released | core `plan::Held`, `Input::release_all`; `keys.rs` |
| Esc twice, takeover | `WH_KEYBOARD_LL` and `WH_MOUSE_LL` on their own thread, never swallowing input; the session polls them between brain messages and before every command; if the hook loop fails (`GetMessageW` returns -1) the session stops as if Esc was pressed twice | `hooks.rs`, core `safety.rs`, `session.rs` (`poll_user`) |

Esc twice stops the session in every mode. Takeover (user input interrupting
the agent) applies while commands run or the agent holds a key or button,
and not in background or guide mode, as in the macOS app: the rest of the
batch never runs and held keys are let go.

Esc twice may not reach Heffy while a window running as administrator
has focus: Windows does not pass input meant for an elevated window to a
non-elevated process's hooks. Click a normal window first, or close the
terminal running `heffy-cli`. The client says so before the first frame.

Drive mode needs a consent UI the headless binary does not have, so
`heffy-cli` refuses `--mode drive` today (TODO in
`clients/core/src/runner.rs`). The drive fixes above are tested with fakes on
any OS, on the Windows runner by `tests/e2e_windows.rs`, and on a real
three-monitor Windows 11 desktop against a real brain and model by
`tests/live_brain.rs` (see Tests).

The session sends `platform: "windows"` in `session.create`, so the brain plans
ctrl shortcuts (`cmd` is the Windows key there), the safety gate confirms
Shift+Delete and checks other combos for risk, and typed text goes through
the Windows shell deny rules. A line that runs a command (in a terminal, the
Run box, Explorer's address bar, Start search or Task Manager's new task)
asks whatever the confirmations switch says. Key names follow
`protocol/keys.v1.json`: every alias the brain knows names the same key here
(`keys.rs` `ALIASES`), and the brain sends `backspace` and `forwarddelete`
for the two delete keys, never `delete`.

Coordinates: the client is per-monitor DPI aware (v2), so global points are
physical pixels and every display reports scale 1, with its origin (negative
left of or above the primary). Full-screen capture follows the pointer: each
frame shows the monitor the pointer is on and names it, so the brain's
points map back through that monitor's origin. At startup, `--private APP` picks the monitor
showing the largest part of the app's topmost visible window. It stays on
that monitor for the session. If you move the app to another monitor, start
a new session there.

## Tests

For a clean Windows 11 test machine, the smoke path and the `scripts/windows/smoke.ps1` checker, see [the Windows test stand guide](../../docs/testing/windows-stand.md).

```
make test-windows      # every decision above, on any OS
make check-windows     # the real backends type-check for x86_64-pc-windows-msvc, warnings denied
make test-clients      # plus the real brain: tests/brain_platform.rs checks ctrl is planned for this client
```

`tests/e2e_windows.rs` runs on a real Windows desktop only (the
`windows-latest` CI job sets `HEFFY_WINDOWS_E2E=1`): it starts the brain
with a scripted fake model and the fixture app (`src/bin/fixture.rs`: a Name
field, a Password field holding a known secret, a button), binds to the
fixture in Private mode, types into the field and presses the button through
UI Automation, and checks that the fixture saw the press, the secret never
appeared in any tree, every read and frame was the fixture's, a full-screen
frame is a JPEG of the primary display, and the hooks turn the user's Esc
twice into a stop while ignoring the agent's own tagged Esc. It also checks,
on every monitor there is, that full-screen frames follow the pointer; that a
fixture placed on the last monitor (`--at X Y`) is clicked where the frame
shows it in Private background, full-screen drive and Private drive; that
Heffy's overlay windows never put the target off window; drive typing of
Cyrillic, an emoji and layout punctuation, cut short by the user's Esc; and
background typing into a window that is not in front, the pointer unmoved.
Keys only ever go to the test's own window in front. `tests/multi_monitor.rs`
checks the same frame-to-screen mapping on any OS.

`tests/live_brain.rs` runs real tasks against a running brain and model when
`HEFFY_WINDOWS_LIVE_BRAIN` holds its URL (a brain started by hand needs
`HEFFY_DRIVE_ALLOWED=true` for drive), one test per process: drive and
background on the fixture, full-screen drive on another monitor, drive
typing into a fresh Notepad (skipped while a Notepad is open; it leaves no
Notepad state behind), and Esc twice stopping a drive run mid-line.

## Windows CI coverage

The [CI workflow](../../.github/workflows/ci.yml) runs Clippy and the Rust
client tests on a Windows runner, then the desktop end-to-end tests against
the fixture app: capture, UI Automation and the hooks. The separate `msi` job
builds the installer, then installs, checks and removes it.

Try the release on your own setup and report differences, especially for
particular apps, Windows versions and display configurations.

## Packaging

`packaging/build-msi.ps1` builds `Heffy-<version>-x64.msi` (WiX 5 with its
UI and Util extensions, each the exact NuGet package pinned by SHA-256 in the
script, from `packaging/Heffy.wxs`; `heffy.exe` and the client
are linked with Control Flow Guard and as CET shadow-stack compatible): Heffy, the
desktop app, as `heffy.exe` (`../windows-app`, the Start
menu entry) and this client as `bin\heffy-cli.exe` (added to
PATH), the python.org Windows embeddable Python in `brain\python\` (version
and SHA-256 pinned in the script), the brain and its dependencies next to it,
on-device speech included, and `heffy-brain.cmd` to start a brain on
loopback. Only `bin\` goes on PATH, so `bin\heffy-brain.cmd` runs the
brain launcher one folder up: `heffy-brain.cmd` (arguments pass through,
e.g. `--port 8799`) and `heffy-cli` both work by name in a new
terminal (public #1105).

The build needs the Visual Studio C++ build tools (`dumpbin` and the
redistributable folder, found with `vswhere`) and the Windows SDK (`rc.exe`
for the app's icon), as on the `windows-latest` runner, a host Python 3.13
and the .NET SDK for the WiX tool. If the checkout is in a deep folder, pass
`-OutDir C:\some\short\folder`: the deepest brain files (onnxruntime's
byte-code) can otherwise pass Windows' 260-character path limit.

- **Started by hand.** `heffy-cli` run from a terminal, without
  `--fake`, starts the bundled brain itself when nothing listens at `--brain`
  (public #1213: it used to stop at "connection refused"). It finds the brain
  one folder above its own `bin\` (`brain\python\python.exe`), runs it the
  way `heffy-brain.cmd` does on the `--brain` port, waits up to a minute
  for it to listen, prints its notes (a missing model key, for one), and
  stops it when the run ends; the brain also exits when the client's pipe to
  it closes. If the brain exits before it listens, never listens, or dies
  during the run, the error ends with the brain's own output, one `brain:`
  line each. A brain that already listens is used as is. `--fake` never
  starts one, and a client outside an install adds how to start a brain to
  "cannot reach the brain". A brain the desktop app started takes sessions
  from the app only (owner token), so with the app running, start the client
  on another port (`--brain ws://127.0.0.1:8799/v1/session`).

- **What a user sees.** The installer shows the license, its progress and a
  last page that says where Heffy was installed and that it is in the
  Start menu (WiX's UI extension, pinned by hash). It installs only under
  Program Files: the install and bin folders have private ids, which
  msiexec does not take from a command line, and a launch condition refuses
  a per-user install, so the folder keeps Program Files' permissions and only administrators can
  change the files the app and its brain run. The Start menu
  entry "Heffy" (all users) opens `bin\heffy.exe`, which starts its
  own brain from `brain\python\` (see `../windows-app/README.md`). Apps and
  features lists Heffy with the Drop icon (`ARPPRODUCTICON`, the same
  `.ico` the app's `build.rs` compiles into the exe) and links to heffy.dev and
  the project's issues, and removes it. Heffy has its own upgrade code and
  component GUIDs, so its MSI never upgrades or removes another product's MSI. The old Start
  menu prompt loop is gone.
- **A running app.** An install, upgrade or uninstall tries to close
  `heffy.exe` in the installer's session, matching the installed path (Windows PowerShell
  through `WixQuietExec`, before `InstallValidate`). It leaves portable
  copies and other sessions alone. Windows Installer may still ask you
  to close the app. Since `WM_CLOSE` only hides the app, the action ends
  the process. Its brain runs in a kill-on-close job object and ends
  with it. The installer never turns on "Open Heffy when I sign in". That
  is the app's own setting (a value named `Heffy` under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`). A full uninstall
  removes the value for the user who uninstalls (`reg.exe` through
  `WixQuietExec`, impersonated); an upgrade keeps it. Other users of the same
  PC keep a stale value that Windows skips at sign-in.
- **Install check.** The `msi` CI job and the release job run
  `packaging/check-msi.ps1` on the runner after the build. It installs the
  MSI silently and checks the Apps and features entry (name, version,
  publisher, uninstall command, icon), the Start menu entry and its target,
  the installed files, that the installed brain imports and that on-device
  speech loads with the bundled C++ runtime, and, with the PATH a new
  terminal gets, that `heffy-brain.cmd` and `heffy-cli` are found
  by name and the brain starts by name. It then runs the installed app
  (`heffy --self-test`: no windows, keys in memory, its files in a new
  folder under `%TEMP%`) and waits until it has started the bundled brain and connected
  to it with a scripted model. With that app and brain still running and the
  sign-in value set, it uninstalls, and checks that both processes ended,
  that no restart was needed, and that the entry, the Start menu entry, the
  folder, the PATH entry and the sign-in value are gone.

- **Signed Python.** Windows Smart App Control, which runs only signed or
  reputable code, blocked the unsigned `_asyncio.pyd` and `_overlapped.pyd` of
  the earlier standalone CPython, so the brain could not start (public #810).
  python.org's embeddable Python is signed, and the build fails unless every
  `.exe`, `.dll` and `.pyd` in it has a valid signature from an exact,
  expected signer, matched by certificate thumbprint and common name: the
  Python Software Foundation for everything except `vcruntime140.dll` and
  `vcruntime140_1.dll`, which are Microsoft's: their own signature ("Microsoft
  Windows Software Compatibility Publisher"), or the Windows system catalog's
  ("Microsoft Windows"), which Windows can report instead because it ships the
  same DLLs. The SHA-256 pin on the archive fixes the files themselves. A
  failed check lists every file that did not match.
- **Hash-locked dependencies,** as the macOS DMG does: every dependency is an
  exact pin in `pyproject.toml` (with `pywin32`, mcp's Windows-only
  dependency, under a `sys_platform == 'win32'` marker), the `local-stt` extra
  for on-device speech (onnxruntime, onnx-asr, numpy) included, installed from
  `scripts/brain-lock-windows.txt` (`python3 scripts/dmg_brain.py lock`
  regenerates it with `uv pip compile --python-platform x86_64-pc-windows-msvc
  --generate-hashes`) with `--require-hashes --no-deps`, wheels only, from
  PyPI only, with `PIP_CONFIG_FILE` set to the null device and no `PIP_*`
  variable from the build machine. The build fails if the lock and the pins
  differ or if pip installed anything that is not an exact pin. The embeddable
  Python has no pip, so a host Python of the same minor version installs into
  its `Lib\site-packages` through a throwaway build venv, and the brain itself
  is built offline (`--no-build-isolation --no-index`) with the locked
  setuptools.
- **Only what the brain runs,** as the macOS DMG does (`PRUNE_SITE` in
  `scripts/dmg_brain.py`). setuptools is left out after the build: its
  unsigned launchers would ship, and its `distutils-precedence.pth` would run
  at every brain start. Of pywin32 only what mcp imports stays: `pywintypes`,
  `win32api`, `win32con` and `win32job` (with `_win32sysloader` and the
  pywintypes DLL). Pythonwin, COM, ISAPI, the service host, the demos, tests,
  headers and the other extension modules are left out. The build, and the
  install check on the installed copy, import these modules and fail if they
  do not load.
- **The C++ runtime for on-device speech.** ONNX Runtime links the Microsoft
  C++ runtime (`msvcp140.dll`, `msvcp140_1.dll`), which the embeddable Python
  does not ship and many PCs do not have. The build lists, with `dumpbin
  /dependents`, the runtime DLLs each shipped `.pyd` and `.dll` imports and
  finds neither beside itself nor beside `python.exe`, and copies those from
  the build machine's Visual Studio redistributable folder next to
  `python.exe`, where Windows looks first. Each must be validly signed by
  Microsoft with a chain ending at Microsoft Root Certificate Authority 2010
  or 2011 (the leaf certificates change with Visual Studio updates). When
  that runtime is newer than python.org's `vcruntime140.dll`, the matching
  `vcruntime140*.dll` are copied too, so the set is one version.
  `packaging/speech-check.py`, run with the bundled Python by the build and
  by the install check, imports onnxruntime, onnx_asr and numpy, runs a
  one-node ONNX model, and fails unless `msvcp140.dll` and `msvcp140_1.dll`
  were loaded from `python.exe`'s folder.
- **Still unsigned:** the app, the client and the compiled parts of some
  dependency wheels (cffi, cryptography, msgpack, numpy, pillow, protobuf,
  pydantic-core, pywin32, rpds-py, websockets; onnxruntime's are signed by
  Microsoft). The build prints them; Smart App Control judges those by
  reputation.
- **Isolated brain:** `heffy-brain.cmd` runs `python.exe -I -B`, so user
  site-packages, `PYTHONPATH` and `PYTHONUSERBASE` cannot load code into it.
- **No build-machine paths:** the app and the client are built with `--remap-path-prefix`
  for the checkout and the cargo home, pip installs with `--no-compile`,
  `direct_url.json` and the console-script launchers are removed, byte-code is
  compiled once with
  `python -B -m compileall -f -s <stage> -p brain\python --invalidation-mode unchecked-hash`,
  and the build fails if any staged file still names the checkout, the stage
  folder or the cargo home.

It builds a file; it does not sign, upload or publish. The `msi` CI job runs it
on every pull request, with Python 3.13 as the host.

```
pwsh clients/windows/packaging/build-msi.ps1 -HostPython python
```
