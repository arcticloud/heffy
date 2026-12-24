# Changelog

All notable changes to Heffy are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project uses semantic versioning.

## [Unreleased]

## [0.2.8] - 2026-12-23

### Added

- Heffy's panel, settings and first steps now speak Russian. Pick the language in Settings, or let Heffy follow Windows.
- The everyday phrases now work in nine more languages: Spanish, Portuguese, German, French, Chinese, Japanese, Korean, Arabic and Hindi.
- Control YouTube by voice: pause, full screen, subtitles, the next video, "skip ahead 30 seconds", "speed 1.5", "skip the ad" and "open the second video".
- Say "brighter", "brightness 40" or "lock the computer".
- Say it your own way. When no phrase fits, a small model picks the command you mean while the main model is still thinking, and with Memory on Heffy remembers your words for the next time.
- About 900 more everyday ways to say the popular commands in English and Russian: "too loud", "the text is tiny", "bring back the tab I just closed", "stick this window to the right side". They work without the model.
- Correct yourself on the way. After "open Wikipedia, no, wait, Pinterest" only Pinterest opens.
- A user guide in English and Russian, and a page that explains how to teach Heffy your language.

### Changed

- You can put the name in front of any command, also when you type it: "Heffy, copy", "Heffy, press Subscribe".
- The first step comes sooner, because Heffy gets its picture of the screen ready while you are still speaking.
- On a busy computer Heffy reacts to your voice up to three times sooner. Its work now goes before a video render or a build.
- Shortcuts such as "new tab" or "scroll down" start within about a third of a second after your last word, even on a busy computer. They no longer wait for a picture of the screen, and neither does opening an app or pressing a button by its name.
- In "open the calculator, then scroll down", the second command starts as soon as the app can take it. "Open the calculator, then volume 30" does not wait for the app at all. In "scroll down, then press Save", neither part needs the model any more.
- Say the whole name of a button you can see and Heffy presses it at the first short pause. While you are still speaking, it already checks which buttons the window has.
- Heffy misses its name less often. When a sound only comes close to the name, the speech model on your PC listens to that second once more. In our test with 20 computer-made voices Heffy heard its name 93 times out of 100 instead of 73. It now also hears you when you swallow the h, as many French, Italian and Portuguese speakers do.
- Buttons are found by the name you know them by. "Press cancel" finds a button called "Отмена", and Russian endings no longer matter.
- Say "again" or "a little more" after a scroll and the page moves further at once, without the model. The same goes for "scroll down to the end".
- The security promises now fit on one page, with the details on another.

### Fixed

- Opening an app or a site no longer fails when you start with a small word or say it another way: "now open Notepad", "open VS Code", "create a new Google doc". The panel used to refuse these.
- Requests like "open Chrome" now work in every language Heffy knows. Before, only the English and Russian ones did.
- Heffy no longer slows down when WhatsApp or a similar app is open. Checking such a window for password fields took several seconds, so Heffy waited more than a second before every step and the model saw an almost black screen.
- Buttons in WhatsApp and other apps built around a web page can now be pressed by name. Reading them used to take about 20 seconds, and all that time Heffy neither heard you nor saw the screen. Now no window can hold it up for longer than a second or two.
- Now and then Heffy could not start its session and only said "uia: cache request". That no longer happens.
- While a program was starting, Heffy heard nothing for up to several seconds, so the second half of "open the calculator, then scroll down" came late or not at all. Now it listens all the time.
- After a silence of a few seconds Heffy followed your speech almost three times less closely, so commands in a conversation started late.
- Now and then Heffy waited more than half a second before it pressed a button you had named, although it had just found it. It no longer does.
- After you switched windows yourself, a command such as "new tab" could take the slow way through the model. In a conversation Heffy now always knows which app is in front.
- After a start, Heffy listens for its name within about five seconds. On a busy computer this used to take half a minute, and the app could give up waiting, so Heffy did not hear its name until the next start.
- A command is understood even when the microphone caught only a piece of the name before it.
- A button whose name the speech model puts in quotes, or whose name looks like a description, can be pressed: "press Save draft", "click Black Friday".
- Words that only explain a command are no longer sent to the model as a task: "turn it down, my ears hurt", "zoom in, I can't read this".
- Sites open even when the speech model writes their names by ear: "Pin Arrest" is Pinterest and "you tube" is YouTube.
- When only the Demo model is connected, the panel now says so from the start. The Demo model shows what it would do and never acts.
- A scripted test of a developer build could change the settings of the installed app. Test runs now keep everything in a folder of their own.
- On a slow computer a request from the command line could end with "no session.created from the brain". Heffy now gives its brain half a minute to start instead of five seconds.
- Heffy now asks before it presses an order button in more languages, for example "Passer la commande", "Tramitar pedido" or "Bestellung aufgeben".

