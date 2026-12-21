# Getting started

Heffy is a voice and screen helper for Windows. You hold a key, say what you want done, and Heffy works on your screen. It can find a button, click it, type text and scroll a page. It is free and open source under the MIT licence.

This page walks you through installing Heffy, starting it for the first time, using the wake word and making your first request. When you finish here, read [What Heffy can do](what-heffy-can-do.md), [Safety and privacy](safety.md), [Troubleshooting](troubleshooting.md) and [Questions and answers](faq.md).

## What you need

You need Windows 10 or Windows 11 on a 64-bit PC. The installer already includes the Python program that runs Heffy, so you do not need to install Python yourself.

You need an internet connection the first time you use a cloud model or cloud speech. If you choose the model that runs on this PC, Heffy downloads it once and then works with the internet off.

The installer puts Heffy in `C:\Program Files\Heffy` for all users on the PC, so Windows asks for administrator permission once. You also need a model for Heffy to think with. You can use your ChatGPT plan through the Codex app, a key from a provider, a model on this PC, or a model through Ollama or LM Studio.

## Install from the MSI when a release is available

The MSI is the public release path. Use this route when the [releases page](https://github.com/arcticloud/heffy/releases) shows a published release. If the page has no release yet, no public MSI is available to download.

When a release is available, download `Heffy-windows-x64.msi` and download `SHA256SUMS` from the same release. Run the MSI file only after you check that it is the file the release built.

The installer is not code-signed yet. After the hash check matches, Windows SmartScreen may say it protected your PC because the publisher is unknown. This is a SmartScreen publisher warning for the unsigned, hash-checked MSI, not an antivirus detection. Put the MSI file and `SHA256SUMS` in the same folder and run this command in that folder.

```powershell
$f = "Heffy-windows-x64.msi"
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

Run the MSI only when the check says OK. When SmartScreen shows its publisher warning, choose **More info** and then **Run anyway**. If your antivirus reports the file as a detection, that is a separate warning. Read what it detected and decide whether to allow that file in your antivirus or wait for a signed release; do not turn off your antivirus protection just to install Heffy.

The installer asks for administrator permission, then shows its options page. You can keep or change these choices: start Heffy with Windows, add a shortcut to the desktop, add Heffy to the Start menu, and open Heffy after installation. Windows then installs Heffy and shows the last page with the folder where it went.

If Heffy is already running during an upgrade or an uninstall, Windows may ask you to close it first.

## First start

Open Heffy from the Start menu. The first time it opens, setup walks you through a few steps.

1. **Pick how Heffy thinks.** You can use your ChatGPT plan through the Codex app, an API key from a provider, a model that runs on this PC under "Keep it on this PC", a model in Ollama or LM Studio, or your own server. Setup checks that the model answers before you go on. For a key, paste it into the box and press "Check and connect". For a ChatGPT plan, sign in in the Codex window and press "Check again".
2. **Read what leaves your PC.** Heffy shows which company gets your screen, voice and text. Choose "Whole screen" to send every window on the display, or choose "Private mode: one app" and "App to share" to send only one app. Press "I understand" to agree. Nothing is sent before you agree.
3. **Choose how much Heffy may do.** Pick "Do it for me" to let Heffy act, or pick "Only show me" if you want Heffy to show what it would do first. You can change this later in the panel.
4. **Check your voice and set up the wake word.** Press "Try your voice" to test the microphone. The wake word is on by default on a new install. Press "Start listening" to download the small name detector, or choose the keyboard only option if you do not want Heffy to listen for its name. You can also open "Advanced" to pick the language you speak and how Heffy turns your voice into text.
5. **Pick a companion and finish.** Choose the paper plane, the paper arrow or "No companion", then press "Finish".

The wake word and speech choices are also in Settings later. Open Settings from the gear icon in the panel, or from `Settings...` in the tray menu.

## Use the wake word

The wake word is the name you say so Heffy starts listening for a request. On a new install, the name is Heffy. You can keep it on and say `Heffy, open Notepad`, then confirm the request when Heffy asks, or you can turn it off and use only the talk keys.

The name detector is small and runs on this PC. Until it hears the name, the microphone audio goes only to that detector and nothing is sent or written to disk. When the microphone is open for the wake word, the tray icon shows a red dot and the panel says what it is doing. Listening pauses while you hold the talk keys, while Live is on, while Heffy speaks and while Windows is locked.

Open Settings and choose "Voice" to change wake settings. "Listen for the name" turns listening on or off. "Name" changes the word Heffy answers to, which must be 3 to 20 Latin or Cyrillic letters and not an everyday word. "Sensitivity" changes how easily the detector reacts. "Sound when it hears the name" turns the short chime on or off. Press "Test the name" and say the name to check what the detector hears. If the button says "Try again", press it and try once more.

After the name, what you say goes to your speech-to-text service, unless you chose a speech model on this PC. If the PC was playing sound at that time, or Heffy cannot tell, Heffy asks you to confirm what it heard before it starts. A wake word request that opens an app, folder or link always asks for your click first, even in a quiet room.

## Make your first request

Hold `Ctrl+Space`, say your request, and let go. If your Chinese, Japanese or Korean input method already uses `Ctrl+Space`, Heffy chooses `Ctrl+Shift+Space` on its first start. You can change the talk key in Settings and choose "System" to find the key settings.

You can also press `Alt+Shift+Space` to open the panel and type a request instead of speaking. The panel is the main Heffy window, and the tray icon also opens it.

Try a simple request first. `open Notepad` opens Notepad. If you chose "Do it for me", Heffy is in Background mode. Background works inside one app that you pick. After Heffy opens an app, the panel offers a button that starts with "Work in", and clicking it lets Heffy act inside that app. You can also set this before you ask: open Settings, choose "General", set "Share" to "Private: one app" and pick the app in "App to share".

If you chose "Only show me", Heffy plans the steps and shows where it would click without touching your screen, except that it can still open apps, folders and links you ask for directly. Guide mode explains and points at things, and never clicks or types in the app. Drive mode uses your real mouse and keyboard and must be turned on in Settings first.

A request you type or speak with the talk keys runs at once without extra questions. Heffy asks before a step it cannot take back, such as sending a message, deleting a file or paying. A request heard after the wake word can also ask you to confirm what it heard when the PC was playing sound or Heffy cannot tell, and it always asks you to click before it opens an app, folder or link for real. A risky question waits for your real mouse click on "Allow" or "Don’t send". A short ordinary wake word confirmation can also be answered with yes or no when the panel says so. If you do not answer before the countdown ends, Heffy treats it as "Don’t send".

Press `Esc` twice quickly to stop everything at any time. You can also press "Stop" in the panel or choose "Stop" in the tray menu. To see what you asked and what Heffy did, open "History" from the panel or the tray menu.

## Where Heffy keeps things

Settings are in `%APPDATA%\Heffy`. History, the notes Heffy keeps about your apps and the logs are in `%LOCALAPPDATA%\Heffy`. The brain (the part that runs tasks) keeps its data and downloaded speech models in `%USERPROFILE%\.heffy`. Keys are in Windows Credential Manager under `dev.heffy.app`.

Read [Safety and privacy](safety.md) to learn what runs at once, what asks first, what needs a click and what stays on your PC.
