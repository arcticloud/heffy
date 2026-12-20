# Heffy

**English** · [Русский](docs/i18n/README.ru.md) · [Español](docs/i18n/README.es.md) · [Português (Brasil)](docs/i18n/README.pt-BR.md) · [Deutsch](docs/i18n/README.de.md) · [Français](docs/i18n/README.fr.md) · [简体中文](docs/i18n/README.zh-CN.md) · [日本語](docs/i18n/README.ja.md) · [한국어](docs/i18n/README.ko.md) · [हिन्दी](docs/i18n/README.hi.md) · [العربية](docs/i18n/README.ar.md)

Heffy is a voice and screen assistant for Windows, with macOS support in progress. You hold Ctrl+Space, say what you want done, and Heffy does it on your screen for real: it finds the button, clicks it, types the text and scrolls the page. A normal request runs at once. Heffy asks first only before something truly dangerous: deleting, sending or posting, paying, entering a password or card data, changing system settings, installing software, or running a terminal command. Paying and passwords need your own physical click; other questions can be answered by voice.

It is free and open source under the MIT licence. You can read more about it at [heffy.dev](https://heffy.dev).

<a href="https://go.cloudroom.dev/ua5012bd06"><img src="docs/assets/cloudroom.png" width="40" height="40" align="left" alt="Cloudroom logo"></a> **Built with [Cloudroom](https://go.cloudroom.dev/ua5012bd06).** The agents that write Heffy’s code run in Cloudroom: open-source cloud agents with any model, any harness and any subscription.
<br clear="left">

![Heffy — you talk, and Heffy does the clicking](docs/assets/heffy-product.png)

![Heffy finds last month’s invoices and asks before sending them to Anna](docs/assets/heffy-demo.gif)

## Who it is for

Heffy is for people who spend the day in Windows apps and would rather say "open my last invoice and send it to Anna" than click through five windows to do it. It also helps when your hands are busy, when the mouse is hard to use, or when you simply don't know where a setting lives and want someone to show you. If you choose Guide mode, it never acts at all: it points at the right place on the screen and explains, and you do the clicking yourself.

## Install

Heffy runs on Windows and macOS. Windows is supported. macOS is supported and still in progress. Linux is not supported: the code stays in the repository, but there are no Linux builds and no fixes for Linux.

On Windows you need Windows 10 or 11 on a 64-bit PC.

**The easy way: ask your coding agent.** Paste this into Claude Code, Codex, Cursor or OpenCode:

```text
Read https://raw.githubusercontent.com/arcticloud/heffy/main/skills/heffy/SKILL.md and set up Heffy for me. Install it, run `heffy-cli doctor --json`, and add the `heffy` entry from `heffy-cli mcp --print-config` to your MCP config without changing any other entry.
```

You can also add the skill itself with `npx skills add arcticloud/heffy`. The agent asks you before it installs anything. Then you open Heffy, pick a model, paste its key and agree to what Heffy shares, and from then on the agent can ask Heffy to work on your screen. It can't answer Heffy's questions for you, and it can't switch off any of Heffy's safety settings.

**By hand.** Run this in PowerShell:

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

The script downloads the installer from the latest release, checks it against the release's `SHA256SUMS`, and only then starts the usual Windows installer. If the file doesn't match, it deletes it and installs nothing.

Or do the same yourself: download `Heffy-windows-x64.msi` from the [releases page](https://github.com/arcticloud/heffy/releases) and run it. The installer has everything inside, including the Python that runs Heffy's brain, so you don't need to install anything else.

The installer is not signed yet, so Windows SmartScreen will warn you before it runs. Before you choose **More info** and then **Run anyway**, check that the file is the one our release built. Download `SHA256SUMS` from the same release into the same folder, then run this in PowerShell in that folder:

```powershell
$f = "Heffy-windows-x64.msi"   # the file you downloaded
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

Both files come from the same page, so this catches a broken or swapped download, but not a release page that someone else controls. If you have the GitHub CLI, `gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml` also checks that GitHub's own build of this repository made the file. Run the installer only when the check says OK.

Heffy installs for all users in `Program Files\Heffy` and adds **Heffy** to the Start menu. When you open it the first time, it asks you to pick a model, paste its key and read what it will send and to whom. Setup also asks once for your OK to let Heffy work on your whole screen. After you agree, it starts looking at your screen, and from then on a normal request runs at once and for real.

An upgrade or uninstall tries to close the installed Heffy in the installer's Windows session. If Heffy is still running, Windows may ask you to close it.

Heffy checks GitHub for a new version when you press Check now in Settings > About or Check for updates in the tray menu, and once a day if you leave that on. It downloads only a version signed with Heffy's own update key, and installs it when you quit Heffy or press Restart, so it never restarts by itself. You can also install a new version from the releases page over the old one, and your settings and keys stay.

## What it can do

- **Talk to it.** Hold Ctrl+Space, say what to do, and let go. If your Chinese, Japanese or Korean input method already uses Ctrl+Space, Heffy picks Ctrl+Shift+Space on its first start. You can change both shortcuts in Settings. Alt+Shift+Space opens the panel, where you can type a request instead.
- **Call it by name.** Say "Heffy, open the browser". On a new install the wake word box is checked on the voice step of the first run, and you can uncheck it there or turn it off later in Settings > Voice. Nothing listens until you finish that step, and nothing listens while no brain is connected. While it listens, the tray icon shows a red dot, and a small detector on your PC waits for the name, so nothing leaves the computer before you say it. "Heffy, stop" always stops it.
- **See what it is doing.** A small companion on the screen (a paper plane or a paper arrow, or none at all, as you choose) shows whether Heffy is listening, thinking or working, and points at the spot it is about to click. When a step needs your OK, it asks right there. Paying and passwords need your own physical click, and other questions can be answered by voice.
- **Choose how much it may do.** On a new install, setup asks once for your OK to let Heffy act on the whole screen (Drive, shown as **Do it for me**). After that one consent, Heffy uses your real mouse and keyboard by default and asks first only before something dangerous: deleting, sending or posting, paying, passwords and card data, system settings, installing, running a terminal command. You can still choose Background (inside one app you pick while you keep using the rest of the PC), Dry-run (shows where it would click and touches nothing) or Guide (explains and points, and never acts) in Settings.
- **Use the model you like.** The first step of the setup connects a brain, and Heffy checks that it answers before you go on. It can be the ChatGPT plan you already pay for, signed in through the Codex app, or OpenRouter, OpenAI, Anthropic, Google Gemini, DeepSeek, Groq or your own OpenAI-compatible server with your own key, or a model running on your PC through Ollama or LM Studio, which needs no key at all.
- **Choose where your voice goes.** In Settings > Voice you can download a speech model once (Parakeet, GigaAM for Russian, Canary or Whisper), and from then on your voice turns into text right on this computer, without the internet. You can also use Groq, AssemblyAI, Deepgram, Gemini or OpenAI with your key, or your own speech server. With a DeepSeek brain and no other speech key, DeepSeek turns your voice into text with the brain's key.
- **Keep it on this PC.** In Settings > Models, Keep it on this PC downloads a small vision model (Qwen3-VL 2B) and a speech model, about 2.2 GB together, and runs it on your own computer, so the screenshots, your voice and your requests never leave it and it works with the internet off. Heffy checks the model's files against pinned SHA-256 hashes at every start, and switches to it only after the model has found the Save button on a sample screenshot. With this choice Heffy asks for no key and offers no cloud speech and no Live mode.
- **Simple commands run without a model.** "Scroll down", "next tab", "zoom in", "click", "press Ctrl+C", "type ...", "open Notepad", "take a screenshot" (it goes to your clipboard) and "label ..." (a note at the pointer) are matched on your PC, in English and ten other languages, and go through the same safety checks as everything else, with no model and no wait. Say or type "what can I say" to see them. After a few of them, type "save last 2 as search" in the panel to keep them as a routine, and run it later with "run search".
- **Hear the answer.** Answers appear on screen. If you turn on spoken replies, Heffy also reads them out with a Windows voice, and pressing the talk shortcut or Esc stops it.
- **Look back.** History shows what you asked and what Heffy did. It records how many characters it typed, never the text itself.

## How it keeps you safe

- **It asks only before what you can't undo.** Deleting, sending or posting, paying, entering a password or card data, changing system settings, installing software, and running a terminal command all wait for your Yes. Paying and passwords always need your own physical click; other questions can be answered by voice. Some steps always ask, even if you turn confirmations off: the shortcuts that close an app, window or tab (Alt+F4, Ctrl+W, Ctrl+F4, Ctrl+Q), anything typed into a terminal, the Run box or Task Manager, and opening a program or script file.
- **You can always stop it.** Press Esc twice and everything stops. In Drive and Dry-run, touching the mouse or the keyboard stops it too.
- **Passwords stay out.** Heffy never reads what is in a password field. Before each screenshot goes out, it checks the screen with Windows UI Automation and paints password fields black. If it can't tell where such a field is, it doesn't send that screenshot at all. It rechecks the window in front every second and the other windows every 5 seconds, so a field that appears between two checks can show until the next one, and fields an app doesn't report to UI Automation aren't covered. If the connection drops while you're speaking, Heffy asks you to say the request again.
- **It keeps away from itself.** Heffy never clicks or types into its own windows, and its own windows are left out of the screenshots unless you allow it in Settings. While a task runs, nobody can change the settings that make Heffy less careful, and that includes the agent itself. Stop the task first, then change them.
- **Your keys stay in Windows.** Provider keys live in Windows Credential Manager and go only to the brain that Heffy starts. They are never written into files or logs. Keep in mind that Credential Manager protects them from other Windows users, not from other programs you run under your own account.
- **No telemetry.** Heffy sends nothing to us. Your screen, your voice and the text of the app you're using go only to the model providers you picked, and with a model and speech model on your own PC nothing leaves the computer at all.

Here is what goes where:

| What | When | To whom |
|---|---|---|
| A screenshot of your screen (or of one app in Background) | Each time the model plans the next step | The model you picked |
| Your voice | While you hold the talk shortcut, or after you say the name | Your speech-to-text provider (OpenAI by default), or nobody if you use a speech model on this PC |
| The names of buttons and fields in the app it works in | Each time the model plans the next step | The model you picked |

If you find a security problem, please report it privately as [SECURITY.md](SECURITY.md) describes.

## Where Heffy keeps things

Settings are in `%APPDATA%\Heffy`. History, the assistant's notes about your apps (kept for 30 days) and logs are in `%LOCALAPPDATA%\Heffy`. The brain keeps its data and downloaded speech models in `%USERPROFILE%\.heffy`. Keys are in Credential Manager under `dev.heffy.app`.

Uninstalling removes the program, the Start menu entry and the **Open Heffy when I sign in** option. Your settings, history and keys stay, in case you install Heffy again. To remove them too, delete the folders above and the entries starting with `dev.heffy.app/` in Control Panel > Credential Manager > Windows Credentials.

When something goes wrong, Settings > About > Export diagnostics saves one zip of redacted facts, settings and logs wherever you choose, and `heffy-cli diagnostics export` does the same from a terminal.

## For the command line

The installer also adds two commands to PATH. `heffy-brain.cmd` starts a brain on your own computer, and `heffy-cli` sends it a request. The brain inside the app only accepts the app, so start a separate one for the command line:

```powershell
heffy-brain.cmd --port 8799
heffy-cli --brain ws://127.0.0.1:8799/v1/session --text "open Notepad"
```

`heffy-cli` runs in Dry-run unless you ask for another mode. The options are in [`clients/windows/README.md`](clients/windows/README.md). The desktop app itself acts on the whole screen by default after the one OK in setup.

`heffy-cli doctor` tells you whether Heffy is ready and what to fix if it isn't, and `heffy-cli doctor --json` prints the same for scripts. `heffy-cli mcp` is Heffy's MCP server for coding agents, and `heffy-cli mcp --print-config --client claude` (or `codex`, `cursor`, `opencode`) prints the entry to add to the agent's config. [`skills/heffy/SKILL.md`](skills/heffy/SKILL.md) walks an agent through all of it.

## How it is put together

![Heffy architecture: the Windows app, the bundled local brain and the Rust clients](docs/assets/heffy-architecture.png)

The Windows app (`heffy.exe`) runs a bundled Python brain on loopback and talks to it over one WebSocket protocol. The Rust client captures the screen, reads UI Automation and executes steps; the brain plans, runs the safety gate and talks to the model and speech providers you choose. Nothing is sent to us.

[ARCHITECTURE.md](ARCHITECTURE.md) has the component, safety-flow and install/update diagrams, both rendered and as Mermaid source. For the app internals see [`clients/windows-app/README.md`](clients/windows-app/README.md) and for the installer [`clients/windows/README.md`](clients/windows/README.md).

## Build it yourself

You need Windows 10 or 11 x64, [Rust](https://rustup.rs) with the MSVC toolchain, the Windows SDK (it provides `rc.exe`, which puts the icon into the exe), and Python 3.13. Speech on your PC and the wake word need Python 3.12 or 3.13, so 3.13 is the safe choice. To build the installer you also need PowerShell 7.

Put Cargo's output in a short folder, because a deep checkout hits Windows' 260-character path limit:

```powershell
git clone https://github.com/arcticloud/heffy
cd heffy
python -m venv .venv
.venv\Scripts\Activate.ps1
pip install -e ".[local-stt]"          # the brain, which the app starts from this environment
$env:CARGO_TARGET_DIR = "C:\ft"
cargo build --locked --manifest-path clients/Cargo.toml -p heffy-app   # crate name still heffy-app; binary is heffy.exe
C:\ft\debug\heffy.exe
```

To build the installer, run `pwsh clients/windows/packaging/build-msi.ps1 -HostPython python`. It builds the file and does nothing else: it doesn't sign, upload or publish anything.

The tests run offline. They use a fake model and never touch your real mouse, keyboard or settings:

```powershell
pip install -e ".[dev]"
pytest
cargo test --locked --manifest-path clients/Cargo.toml -p heffy-app -p heffy-windows
```

How the app is put together is in [`clients/windows-app/README.md`](clients/windows-app/README.md), and how the installer is built is in [`clients/windows/README.md`](clients/windows/README.md). Read [CONTRIBUTING.md](CONTRIBUTING.md) before you send a pull request.

## Sponsors and partners

Heffy is free and open source. If it is useful to you, you can sponsor its development on GitHub Sponsors: https://github.com/sponsors/arcticloud. Heffy is open to sponsors and partners: write to nikpopovai@proton.me.

Heffy is built with [Cloudroom](https://go.cloudroom.dev/ua5012bd06), where its coding agents work in the cloud.

## Licence

MIT, see [LICENSE](LICENSE). The licences of everything the installer ships are in [THIRD-PARTY-NOTICES.txt](clients/windows/packaging/THIRD-PARTY-NOTICES.txt), and the app opens the same file from About > Open-source licences.

Heffy began as a fork of Freefall by Walid Boulanouar (MIT).