## [0.2.7] - 2026-12-22

### Added

- Say the name once and keep talking. Heffy does each request as soon as it hears it and goes on listening until you have been silent for 30 seconds. You can change that time in Settings, and the panel shows when Heffy stops listening.
- More than a thousand everyday phrases in English and Russian now work without the model: tabs, windows, scrolling, sound, search and about 190 popular sites.
- Say "click Save" or "click Sign in" and Heffy presses that button at once. It finds the button by its name, without the model. If two buttons share the name, the model looks at the screen as before.
- Say "open Bluetooth settings" and the right page of Windows Settings opens. The same works for sound, display, Wi-Fi, mouse, updates, about twenty more pages and the Recycle Bin.
- Heffy answers "set the volume to 30", "what time is it" and "what day is it" at once.
- New shortcuts by voice: bold and italic, new folder, rename, emoji, clipboard history, virtual desktops, moving a window to another monitor, keyboard layout and Windows search.
- Say "create a Google doc" and a new document opens. The same works for sheets, slides, forms and Meet.

### Changed

- Apps and sites you name open while you are still speaking.
- You can ask the way you talk: "hi, open Pinterest there, please" or "open the browser and find a soup recipe". Greetings, "please" and small words no longer send a simple request to the model.
- A request of several steps, said with the key held or typed, runs step by step. Before, only the first step ran at once.
- The companion now lives in the bottom right corner. It flies out only to do something and then goes home. Following the pointer is a setting.
- Heffy asks fewer questions about ordinary clicks, typing and searches. It still asks before deleting, sending, paying, passwords, system settings, installing and terminal commands.

### Fixed

- Saying "minimize the window" now works on a maximized window.
- An app you open now comes to the front even when Windows first keeps another window there.
- Saying "cancel" while a task runs now stops that task.
- The Russian name of Pinterest is no longer taken for a PIN code, and Google Translate for a money transfer.

## [0.2.6] - 2026-12-21

### Added

- When a new version is out, the panel shows a lit Update pill, Settings > System shows a dot, and the tray tooltip says so.
- Settings now shows the result of the last update, with a Repair installation button, and after a declined update it offers one button to recover.
- Settings > About can export a redacted diagnostics zip to a place you choose, and nothing is sent anywhere.
- You can turn on anonymous crash reports, which are off by default and have secrets removed before anything leaves your computer.

### Changed

- Picking Drive mode is now your OK, so Heffy always acts and never falls back to a silent dry run.
- Push to talk and the wake word now start the task while you are still speaking, and a changed request takes over a task that is already running.
- The wake word now waits through a 3.5 second pause, hears quieter speech, and keeps listening after the name until you say the request.
- When Heffy cannot start, it now says in one plain sentence what is missing and what single step fixes it, for example a missing WebView2 runtime.
- Updates now retry short failures by themselves and can fall back to a mirror listed in the signed manifest.
- Live voice answers faster, there is an option to talk and listen at the same time, and push to talk now always hears you.

### Fixed

