# Security details

This page holds the full details behind [SECURITY.md](../SECURITY.md). Each section covers one topic.

These sections describe the Windows app: what the microphone sends, the wake word, opening apps directly, Heffy's own windows and files, the brain process, models on this PC, updates, the installer and commands without a model. The other sections cover every system, and a line names the system when it is about one of them only.

## What leaves the computer

- Windows setup shows what will be shared and with which providers before you accept screen sharing.
- It shares the whole screen by default.
- Private mode shares only the app you choose.
- Setup asks once for permission to act in Drive, the recommended **Do it for me** choice.
- **Only show me** selects Dry-run.
- The command-line `run` command defaults to Dry-run and requires `--live` to inject input.
- Screenshots of your screen are sent to the model provider you choose, and to the decision provider for risk and verification checks.
- When no phrase matches a short request of yours, its words, with no screenshot, also go to the decision provider, which may name one of Heffy's own commands for them.
- Use a local server (`ollama:`, `lmstudio:`), or Keep it on this PC in the Windows app (`local:`), if that is not acceptable.
- The Windows app reads the pointer and the focused element of the app in front only while a task or Live runs, a few seconds after a command, and once when you ask.
- On macOS, exclude apps from capture with `--exclude-app <bundle id>` (for example a password manager).
- The Windows client has no such option: use Private mode to share one app.
- Grant Screen Recording, Accessibility and Input Monitoring only to the terminal you run it from.
- Timing logs are local JSONL files under `runs/`.
- Nothing else is sent anywhere except the providers you configure (the model, the decision checker, speech-to-text, Live and the pointer model) and the hosts of a speech model or of the model Heffy runs itself that you choose to download.

## What the microphone sends

- Before the name, what the microphone hears stays on this PC and goes to the name detector.
- When a sound only comes close to the name and your speech model runs on this PC, that model checks one to two seconds of it. An online service never gets such a sound.
- The detector keeps up to 1.5 seconds in memory, up to 5 during such a check, and writes no audio to disk.
- A video, a call or another voice nearby can trigger it.
- After the name, an online speech-to-text service receives what the microphone picks up for each phrase, up to 30 seconds of audio per phrase.
- If you start speaking right after the name, that can include an additional half second from the detector buffer.
- The microphone keeps listening while requests run.
- It can send several phrases in one conversation, including speech in the room that turns out to be unrelated.
- By default the conversation closes after about 30 seconds of silence once work and transcription finish.
- Change **Keep listening after the last phrase** in Settings > Voice to 10, 20, 30, 60 or 120 seconds, or turn it off for one request per name.
- **Listen for the name** turns off wake listening.
- By default, the OpenAI speech service can receive up to four recordings of the words spoken so far per phrase while you are still talking.
- Each early upload contains up to 12 seconds of audio and can repeat audio from an earlier upload.
- The service may also receive the full phrase for the final transcript.
- Other online services get no early uploads with the default configuration.
- During push to talk a recording can be up to 120 seconds, and the default online transcription waits until you release the keys.
- Settings > Voice shows the speech service in use.
- OpenAI is the default online choice.
- If you use DeepSeek as the brain and have no key for the selected speech service, Heffy can send speech to DeepSeek using the brain's key.
- To keep microphone audio on your PC, select a downloaded model under **Speech to text > On this PC** in Settings > Voice.
- **Keep it on this PC** in Settings > Models also uses local speech and disables Live.
- The text of a request can still go to your planner if you use an online model.

## Questions before risky steps

