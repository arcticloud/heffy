# Safety and privacy

Heffy can see your screen and control your mouse and keyboard, so it is fair to ask what it does on its own and what it sends away. This page explains the rules in plain words. The full technical details are in [SECURITY.md](../../SECURITY.md).

## What runs at once

Heffy runs one task at a time. While a task is running, stop it with `Esc` twice or press "Stop" before you ask for another task. Live mode listens and acts continuously, so it also counts as one task while it is on.

One Heffy agent acts on the computer at a time. If another Heffy run is already acting, for example from the command line or from a coding agent, a second acting run refuses to start and says that another agent is acting. Press `Esc` twice or press "Stop" to end the first one, then try again.

While a task runs, settings that make Heffy less careful cannot be changed. That includes the model, API keys, what is shared, Drive mode, confirmations, speech settings, memory and the wake word. Stop the task first, then change them. The model or another program cannot loosen these settings while Heffy acts.

Heffy never clicks or types into its own windows. Its own windows are left out of the screenshots the model sees unless you turn on "Let the model see Heffy" in Settings under "General".

## What asks, and why

A request you type or speak with the talk keys runs at once without extra questions. Heffy asks only when a step is risky, when it cannot tell what a step will do, or for the wake word cases below.

- **Sending, deleting, buying, paying and passwords.** Heffy asks before sending a message or email, deleting something, making a purchase or payment, or entering credentials, when it can tell what the step does. A button named Send, Delete, Submit, Pay or Confirm asks too, in English and several other languages, and so does OK in a dialog about such a step.
- **A click on a spot Heffy cannot name.** Before a click at a point, Heffy asks Windows what control is under the point. It gets the role and name, never a value. When nothing names the control, for example in a game, canvas or remote desktop, and the checker cannot see the screenshot, the click asks too. A button whose name hides what it does, such as a Pay button named Continue, is caught only by a checker that sees the screenshot.
- **Running a command.** Heffy always asks before a command runs, whatever the confirmations switch says. This includes Return, `Ctrl+M`, `Ctrl+J`, `Ctrl+O` or a typed line break in a terminal, console or remote shell, a paste into one, and a line typed into the Run box, Explorer address bar, Start search or Task Manager new task. It also includes `Win+X` and opening a program or script file. The question starts with the line it will run.
- **Closing a window or quitting an app.** The shortcuts `Alt+F4`, `Ctrl+W`, `Ctrl+F4` and `Ctrl+Q` always ask, even if you turn confirmations off.
- **Opening a web address.** Heffy asks before opening a web address, or typing one into a browser address bar, when it carries text the request does not hold to a site the request did not name. A search on a search engine does not ask. `data:`, `javascript:` and `vbscript:` addresses are refused, and `file:` and network share addresses always ask.
- **A request heard after the wake word.** A wake word request is not treated as your own typed request. It always asks before risky steps whatever the confirmations setting says, and it always asks before opening a web address whose site its words did not spell out. When the PC was playing sound at the time, or Heffy cannot tell, Heffy asks you to confirm the words it heard before it starts. Opening an app, folder or link for real from a wake request needs your click even in a quiet room.

You can turn off ordinary questions with "Ask before sending, deleting, paying or entering a password" in Settings under "General". This skips the usual risk questions, but the command rules, the close and quit shortcuts and `file:` or network share addresses still ask. A wake word request still asks before risky steps, and Heffy still refuses the same script and data addresses.

## What needs a click

Most questions need real input from you. For risky steps, commands, close and quit shortcuts and web addresses, Heffy shows "Allow" and "Don’t send", and only a real mouse click approves them. Voice cannot approve those questions, and a program or the model cannot press the button for you. For a short ordinary request heard after the wake word while the PC was playing sound or Heffy cannot tell, Heffy asks you to confirm what it heard; the panel says whether you can say yes or no or must click, and a real click always works. A wake word request that opens an app, folder or link for real needs your click even in a quiet room. The question pill sits somewhere in the middle of the monitor where your pointer is. The click counts only after the pill or panel has drawn the question in full for a moment, and an early click restarts that wait. If you do not answer before the countdown ends, or if the connection drops, the answer counts as "Don’t send".

The same real click rule applies to "Do it for real", the button that starts with "Work in" after Heffy opens an app, "Test the name" in Settings under "Voice", and the update buttons "Restart" and "Restart now". A synthetic click from a program does not count.

