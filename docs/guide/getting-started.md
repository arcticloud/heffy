# Getting started

Say “Heffy, open Notepad.” After setup, Heffy opens it without a click or a follow-up question.

## What you need

Use Windows 10 or 11 on a 64-bit PC. The installer includes Python. Windows asks for administrator permission to install Heffy in `C:\Program Files\Heffy`. You also need a microphone if you want to speak.

## Install Heffy

Run this in PowerShell. The [install script](../../scripts/install.ps1) downloads the latest MSI and checks its SHA-256 hash before starting Windows Installer.

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

To install manually, download `Heffy-windows-x64.msi` and `SHA256SUMS` from the same [release](https://github.com/arcticloud/heffy/releases). Put them in one folder and [verify the hash in PowerShell](../../README.md#how-do-i-install-it) before opening the MSI.

The MSI is currently unsigned. If the hash matches and SmartScreen warns about an unknown publisher, use **More info**, then **Run anyway**. The installer lets you choose whether to start Heffy with Windows and add shortcuts.

Heffy downloads updates automatically and verifies them against a signed manifest. A ready update installs when you quit Heffy or choose "Restart". Windows may ask for permission.

## First start

Open Heffy from the Start menu and follow setup.

1. Choose a model. You can use your ChatGPT plan through Codex, a provider API key, a model in Ollama or LM Studio, or "Keep it on this PC". The last option downloads a vision model and a speech model for offline use.
2. Review who receives your screen, voice and requests. "Whole screen" is the default. For one app, choose "Private mode: one app" and select it under "App to share". Press "I understand" to accept.
3. Choose "Do it for me" to use Drive, which acts with your mouse and keyboard across the screen by default. Continuing with the default also gives Drive its one-time OK. "Only show me" previews steps and still opens apps, folders and links you ask for directly.
4. Press "Try your voice" to test your microphone. Use "Start listening" to set up the name detector, then choose "Continue". You can also choose "Skip voice for now". Pick a companion and press "Finish".

## Use the wake word

Say the name once, then keep talking. Try “Heffy, open Edge,” then “new tab,” then “open Pinterest.” Heffy starts each request as it hears it and keeps the microphone open between requests.

After about 30 seconds of silence, the panel shows that the conversation has ended. Heffy goes back to listening for its name. Change the timeout in Settings → "Voice" → "Keep listening after the last phrase".

The name detector runs on this PC. Once it hears the name, speech goes to the speech-to-text service you chose. The panel shows when Heffy is listening. The tray icon shows a red dot while the wake microphone is open.

## Make your first request

You can also hold `Ctrl+Space` once for a request with several steps. Heffy can start opening an app while you speak. Release the keys to finish recording. If your Chinese, Japanese or Korean input method uses that shortcut when you first run Heffy, it picks `Ctrl+Shift+Space`. Change it under "System" in Settings.

To type, press `Alt+Shift+Space` or open the panel from the tray. Press `Esc` twice quickly or choose "Stop" to stop a task. See [what Heffy can do](what-heffy-can-do.md) for requests to try and [Safety and privacy](safety.md) for the actions that ask first.

The companion rests in the bottom right corner, flies out to act and then returns. Choose a paper plane, arrow or crane, a cat or dog paw, a gecko, a hedgehog, a robot glove or a robot pincer. Choose "No companion" to hide it. In Settings → "Companion", you can tell it to follow your cursor.

## Where Heffy keeps things

Settings live in `%APPDATA%\Heffy`. History, memory and logs live in `%LOCALAPPDATA%\Heffy`. The part that runs tasks keeps its data and downloaded models in `%USERPROFILE%\.heffy`. API keys live in Windows Credential Manager.

For help, see [Troubleshooting](troubleshooting.md) and [Questions and answers](faq.md).