- An ordinary request starts without a confirmation card.
- On Windows, opening an app, a folder or a known site has no confirmation card even when the PC is playing sound or Heffy cannot tell.
- For an unfamiliar web address, Heffy asks **Heard: ...** if the PC was playing sound or the sound reading was unknown or missing.
- The meter measures only this PC.
- Sound from a separate TV or phone can be heard as a request in a quiet reading.
- Heffy can also ask **Heard: ...** if it hears a dangerous request, before the task starts.
- Heffy asks before steps it identifies as deleting, sending or posting, paying, entering passwords or card data, changing system settings, installing software, or running a terminal command.
- The gate can also ask if it has no usable risk score or cannot tell what a click or keystroke would do.
- The direct launch rules in [Opening apps directly](#opening-apps-directly) cover apps and home folders opened by name.
- Opening a program or script file that can run requires approval.
- The gate can ask before a web address sends text you did not provide to a site you did not name.
- File and network-share addresses always ask, and script and data addresses are refused.
- Turning confirmations off skips ordinary risk questions for typed and talk-key requests.
- Command execution, close and quit shortcuts, payment or credential steps marked for a click, and risky steps after the name still ask.
- If a question has more text than fits on the card, the panel shows the full text and requires a click.
- The panel and confirmation card check that a mouse click came from the person after the question was displayed.
- If Windows blocks that check, Heffy cannot accept a click to approve it.
- The gate checks individual steps with confirmations on for wake requests.
- Say **Yes** or **No** when the panel offers a voice answer.
- This requires **Speak replies** to be on, the wake microphone to be open, and a sound reading that confirms this PC was silent during the answer.
- Spoken answers also go to the configured speech service.
- Use a mouse click for an unfamiliar address heard while the PC was playing sound, for payment, passwords or card data, or when the panel shows a longer question to read.
- The request expires if you leave the question unanswered.

## Password fields

- Password and secure text field values are never read or sent.
- On macOS the app also blacks out password fields in every frame before it is encoded.
- For whole-screen capture, the app checks the focused element of the front app, including a prompt in another app's panel.
- In Private mode it checks the shared app.
- When the app cannot tell whether the focused element is a password field, cannot read its bounds, or does not have Accessibility access, it sends no frame.
- Other password fields of the front app (or the shared app) are hidden on a best-effort basis, from a scan refreshed at most every half second.
- Chrome and other Chromium browsers are asked to expose their page content to Accessibility.
- When a browser reports the page as the focused element, the app asks the page for its focused element and then for the element at the caret.
- No frame is sent when the page shows no content to Accessibility, when a read fails, or when neither answers and a check of that page has not yet found it free of password fields.
- While a session runs, these browsers build accessibility trees, which costs them some CPU and memory.
- This browser path has not yet been checked on a real Mac, so for now treat password fields in Chrome and other Chromium browsers as best effort.
- Fields an app does not report to Accessibility, custom controls, and the Python-only capture of the `heffy run` command are not covered (CLI entry point name still internal).
- The Windows client checks every frame through UI Automation before it is sent.
- The focused password field is painted black.
- Every window in the frame is scanned for password fields by a scan of its own. The scan of the window in front is at most 1 s old and the scan of any other window at most 5 s, so a field that appears in a background window that did not move can show for up to 5 s.
- A window that is slow to answer keeps its scan longer: four times as long as the scan took and at most 15 s in front, twelve times and at most 30 s behind.
- A window that opened or moved is scanned before the first frame that shows it. That frame waits up to 4 s for the window in front and up to half a second for the others. The scan starts while you are still speaking.
- A window that cannot be scanned in time, or whose scan fails, is painted black where it shows and the rest of the frame is sent; the local log names it.
- A control that does not say whether it is a password field counts as one unless its kind never takes text (a classic console's text counts as plain).
- No frame is sent when the window list cannot be read, UI Automation cannot start, or the focused element may be a password field and its bounds cannot be read.
- Only a plain opaque window hides what is under it from the scan.
- In Private mode the focus check includes focused WebView2 content when the shared app owns the foreground window, even if another process draws the field.
- This still depends on what UI Automation reports.
- Typed requests, History replay and Live startup require a new screenshot.
- Windows retries failed captures for about 2.5 seconds, plus time to finish the last capture.
- Push to talk can stream after a screenshot at the start of the sentence, even if capture fails at the end.
- Without that first screenshot, the client buffers sound until a screenshot succeeds at release or discards the recording if capture still fails.
- If the connection drops mid-sentence, repeat the interrupted request.
- The brain hears a wake request before the screenshot.
- The brain waits for a screenshot taken after the wake request before it plans on screen.
- A direct app launch can go ahead when capture is held.
- If a wake question is already open, a click on Yes while a fresh frame is still unavailable counts as No.
- While frames are held for more than about 2 s, the app says why and the agent pauses instead of acting on an old screenshot; if the hold lasts, the run stops and names the cause.
- Whatever the client, in Background and Drive the brain sends no click, key, scroll or typed text while its newest screenshot is more than 3 s old: it waits up to 10 s for a newer one and otherwise stops the run and says why.
- The exception is a shortcut you say in a conversation that only shows, moves or plays something, such as a new tab, a scroll or the volume. It is your own command for the app in front, so it goes out at once. Commands that type, delete, close or click still wait for the screenshot.
- When a screenshot fails on Windows, the client itself refuses every click, scroll, key press and typed text the agent asks for, from that moment until frames flow again, and also refuses a line mapped through a screenshot taken before the failure.
- Frames count as held while most grabs of the last 6 s failed, so one good frame now and then does not end a hold.
- After about 2 s, or when short holds keep coming back (three within a minute), the brain is told and the panel shows why.
- During a recurring hold, the client also refuses those lines between failures.
- It clears the pause and notice together when the six-second window has no failures or the recurrence threshold expires and capture has recovered.
- The Python planner normally waits up to 30 seconds for a reported hold to clear and needs a fresh screenshot to resume.
- The Windows client stops the task after about five minutes of continuous hold, even if an occasional frame got through.
- The brain's separate freshness check can stop a task sooner.

## The stop

- Press Esc twice within one second to stop the run and release held keys.
- Moving the mouse or pressing a key also stops the run in Drive and Dry-run.
- The command-line `run --live` refuses to start if it cannot install the input monitor.
- Say **Heffy, stop** to stop the running task.

## Every step runs once

- The brain numbers every action it sends with a durable, globally unique task's id and a step id bound to that one command.
- Moves, releases and safety cleanup carry none and are never deduplicated.
- The client writes the step's `Started` record before posting input. A failed write blocks the input and says so.
- The client keeps a ledger of the steps it ran in a small file beside its history, holding only hashes, states and the brain's ids, never screen content or typed text.
- Records are kept until the task is done or stopped.
- A step that is already applied is answered, never run again.
- A step the app was interrupted with, or whose outcome was partial or ambiguous, is answered as unknown and the planner reads a fresh screenshot before anything repeats.
- A failed step runs again only after a confirmed no-effect failure and when the brain explicitly marks the re-send as a retry.
- Clipboard writes and real instant launches are ledgered right before their side effect.
- An older brain or client that does not send both ids keeps the behaviour before this.

## Keys

- Keys are read from environment variables at call time.
- Config files only name the variable.
- Logs record variable names, never values.
- Provider error messages are reduced to the error text.
- The Windows app keeps the keys you paste in Windows Credential Manager and passes them to the brain it starts in that process's environment.
- A key typed in the model step first goes, in the environment, to a short brain check (`heffy connect`) against that provider only, and is saved only when the provider accepts it.
- The address of a custom OpenAI-compatible server is a safety setting (it decides where your screen goes): it must be https, or http on this computer, it is kept in the protected copy, and its key is stored under a name made from that address.
- The address of your own speech server is kept in the protected copy too, and when it changes, the key saved for the old address is removed, so it never goes to the new one.
- Both are protected from other Windows users, not from other programs running under your own account.

## Wake word

- It is on by default for new installs.
- Choose **Start listening** during setup to download the name detector if needed and turn listening on.
- Existing installations keep their choice.
- Only the verified brain that Heffy started gets wake audio.
- It gets audio after it confirms that it is listening.
- The tray icon has a red dot while the microphone is open.
- The talk key and Live pause wake listening.
- Locking or disconnecting Windows or switching to a secure desktop also pauses it.
- Heffy discards wake audio while it speaks.
- **Test the name** in Settings > Voice listens locally for up to 10 seconds and reports whether it heard the name.
- It starts no task and sends no audio anywhere.

## Opening apps directly

- Supported requests to open an installed app by name, a home folder or an HTTP or HTTPS address can run without the model, even in Dry-run.
- They use the brain that Heffy started and verified.
- The launch step refuses executable paths, scripts, shortcut files, commands with arguments, and protected Heffy windows and data folders.
- A model, History replay, an MCP client and Live cannot use the direct launch permission.
- Background is an optional mode that acts within an app selected in Private mode.
- With no app selected, Background shows plans and still supports direct opening.

## Heffy's own windows and files

- Heffy asks Windows to exclude its panel and overlay from capture unless you opt in.
- If Windows refuses, Heffy drops a frame when it detects the affected window on screen before or after capture.
- It also discards frames that overlap the tray menu.
- Other temporary popups may still appear.
- In Drive the agent never clicks, scrolls or types into Heffy's windows or its brain.
- In Drive, `open` never starts or brings them forward.
- In Drive, it does not open Heffy's data folders, the folders that hold them or the brain's `%USERPROFILE%\.heffy`, nor click, scroll or type into an Explorer window or file dialog that shows one of them or a file inside, as far as Windows reports which folder a window shows.
- A path typed into the address bar of Windows 11's Explorer before it opens, recent-file lists and drag and drop are not covered.
- Keys and the settings that weaken these protections (confirmations, Drive, the model, the brain, what is captured, speech recognition, memory, and turning the wake word on, renaming it, making it more sensitive or turning its chime off) cannot be changed while the agent acts (a task, typing an answer, an MCP client's `act`) or Live is on.
- Heffy keeps a copy of the safety settings in Credential Manager, encrypted for your Windows account.
- That copy takes precedence over `settings.json` at startup.
- If both copies are absent, Heffy uses its built-in defaults.
- A file whose safety settings already match those defaults also needs no prompt when the protected copy is absent.
- Otherwise, if the protected copy is missing or unreadable, Heffy uses restrictive values and asks before restoring any less restrictive choices.
- Older protected copies without a sign-in preference require you to enable it again.
- Heffy starts with empty planner memory if it cannot decrypt and validate the saved data.
- This protection does not isolate the app from other programs running under your Windows account.
- The open-panel shortcut, the panel's answers, the confirmation pill and the tray icon answer only real input from the user.
- A click on the tray icon counts only when Heffy's click check saw the mouse press and release on the icon, so if Windows refuses that check the tray takes no click and the open-panel shortcut still works.
- `runs/*.jsonl` contains the prompts, typed text and model output. Keep it private.
- The Windows app keeps settings in `%APPDATA%\Heffy`, and History, the planner's memory and logs in `%LOCALAPPDATA%\Heffy`.
- History and memory are pruned to 30 days when the app starts and every hour while it runs.
- Memory forgets its recent requests together, 30 days after the last one, and preferences you stated stay until you remove them.
- History records how many characters were typed, never the text, but keeps each request's title and the answer.
- `app.log` records errors by their code and length, not their text.
- `brain.log` is the brain's own output with key values redacted.
- The brain keeps its own data and downloaded speech models in `%USERPROFILE%\.heffy`.
- Uninstalling leaves these, the keys and the settings' protected copy in Credential Manager (the README lists where).

## The brain process

- The brain the app starts and the app prove to each other who they are with a fresh owner token, and only that brain gets your keys.
- When another program listens on the brain's port, the app never establishes a brain session with it.
- In that case, the brain it starts runs on another free port on this computer for that run (Settings > Models says which and why; the saved address does not change), with the same checks.
- With automatic start off (or `--no-brain`, which only debug builds take) nothing proves who answers on the port, and the panel says the brain is not verified.
- A brain that does not finish the owner handshake in time is hung up on before the app tries again.
- When Windows gives an incomplete list of the programs listening on the brain's port, the app says it could not check the port and does not start or use a brain there.
- Before the app starts its brain, it checks that only you and the system can change the brain's Python, the files it loads and their folders, refuses a path through a link or a network share, and keeps them open so they cannot be replaced or moved until the process has started.
- Heffy and its command-line client `heffy-cli` refuse to start when Windows cannot limit DLL loading to System32 or make System32 their working folder.

## Models on this PC

- In an installed Heffy the program that runs the model, llama.cpp's `llama-server` and its libraries, comes in the installer, in Program Files\Heffy\brain\runner, where only administrators can change it, each file pinned by SHA-256.
- An installed Heffy never downloads a program, and one that came without it says so.
- The choice downloads the Qwen3-VL 2B model from huggingface.co over https (no other host, redirects included), pinned by SHA-256, plus a speech model from the catalogue.
- A stopped download continues where it stopped, never writes through a link or another name of a file, and does not start in a folder that others can change.
- A brain run from a source checkout downloads llama.cpp's release from github.com into the models folder, with the same pins.
- At every start the brain opens the program, its libraries and the model so that nothing can change, move or delete them, together with every folder of the path from the drive down, checks each hash through those handles and keeps them open while the server runs.
- It refuses a file it did not unpack, a link anywhere on the path, a network drive, and a folder or file that anyone but you and the system may change.
- The server is created suspended, put in the brain's kill-on-close job, and only then let run.
- A caller of the brain (an MCP client) can name only that model, the scripted fake or an offline check while it is in use, never a server of any kind, even on 127.0.0.1.
- The brain starts the server on 127.0.0.1 on a free port with a fresh key in its environment, in the brain's kill-on-close job, and before it sends anything over a connection it checks in Windows' connection table that the other end is the server it started.
- With this choice the brain gets no key at all, the safety check is the offline one, push to talk uses only the speech model on this PC, and Live is refused.
- Heffy switches to it only after the model found the Save button on a sample screenshot.

## Updates

- Heffy looks for a new version only when you press Check now or the tray's Check for updates (real clicks, never while a task runs), or once a day after you turned automatic updates on.
- They are off until you turn them on, and nothing is checked before then.
- The check talks only to GitHub's hosts for this project, with no proxy, whatever Windows or the environment sets.
- It takes a version only when the release's `heffy-update.json` carries a signature (Ed25519) from the update key that every Heffy build holds, the version is newer than the installed one, and the installer's size and SHA-256 are the signed ones.
- Without such a key in the build, every update is refused.
- The installer waits in `%LOCALAPPDATA%\Heffy\updates`, a folder only you, administrators and the system can change (a folder others can change is refused).
- It installs only when you quit Heffy or press Restart, never while a task runs and never when Heffy runs as administrator, and Quit counts as that only after your own click on that menu item or Enter after the menu opened.
- Before it starts `System32\msiexec.exe`, a checked copy of the app opens the folder and the files without following a link, holds them so nothing can change, move or replace them, verifies the signature and the hash again, and keeps them held until the installer ends.
- Any other result stops, and a failed installation is not tried again at every quit.
- Windows still asks you to allow the installer.
- A copy that did not come from the installer does not update itself.
- How a release is signed is in [docs/releasing-updates.md](releasing-updates.md).

## The installer

- `scripts/install.ps1` downloads the installer only from github.com and GitHub's release hosts (objects.githubusercontent.com, release-assets.githubusercontent.com) over https, follows each redirect only after checking its host, uses no proxy and trusts only the computer's own certificate roots.
- It reads the release's `SHA256SUMS` into memory, saves the installer into a folder it creates and holds (no link on the path, nobody can change it from outside), checks the hash again just before `msiexec`, and installs nothing if anything differs.
- As administrator it uses a folder that only the system and administrators can change.
- The hash comes from the same release as the installer and is not signed separately, because there is no certificate to check yet.
- If the release page itself is taken over, the script cannot tell.
- `heffy-cli doctor --json` only reports whether Heffy is ready.
- The MCP server a coding agent adds (`heffy-cli mcp`) works only with the brain of the running app, cannot answer Heffy's questions and cannot change a safety setting.

## Crash reports

- Crash reports are off by default: nothing is sent unless you tick "Send anonymous crash reports" during setup or turn it on in Settings > Privacy, and turning it off stops new sends and clears waiting reports.
- When on, a crash writes a local report and the Windows app sends it only to the project's own crash-report host (`CRASH_HOST`, `https://<CRASH_HOST>/v1/crash`) over HTTPS with no proxy and no redirects.
- The six fields are the app version, Windows build, processor architecture, a short error code, the error stack made only of stack frames (module and symbol or offset; never panic messages, brain output, keys, passwords or file paths) and a random report number.
- It never contains an IP address field, screen, voice, typed text, clipboard, window titles, file contents or settings.
- The server does not store the IP address, keeps reports for 90 days with daily cleanup, and a failed send is silent, retried at the next start at most three times, then dropped.
- While "Keep it on this PC" is active, crash reports are never uploaded even if the switch is on.

## Commands without a model

- In eleven languages a short phrase that is a whole command (scroll, a key, a tab, zoom, click, type, open, a screenshot to the clipboard, a label) is matched on this PC and runs through the same safety gate and mode as a model's step.
- A phrase that does not look like a whole command goes to the model.
- For a short request in your own words the decision provider may name one of these commands. The command then runs through the same gate. Requests that delete, send, pay, close something or name a person are never asked about this way.
- When Memory is on, such words are kept in `learned-words.json` in Heffy's data folder on this PC, at most 300 of them, and the next time no model is asked. Clearing Memory deletes the file.
- Brightness and locking the computer are commands of Heffy's own. They run at once for a request you typed or said, and a model can never send them.
- Typed and talk-key requests can use saved routines.
- Wake requests can run supported commands such as opening apps and scrolling, and cannot use saved routines.
- A language adds no way to open what English refuses: a file, a path, a shortcut or a link scheme is refused in every language.
- A screenshot goes to the clipboard only in a mode that may act, as the screen Heffy sees (password fields painted black), and is kept out of Windows' clipboard history and cloud clipboard.
- Routines are saved only by the app, when you type "save last N as NAME" in its panel, kept in a file encrypted for your Windows account, and the brain never writes one.
- A routine holds at most 8 steps and no click.
- Each step is matched again and goes through the gate when you run it, and a routine never takes the launch step's one-use permission.
- Text typed into a password field or a field the brain cannot read is never saved in a routine or in Memory.

## Dependencies

- Exact versions in `pyproject.toml`.
- The Windows MSI's Python is pinned by SHA-256 and its brain dependencies by a hash lock.
- WiX and its extensions are pinned by SHA-256.
- `heffy.exe` and `heffy-cli.exe` are built with Control Flow Guard and as CET compatible, and the build checks both files for it.
- The MSI targets a fixed folder under Program Files for all users.
- It relies on the folder's inherited permissions.
- On managed PCs, administrators should verify that the final location and any existing subfolders restrict writes to trusted accounts.
- It is not signed yet: check it against the release's `SHA256SUMS` first (see the README).