The countdown is 12 seconds by default. You can change it from 1 to 15 seconds with "Countdown" in Settings under "General". A long text waits up to 15 seconds so you have time to read it.

When the protected copy of your safety settings cannot be read, Heffy starts with safer values and asks you to choose "Keep the file’s values" or "Use the safer values". This also needs a real mouse click.

## How to stop Heffy

Press `Esc` twice quickly, within one second, to stop everything and release any held keys. You can also press "Stop" in the panel, choose "Stop" in the tray menu, or say `Heffy, stop` when the wake word is on. In Drive and Dry-run, touching the mouse or keyboard stops Heffy too.

When Heffy says it was paused or stopped because it could not take a screenshot safely, it refuses clicks and keystrokes until screenshots work again. You can press "Stop" to end the task.

## Where keys live

Heffy keeps your provider API keys in Windows Credential Manager, under the service `dev.heffy.app`. Each key is stored under a name like `dev.heffy.app/OPENROUTER_API_KEY`. A key you paste during setup is first checked against that provider, and it is saved only if the provider accepts it.

Heffy never shows a saved key again. It passes keys only to the brain that Heffy starts on this PC, in that process's environment. The brain sends each key to its matching cloud provider to authenticate HTTPS requests. Keys are not written into files or logs. Saving a key restarts that brain. The key is kept in Credential Manager under your Windows account, which protects it from other Windows users, but not from other programs you run under your own account.

The safety settings also have a protected copy in Credential Manager, under `dev.heffy.app/SETTINGS_SAFETY`, encrypted for your Windows account. That copy wins at startup over an edit made outside the app. Saved routines are also encrypted for your Windows account.

## What stays on your PC, and what goes out

Heffy sends no telemetry to its makers by default. Crash reports are off by default and are sent only if you explicitly opt in. This version has no crash report sender yet, so in this build no crash report leaves your PC. Your provider API keys go only to their matching cloud providers to authenticate HTTPS requests. Nothing else goes anywhere except the model, speech, checker and Live providers you choose, plus GitHub when Heffy checks for updates or downloads a model.

What stays on your PC:

- **Wake word audio until the name is heard.** The microphone stream goes only to the small detector inside the brain on this PC. Nothing is transcribed, sent or written to disk, and at most 1.5 seconds is kept in memory. The detector's model files are checked against their SHA-256 hashes each time it starts.
- **Password field values.** Heffy never reads or sends what is typed inside a password or secure field. Before each screenshot goes to the model, the Windows app checks every window with Windows UI Automation and paints password fields black. The focused password field is always covered. When Heffy cannot tell whether the focused element is a password field, cannot read its bounds, or cannot use UI Automation, it sends no screenshot at all. Windows that do not report their fields to UI Automation are not covered, and a field that appears in a background window can show until the next scan, which happens at most every 5 seconds for background windows and every second for the window in front. In Private mode only the shared app is sent.
- **A screenshot you ask for.** The short command `screenshot` puts the picture Heffy sees on your clipboard, with password fields already blacked out. The picture stays on your PC and is kept out of clipboard history (`Win+V`) and the cloud clipboard. It only works in a mode that may act.
- **Your local files.** Settings are in `%APPDATA%\Heffy`. History, memory and logs are in `%LOCALAPPDATA%\Heffy`. The brain (the part that runs tasks) keeps its data and downloaded models in `%USERPROFILE%\.heffy`. History records how many characters Heffy typed, never the text itself, but it does keep each request title and answer. History and the recent part of memory are kept for 30 days. Preferences you stated stay until you remove them. Logs redact key values.
- **Screenshots, voice and text when you use a model on this PC.** With "Keep it on this PC" in Settings under "Models & keys", Heffy downloads a small vision model and a speech model, runs them here, and works with the internet off. It asks for no key, and cloud speech and Live mode are off. Without this choice, screenshots and the names of buttons and fields go to the model you picked, and your voice goes to your speech-to-text provider while you speak. Your typed request goes to the model too.

A model running in Ollama, LM Studio or your own server can also keep the work on your network or PC, depending on where you run it. With a cloud model or cloud speech, what leaves the PC is the screenshot, the names of buttons and fields, your voice while you talk and the text of the request. Check your provider's own privacy policy before you send private information.
