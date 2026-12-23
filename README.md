<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="docs/assets/readme/title-phone.webp">
    <img src="docs/assets/readme/title.webp" width="100%" alt="Heffy. Say it, and it clicks. A free voice agent for Windows.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="docs/assets/readme/hero-phone.webp">
    <img src="docs/assets/readme/hero.webp" width="100%" alt="In a moving demo you say “Heffy, find last month's invoices and email them to Anna”. Heffy selects three files, attaches them to a new email and asks “Send the email to Anna?” before it sends.">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi"><img src="docs/assets/readme/btn-get.webp" height="52" alt="Download for Windows"></a>
  <a href="#what-can-it-do"><img src="docs/assets/readme/btn-what.webp" height="52" alt="What can it do?"></a>
  <a href="#is-it-safe"><img src="docs/assets/readme/btn-safe.webp" height="52" alt="Is it safe?"></a>
</p>

<p align="center">
  <strong>You say what you want, or type it, and Heffy clicks and types for you in your Windows apps.</strong><br>
  Heffy is an early version and we are building it in the open. If it gets stuck, please tell us in <a href="https://github.com/arcticloud/heffy/issues">Issues</a>.
</p>

**English** · [Русский](docs/i18n/README.ru.md) · [Español](docs/i18n/README.es.md) · [Português (Brasil)](docs/i18n/README.pt-BR.md) · [Deutsch](docs/i18n/README.de.md) · [Français](docs/i18n/README.fr.md) · [简体中文](docs/i18n/README.zh-CN.md) · [日本語](docs/i18n/README.ja.md) · [한국어](docs/i18n/README.ko.md) · [हिन्दी](docs/i18n/README.hi.md) · [العربية](docs/i18n/README.ar.md)

## What can it do?

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="docs/assets/readme/bento1-phone.webp">
    <img src="docs/assets/readme/bento1.webp" width="100%" alt="Say its name once and keep talking: “Heffy, open Edge”, then “new tab”, then “open Pinterest”. It opens apps and sites by name, for example when you say “Heffy, open the browser”. It presses the button you name, for example “Export as PDF” in a save dialog.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="docs/assets/readme/bento2-phone.webp">
    <img src="docs/assets/readme/bento2.webp" width="100%" alt="In Background mode Heffy adds a chart in Excel while you keep typing in Word. It follows you to the second monitor. Quick commands such as “scroll down” work in 11 languages and run on your PC without a model.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="docs/assets/readme/bento3-phone.webp">
    <img src="docs/assets/readme/bento3.webp" width="100%" alt="Heffy works with models from OpenAI, Claude, Gemini, DeepSeek and OpenRouter, or with Ollama, LM Studio and models on your own PC. You pick one of nine companions, or none.">
  </picture>
</p>

You can find more things to ask in [20 example requests](docs/guide/what-heffy-can-do.md).

## Is it safe?

Heffy does ordinary things right away, such as opening, clicking, scrolling and typing. It stops and asks you first when a step could cost you something:

- deleting, sending or posting,
- paying, or typing a password or card details,
- changing system settings or installing software,
- running a terminal command.

You can often answer out loud. Payments and passwords always need your own click. **Press Esc twice quickly to stop Heffy** at any moment.

Heffy can misread a screen, so check the recipient and the attachments before you say yes to an email. The full rules and the way to report a problem privately are in [SECURITY.md](SECURITY.md).

## What leaves my PC?

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="docs/assets/readme/privacy-phone.webp">
    <img src="docs/assets/readme/privacy.webp" width="100%" alt="Two lists. On your PC stay the listening for its name, your API keys in Windows Credential Manager, quick commands, settings and logs. To the model you picked go your request, screenshots, text in apps, button names and, with cloud speech, your voice.">
  </picture>
</p>

With a cloud model, your request, screenshots, app text and button names go to the provider you chose. If you turn on memory, a summary of recent tasks can go along. A cloud safety checker, if you pick one, also gets the proposed action and a screenshot. Cloud speech sends your audio to the transcription service.

With **Keep it on this PC**, screen analysis, speech and planning stay on your computer after the models download. Your other apps still work as usual, so an email you send still reaches its recipient.

If you want Heffy to see only one window, choose **Private mode: one app**. It blacks out the password fields that Windows points out to it, although some apps do not mark theirs. Your API keys stay in Windows Credential Manager, and crash reports are off until you turn them on. More detail is in [Safety and privacy](docs/guide/safety.md).

