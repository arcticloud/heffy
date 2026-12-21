# Heffy end-to-end check in Windows Sandbox

This folder holds the files for task `026-B6-sandbox-e2e` (owner bug 7): install
Heffy from the MSI in a clean Windows Sandbox, type "open Notepad and write
hello" into the panel, and check that Notepad really opens with the text and
that no question, confirmation or extra click gets in the way. Then toggle
"Let the model see Heffy" on and off and look at the panel in both states.

## Files

- `heffy-e2e.wsb` - the sandbox configuration. It maps
  `E:\ft-build\026-B6-sandbox-e2e\sbx` to `C:\sbx` read-write and runs
  `C:\sbx\run-e2e.ps1` at logon. Networking is off (the fake model server is on
  127.0.0.1 inside the sandbox) and vGPU is off.
- `run-e2e.ps1` - the script that runs inside the sandbox. It installs the MSI
  silently, starts the fake model server, writes Heffy's own settings (a custom
  OpenAI-compatible provider at `http://127.0.0.1:8787/v1`, its DPAPI-protected
  safety copy and the fake key in Windows Credential Manager), starts Heffy,
  switches the keyboard layout to English, types the request, counts every
  dialog/question window, reads Notepad through UI Automation, takes
  screenshots and writes `result.json`. `-DryRun` prints the plan only.
- `fake_anthropic.py` - the fake model server. It uses only the Python standard
  library, so the sandbox runs it with Heffy's bundled `python.exe`. It answers
  the Anthropic Messages API (`POST /v1/messages`, streaming SSE in the Haiku
  shape) and the OpenAI-compatible Chat Completions API
  (`POST /v1/chat/completions`) on the same port. For the task it replays three
  turns: `open "Notepad"`, `type "hello"`, `done "I opened Notepad and typed
  hello."`.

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
Credential Manager. With both in place the first start asks nothing.

## How to run

1. Stage the folder `E:\ft-build\026-B6-sandbox-e2e\sbx` with the MSI built into
   `E:\ft-build\026-B6-sandbox-e2e\msi`, plus `run-e2e.ps1` and
   `fake_anthropic.py` from this folder.
2. Double-click `sandbox\heffy-e2e.wsb` on the PC.
3. The sandbox opens, runs the script, and writes into `sbx\`:
   - `result.json` - pass checks, the count of questions/dialogs and clicks,
     the Notepad text, and the fake server request log;
   - `shots\*.png` - the screen after each step, including the panel with
     "Let the model see Heffy" on and off;
   - `logs\` - `run-e2e.log`, `msi-install.log` and the fake server logs.

Without the sandbox:

```powershell
pwsh -NoProfile -File sandbox\run-e2e.ps1 -DryRun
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
- zero dialogs/questions/confirmations appeared (top-level windows and Heffy's
  in-panel confirmation cards);
- zero clicks were needed for the typed request;
- the panel renders in both "Let the model see Heffy" states (the screenshots
  are not a blank or single-colour rectangle).
