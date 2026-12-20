# Heffy end-to-end check (Windows Sandbox and GitHub Actions)

This folder holds the files for task `026-B6-ci-e2e` (port of the
`026-B6-sandbox-e2e` check, owner bug 7): install Heffy from the MSI on a clean
Windows machine, type "open Notepad and write hello" into the panel, and check
that Notepad really opens with the text and that no question, confirmation or
extra click gets in the way. Then toggle "Let the model see Heffy" on and off
and look at the panel in both states.

The same script runs in GitHub Actions on `windows-latest` (workflow
`.github/workflows/e2e-windows.yml`) and by hand in Windows Sandbox.

## Files

- `heffy-e2e.wsb` - the sandbox configuration. It maps
  `E:\ft-build\026-B6-ci-e2e\sbx` to `C:\sbx` read-write and runs
  `C:\sbx\run-e2e.ps1 -Root C:\sbx` at logon. Networking is off (the fake model
  server is on 127.0.0.1 inside the sandbox) and vGPU is off.
- `run-e2e.ps1` - the script that runs inside the sandbox or on the CI runner.
  `-Root <folder>` (default `C:\sbx`) is the staged folder with the MSI,
  `fake_anthropic.py` and `run-e2e.ps1`; the script writes `logs\`, `shots\`,
  `result.json` and the voice WAV there. It installs the MSI silently, starts
  the fake model server, writes Heffy's own settings (a custom
  OpenAI-compatible provider at `http://127.0.0.1:8787/v1`, its DPAPI-protected
  safety copy and the fake key in Windows Credential Manager), starts Heffy,
  switches the keyboard layout to English, types the request, counts every
  dialog/question window, reads Notepad through UI Automation, takes
  screenshots and writes `result.json`. The final line of `logs\run-e2e.log` is
  `E2E: PASS` or `E2E: FAIL <step> <reason>`, and the exit code is 0 only on
  PASS. `-DryRun` prints the plan only.
- `fake_anthropic.py` - the fake model server. It uses only the Python standard
  library, so the sandbox runs it with Heffy's bundled `python.exe`. It answers
  the Anthropic Messages API (`POST /v1/messages`, streaming SSE in the Haiku
  shape) and the OpenAI-compatible Chat Completions API
  (`POST /v1/chat/completions`) on the same port. For the task it replays three
  turns: `open "Notepad"`, `type "hello"`, `done "I opened Notepad and typed
  hello."`. The turn is read from the planner request context (`Turn N of M.`,
  which the brain sends on every call); a request without that line falls back
  to the number of assistant messages it carries.

## Why the custom provider

The installed app lets a person point a model at their own server only through
"Your own server" in Settings: an `openai-compatible` provider with a base URL
and a key kept under that URL in Credential Manager. The Anthropic provider has
no address setting in the app and the app-started brain drops
`HEFFY_ANTHROPIC_BASE_URL`, so an Anthropic endpoint cannot be redirected to
127.0.0.1 through the app's settings. The fake server therefore speaks both
protocols: the run uses the provider path the app supports today, and the same
server already answers Anthropic requests if the app gains an Anthropic address
setting later.

The settings are written exactly where the app's own settings page writes them:
`%APPDATA%\Heffy\settings.json`, the `dev.heffy.app/SETTINGS_SAFETY` DPAPI blob
(entropy `heffy settings safety v1`) and `dev.heffy.app/CUSTOM_..._API_KEY` in
Credential Manager. Both files carry the current schema fields
(`companion = "paper-plane"`, `crash_reports = false`, `schema_version = 3`),
so the first start asks nothing and runs no migration.

## How to run

### In GitHub Actions (automatic)

`.github/workflows/e2e-windows.yml` runs on `windows-latest` for ready pull
requests into `main` or `arcticloud/026-integration` that change `sandbox/**`,
`clients/**`, `src/**` or the workflow file itself, and on manual
`workflow_dispatch`. It builds the MSI with the same steps as the `msi` job in
`ci.yml`, copies the MSI and the sandbox files into `$env:RUNNER_TEMP\sbx`,
runs `run-e2e.ps1 -Root $env:RUNNER_TEMP\sbx`, then always uploads `shots\`,
`logs\` and `result.json` as the `e2e-windows` artifact (kept 7 days). The job
fails unless the last line of `logs\run-e2e.log` is `E2E: PASS`.

The `windows-latest` runner shell is elevated with UAC off, so `explorer.exe`
is elevated too, and Heffy refuses administrator rights by design: it shows
"Heffy is running as administrator. ... The desktop itself runs with
administrator rights." and exits without opening the panel. A restricted copy
of the runner token still reports `TokenElevation = 1` (both the Safer
`runas /trustlevel:0x20000` token and `CreateRestrictedToken` without
`LUA_TOKEN`), a `LUA_TOKEN` copy reports 0 but its child processes fail to
initialise, and a freshly created temporary standard user has no per-user
Graphics Capture service (`GraphicsCaptureSession::IsSupported` fails with
0x80070424), so the app cannot use the real screen capture backends there.

The check therefore does not pass on that runner: it stops at the `launch`
step, writes a screenshot and the step log, and its last line names the
administrator refusal. The step log also records each launched `heffy.exe`
process id with its token elevation. To run the check end to end, use a
non-elevated desktop session (a normal user account), Windows Sandbox, or a
runner whose interactive user is not an administrator and whose desktop does
not run elevated.

### In Windows Sandbox (by hand)

1. Stage the folder `E:\ft-build\026-B6-ci-e2e\sbx` with the MSI built into
   `E:\ft-build\026-B6-ci-e2e\msi`, plus `run-e2e.ps1` and
   `fake_anthropic.py` from this folder.
2. Double-click `sandbox\heffy-e2e.wsb` on the PC.
3. The sandbox opens, runs the script, and writes into `sbx\`:
   - `result.json` - pass checks, the count of questions/dialogs and clicks,
     the Notepad text, and the fake server request log;
   - `shots\*.png` - the screen after each step, including the panel with
     "Let the model see Heffy" on and off;
   - `logs\` - `run-e2e.log` (last line `E2E: PASS` or
     `E2E: FAIL <step> <reason>`), `msi-install.log` and the fake server logs.

### Without a sandbox

```powershell
pwsh -NoProfile -File sandbox\run-e2e.ps1 -DryRun
pwsh -NoProfile -File sandbox\run-e2e.ps1 -DryRun -Root C:\some\folder
python -m pytest tests\test_sandbox_scripts.py --noconftest -q
```

## Voice file

The task asks for the same request "by voice file if the app supports
`--voice-file`". The desktop app has no `--voice-file` option (only the brain
CLI has one), so the script checks the installed `heffy.exe` for that option,
writes a spoken WAV with Windows `System.Speech` for later use, runs it only if
the option is there, and records the reason in `result.json`.

## Pass criteria

`result.json` sets `pass` to true only when all of these hold:

- Notepad is open and its text contains `hello`;
- zero new dialogs/questions/confirmations appeared after Heffy started
  (top-level windows and Heffy's in-panel confirmation cards); windows already
  open on the clean VM before the launch are listed as `preexisting_dialogs`
  in `result.json` and not counted;
- zero clicks were needed for the typed request;
- the panel renders in both "Let the model see Heffy" states (the screenshots
  are not a blank or single-colour rectangle).

Only then does the script write `E2E: PASS` as the last line of
`logs\run-e2e.log` and exit 0.