## How do I install it?

You need Windows 10 or 11 on a 64-bit PC. Run this line in PowerShell:

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

The [script](scripts/install.ps1) downloads the latest installer, checks its SHA-256 hash and then starts Windows Installer. Python comes inside. You can also download [Heffy-windows-x64.msi](https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi) yourself.

<details>
<summary>Check the MSI by hand</summary>

Download [SHA256SUMS](https://github.com/arcticloud/heffy/releases/latest/download/SHA256SUMS) into the same folder as the MSI and run this there. Open the MSI only if the check prints `OK`.

```powershell
$f = "Heffy-windows-x64.msi"
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

The MSI is not signed yet, so SmartScreen may warn about an unknown publisher. When the hash matches, choose **More info** and then **Run anyway**.

You can also ask the GitHub CLI which workflow built the file:

```powershell
gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml
```

</details>

Heffy also has a separate [macOS app](app/) and a [Linux client preview](clients/README.md#linux-client).

### Try it in a minute

In setup you pick a model, choose **Do it for me** and turn on listening for the name. Then try these:

1. Say **“Heffy, open Notepad.”** Notepad opens without a click from you.
2. Click into the blank note, hold **Ctrl+Space**, say **“type hello”** and let go. The word appears.
3. Hold the same keys and say **“undo”**, and the word is gone.

You can also type a request into Heffy's panel. The [getting started guide](docs/guide/getting-started.md) covers the rest, and [Troubleshooting](docs/guide/troubleshooting.md) helps when something goes wrong.

## Under the hood

The Windows app is written in Rust and starts a Python process on your PC. That process plans each step with the model you chose and checks the step before the app clicks or types. You can also set Heffy up from your coding agent through its [CLI and MCP server](skills/heffy/SKILL.md).

<details>
<summary>How the parts connect, and how updates are checked</summary>

```mermaid
flowchart TD
  W[Windows app] --> C[Rust client core]
  C <--> B[Local Python brain]
  C <--> I[Windows capture and input]
  L[Rust CLI clients] <--> B
  B <--> M[Local models]
  B <-->|If selected| P[Cloud model and speech providers]
```

The two processes talk over a local WebSocket at `/v1/session`. Heffy checks for updates once a day if you leave that on. Before it installs one, it verifies a signed manifest, the version and the SHA-256 hash of the download. An update that fails a check is not installed. The details are in [releasing updates](docs/releasing-updates.md).

[Windows app](clients/windows-app/README.md) · [Rust clients](clients/README.md) · [Python brain](src/heffy/) · [Protocol](protocol/)

</details>

## Build it from source

On Windows x64, install Python 3.13, Rust with the MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. Use a folder with a short path and run:

```powershell
git clone https://github.com/arcticloud/heffy.git
cd heffy
python -m venv .venv
.\.venv\Scripts\Activate.ps1
python -m pip install -e ".[local-stt]"
$env:CARGO_TARGET_DIR = Join-Path $PWD "target"
cargo build --locked --manifest-path clients/Cargo.toml -p heffy-app
.\target\debug\heffy.exe
```

[Build the MSI](clients/windows/README.md) explains the installer. To send a fix or an idea, start with [CONTRIBUTING.md](CONTRIBUTING.md).

## Sponsors and partners

Heffy is free. If it is useful to you, you can [sponsor it on GitHub](https://github.com/sponsors/arcticloud). Companies that want to become sponsors or partners can write to nikpopovai@proton.me.

<a href="https://go.cloudroom.dev/ua5012bd06"><img src="docs/assets/readme/cloudroom.png" width="40" height="40" align="left" alt="Cloudroom logo"></a> **Built with [Cloudroom](https://go.cloudroom.dev/ua5012bd06).** The agents that write Heffy's code run in Cloudroom, which gives you open-source cloud agents with any model, any harness and any subscription.
<br clear="left">

Thanks to [Walid Boulanouar](https://github.com/walidboulanouar) and the contributors who built the original project.

## Licence

[MIT](LICENSE) · [Third-party notices](clients/windows/packaging/THIRD-PARTY-NOTICES.txt)

Heffy began as a fork of Freefall by Walid Boulanouar (MIT).