- Every message in the panel now says what happened and shows the button that fixes it, and Live stays hidden until its key exists.
- A repeated step in a task now runs only once instead of acting twice.
- Turning Let the model see Heffy on or off no longer leaves the panel blank.
- Heffy's helper programs no longer pop up error dialogs, and an administrator copy of Heffy now restarts itself without administrator rights.
## [0.2.5] - 2026-12-19

### Changed

- Heffy now does the task at once and asks first only before dangerous steps: deleting, sending or posting, paying, entering a password or card number, changing system settings, installing something or running a terminal command.
- A new install starts acting on the whole screen in Drive mode after one OK in setup, and an existing profile that finished setup does the same.
- A request heard after the wake word starts at once like a typed request, and only a request that names something dangerous asks first.
- A spoken yes answers every question except typing into a password field or a payment, and it still does not count while this computer is playing sound.

### Fixed

- Heffy's own wake chime no longer counts as this computer playing sound, so the request after the name starts without a question in a quiet room.
- One request now opens an app only once even when two steps ask for the same launch.
- A task started by the wake word now opens web addresses like a typed request, while text typed into an address bar still asks first.

## [0.2.4] - 2026-12-18

### Added

- Heffy now asks in plain words when a step needs your OK, and it can take a spoken yes for ordinary questions while payment, sending, deleting and passwords still need a real click.
- The panel opens by itself for a question or an error, shows the reason and the next step in an error card, and keeps your request safe while you fix it.
- Setup now has four visible steps with a voice test, and Settings has five clear tabs with the keys inside the Models tab.
- Model lists now offer the ready models for each provider with a recommended choice and an Other field.
- The Windows installer now has an options page for starting Heffy with Windows, a desktop shortcut and opening Heffy after install, and it opens Heffy without administrator rights.
- A Repair access button now fixes the Windows folder Heffy uses when another program left it with the wrong owner.

### Changed

- A new install now asks once whether to Do it for me in Background mode or Only show me in Dry run, and safe opens from your own words now happen at once in any mode.
- Dry run now says Would open instead of Opened so the preview matches what really happened.
- The top of the screen now has a small status pill with Stop, and the tray menu shows status, the first thing to fix, Answer, Stop and History when each one applies.
- Heffy's own windows now stay visible in normal screenshots and only hide during the frames Heffy takes for the model.
- The confirmation card now offers Don't send and Allow with a short countdown, and a long question shows the whole text in the panel.
- The sound detector for wake requests now checks the real audio level, so a quiet browser stream or Heffy's own voice no longer counts as this computer playing sound.

### Fixed

- Saying Open Edge, Microsoft in Russian now opens only Edge without also opening microsoft.com, and a name used as a wake word now stays in the task title.
- The closing confirmation window no longer holds the next frames, so the first step after a yes has a fresh screenshot.
- A Yes on the confirmation pill now needs a fresh mouse press and release after the pill is drawn, and the agent cannot press its own question.

## [0.2.3] - 2026-12-18

### Added

- Keep it on this PC now downloads a pinned vision model and a speech model, runs them on your own computer, and lets you work with no key and no internet.
- Simple commands now run without a model in eleven languages, including open, scroll, click, type, press keys, take a screenshot to the clipboard and place a label, and you can save a few of them as a routine.
- You can say or type what can I say to see the commands Heffy knows without a model.
- Heffy now checks for updates from GitHub, downloads only a version signed with the update key, and installs it when you quit or press Restart.
- The one-line Windows installer now checks the download against the release's SHA256SUMS before it starts the installer, and one pasted line sets Heffy up for a coding agent through MCP.
- The wake word now has a Test the name button in Settings > Voice and a red dot in the tray while the microphone listens.
- You can choose a companion (a paper plane, a paper arrow or none) and the app now uses Heffy's cobalt blue instead of orange.
- A new setup now connects a brain first, saves a key only after the provider accepts it, and checks every speech service.

### Changed

- The Windows app now shows Heffy's name everywhere a person looks, including its windows, About page and licences.
- History now keeps how many characters were typed instead of the text, and History and memory stay in %LOCALAPPDATA% for 30 days.
- Heffy now keeps its safety settings in a protected copy in Windows Credential Manager, and a change made outside the app is reset at the next start with a note.
- The Windows installer now installs only under Program Files, uses pinned build tools, and builds both programs with Control Flow Guard and CET.

### Fixed

- Heffy now stops only the exact installed copy on upgrade or uninstall instead of every process with the same name.
- Heffy now says plainly when it is connected to a brain it did not start, and the About page no longer promises an update check that is missing.
- When Windows refuses to hide one of Heffy's windows from capture, Heffy now takes no frame while that window shows and says why in the panel.
- A wake request now plans on a screen captured after the request, and a request heard after the name no longer runs as an instant command.
- Speech recognition, speech models and memory changes now wait until the current task stops.

## [0.2.0] - 2026-12-15

### Added

- Heffy can now draw boxes, circles, arrows, numbered steps, labels and ink on your screen, and answers can appear as a written card while Guide mode shows where to click without acting.
- Push to talk can run on your Mac with a local speech model, and Heffy now supports Windows and Linux as previews with an MSI installer and an AppImage.
- Short notes for one app are now followed in that app only and can be managed in Settings.
- Heffy now supports OpenAI, Anthropic, Gemini, OpenRouter, DeepSeek, the Vercel AI Gateway and local models through Ollama or an OpenAI-compatible server, and it can use a ChatGPT plan through the Codex CLI.
- The Live mode preview now works through a SOCKS proxy, and doctor now checks permissions, keys and models and explains each fix.
- A new setup now asks for the microphone first, offers a Demo model with no key or network and runs a dry run before anything is clicked.
- The Mac app now has a built-in update check that accepts only builds signed by the release key.

### Fixed

- The safety gate now asks before running a downloaded script through more shell forms, and a refused action goes back to the planner before a task can end.
- An incomplete final audio frame is now rejected before transcription, a language setting now applies to the on-device Canary model, and a speech model removal now reports storage failures.
- The Mac app now says why screen capture could not start and why removing a speech model failed, and Live now reconnects after the audio mode changes.
- The Mac app now removes the microphone tap when audio fails to start, and a modifier key that changes nothing no longer stops a task.
- Per-app notes now retry a file rename or delete while another program holds the file.
- Live and voice now handle a lost connection and an empty reply without leaving the session stuck.

## [0.1.0] - 2026-12-15

### Added

- The first public release is an open-source voice and screen agent for macOS that works with any model and runs commands as they stream from the planner.
- Heffy can watch a changing screen, take voice from the microphone or a WAV file, ask a fast decision model about risky or finished steps, and support OpenAI Realtime, Gemini Live and Gemini Computer Use.
- It now includes an MCP server for other agents, a local WebSocket brain server for native clients, timing logs and replay, and a dry run that injects nothing until you pass --live.
- Heffy now asks before sending, deleting or paying, stops when you press Esc twice, pauses when you touch the keyboard or mouse and hides any app you name from capture.

[Unreleased]: https://github.com/arcticloud/heffy/compare/v0.2.8...HEAD
[0.2.8]: https://github.com/arcticloud/heffy/releases/tag/v0.2.8
[0.2.7]: https://github.com/arcticloud/heffy/releases/tag/v0.2.7
[0.2.6]: https://github.com/arcticloud/heffy/releases/tag/v0.2.6
[0.2.5]: https://github.com/arcticloud/heffy/releases/tag/v0.2.5
[0.2.4]: https://github.com/arcticloud/heffy/releases/tag/v0.2.4
[0.2.3]: https://github.com/arcticloud/heffy/releases/tag/v0.2.3
[0.2.0]: https://github.com/arcticloud/heffy/releases/tag/v0.2.0
[0.1.0]: https://github.com/arcticloud/heffy/releases/tag/v0.1.0
