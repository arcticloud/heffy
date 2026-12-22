<h1 align="center">
  <img src="docs/assets/heffy-hero.png" width="100%" alt="Heffy. You talk. Heffy clicks.">
</h1>

<p align="center">
  <strong>Say or type a request. Heffy clicks and types for you in Windows apps.</strong>
</p>

<p align="center">
  <a href="https://github.com/arcticloud/heffy/actions/workflows/ci.yml"><img src="https://github.com/arcticloud/heffy/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-7286ff" alt="MIT licence"></a>
  <a href="#how-do-i-install-it"><img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20preview-7286ff" alt="Windows, macOS, Linux preview"></a>
  <a href="https://github.com/arcticloud/heffy/releases/latest"><img src="https://img.shields.io/github/v/release/arcticloud/heffy?label=latest%20release" alt="Latest release"></a>
</p>

<p align="center">
  <a href="#how-do-i-install-it"><strong>Install</strong></a> ·
  <a href="#try-it-in-a-minute">Try it</a> ·
  <a href="#is-it-safe">Safety</a> ·
  <a href="#what-leaves-my-pc">Privacy</a>
</p>

<details>
<summary>View the invoice demo as a still image</summary>

![Heffy’s paper plane beside a folder of invoices](docs/assets/heffy-product.png)

</details>

![Heffy selects three invoices, attaches them to an email to Anna and waits for approval](docs/assets/heffy-demo.gif)

<p align="center"><em>In this 10-second illustration, Heffy attaches three invoices and asks before sending the email.</em></p>

**English** · [Русский](docs/i18n/README.ru.md) · [Español](docs/i18n/README.es.md) · [Português (Brasil)](docs/i18n/README.pt-BR.md) · [Deutsch](docs/i18n/README.de.md) · [Français](docs/i18n/README.fr.md) · [简体中文](docs/i18n/README.zh-CN.md) · [日本語](docs/i18n/README.ja.md) · [한국어](docs/i18n/README.ko.md) · [हिन्दी](docs/i18n/README.hi.md) · [العربية](docs/i18n/README.ar.md)

> **Heffy is early, and we are building it in the open.** Simple requests like opening an app work today, but longer tasks still trip it up, and it is not always fast. Try it, tell us in [Issues](https://github.com/arcticloud/heffy/issues) where it got stuck, and let’s make it better together.

<a href="https://go.cloudroom.dev/ua5012bd06"><img src="docs/assets/cloudroom.png" width="40" height="40" align="left" alt="Cloudroom logo"></a> **Built with [Cloudroom](https://go.cloudroom.dev/ua5012bd06).** The agents that write Heffy’s code run in Cloudroom: open-source cloud agents with any model, any harness and any subscription.
<br clear="left">

## How does it work?

<p align="center">
  <a href="docs/assets/drawn/how-it-works.webp"><img src="docs/assets/drawn/how-it-works.webp" width="100%" alt="You ask, Heffy clicks, and it asks before Send. A person on a sofa asks, the Heffy paper plane clicks on a laptop, and then holds up a Send button with a question mark above it."></a>
</p>

<details>
<summary>Follow the steps in a flowchart</summary>

```mermaid
flowchart TD
  R["1. Say or type a request"] --> S["2. Read the screenshot and available buttons"]
  S --> P["3. The model plans the next step"]
  P --> G{"4. Is the step safe?"}
  G -->|Yes| A["5. Click or type and check the result"]
  G -->|Risky| Q{"Do you approve?"}
  G -->|Blocked| X[Skip this step]
  Q -->|Yes| A
  Q -->|No or timeout| X
  A -->|More to do| S
  A -->|Complete| D[Done]
```

</details>

For the invoice request, Heffy looks at a screenshot and any button names the app provides. The model might suggest clicking **Attach**. Heffy checks the step, clicks and looks for the file picker. When it recognizes **Send**, it asks for your approval.

Short commands can skip the model. Type `scroll down` or `next tab` in the panel. Heffy recognizes those commands on your PC and still checks the action.

## What can it do?

<table>
  <tr>
    <td width="50%" valign="top" align="center">
      <img src="docs/assets/drawn/voice.webp" width="144" height="144" alt="Heffy listening with a hand cupped to its ear"><br>
      <strong>Open an app by voice</strong><br>
      Turn on the wake word and say “Heffy, open Notepad.” Heffy listens for its name on your PC.
    </td>
    <td width="50%" valign="top" align="center">
      <img src="docs/assets/drawn/background.webp" width="144" height="144" alt="Heffy peeking out from the corner of a laptop screen while you work elsewhere"><br>
      <strong>Work in the background</strong><br>
      In Background mode, Heffy can click and type in one supported app while you use your mouse elsewhere.
    </td>
  </tr>
  <tr>
    <td valign="top" align="center">
      <img src="docs/assets/drawn/safety.webp" width="144" height="144" alt="Heffy raising one hand to stop while the other holds out a blank button"><br>
      <strong>Draft a reply</strong><br>
      Open an email and ask for a short reply. Review the draft before you approve sending it.
    </td>
    <td valign="top" align="center">
      <img src="docs/assets/drawn/offline.webp" width="144" height="144" alt="Heffy holding a padlock to keep everything on this PC"><br>
      <strong>Work offline</strong><br>
      Choose <strong>Keep it on this PC</strong> to download the vision and speech models. You can then work offline without an API key.
    </td>
  </tr>
</table>

[See 20 example requests](docs/guide/what-heffy-can-do.md)

## Is it safe?

**Press Esc twice quickly to stop Heffy.** In Drive mode, you can also interrupt active input by moving your mouse or pressing a key.

- **Ordinary steps run right away.** Heffy can scroll or type plain text without asking.
- **Risky steps need approval.** By default, Heffy asks when it recognizes a send, delete, payment or password action. It also asks before running a terminal command or using a shortcut like `Alt+F4`.
- **You can answer by voice when offered.** Payment and password prompts require a click. If you decline or the prompt times out, the step does not run.
- **Heffy tracks completed clicks.** If a completed step arrives again with the same IDs, Heffy reports success without clicking twice. If the outcome is unclear, it checks a fresh screenshot.

Heffy can misread a control. Check the recipient and attachments before you approve an email.

[Security details and private reporting](SECURITY.md)

## What leaves my PC?

<p align="center">
  <a href="docs/assets/drawn/privacy.webp"><img src="docs/assets/drawn/privacy.webp" width="100%" alt="Heffy holds a laptop that stays on your PC, and only the task goes out as a small page flying to a cloud. Offline: nothing leaves."></a>
</p>

**Cloud models** can receive your request, screenshots, app text and button names. Screenshots can show the contents of open files. If you turn on memory, Heffy can include a summary of recent tasks. If you choose a cloud safety checker, it can also receive the proposed action and a screenshot.

**Cloud speech** sends your audio to the transcription service. Use local speech to keep your voice on your PC.

**Offline mode** keeps screen analysis, speech and planning on your PC after the models download. Other apps can still send data. For example, emailing an invoice sends the file to the recipient.

Choose **Private mode: one app** to share only the selected app. Heffy masks password fields that Windows identifies. Some apps omit fields, and new fields can appear between scans.

Windows Credential Manager stores your API keys. Heffy uses each key to authenticate with its provider. Crash reports are off by default.

[Where Heffy stores data](docs/guide/getting-started.md#where-heffy-keeps-things)

## How do I install it?

On **Windows 10 or 11 (x64)**, run this in PowerShell. The [install script](scripts/install.ps1) downloads the latest MSI and checks its SHA-256 hash before starting Windows Installer. The MSI includes Python.

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

To install manually, download [Heffy-windows-x64.msi](https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi) and [SHA256SUMS](https://github.com/arcticloud/heffy/releases/latest/download/SHA256SUMS) into the same folder. Check the MSI before you open it.

<details>
<summary>Verify the MSI in PowerShell</summary>

Run this in the folder with both files. Open the MSI only if the check prints `OK`.

```powershell
$f = "Heffy-windows-x64.msi"
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

Both files come from the same release. You can also use the GitHub CLI to verify which workflow built the MSI.

```powershell
gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml
```

</details>

<!-- REAL-SCREENSHOT: install -->

For other platforms, see the [macOS app](app/) and [Linux client preview](clients/README.md#linux-client). Check [Releases](https://github.com/arcticloud/heffy/releases) for available builds.

### Try it in a minute

During setup, choose a model and review what it can see. Select **Do it for me** to let Heffy use your mouse and keyboard in Drive mode. Turn on the wake word for the first example.

1. **“Heffy, open Notepad.”** On a quiet PC, Notepad opens without a click or a follow-up question.
2. **“Type hello.”** With the cursor in a blank note, hold **Ctrl+Space**, say the request and release the keys. You should see `hello`.
3. **“Undo.”** Use the same talk shortcut. Heffy presses **Ctrl+Z** to remove the word.

On Windows, you say the name once and then keep talking. Say “Heffy, open Edge,” then “new tab,” then “open Pinterest.” Heffy does each request as soon as it hears it. It stops listening after 30 seconds of silence, and you can change that time in Settings.

<!-- REAL-SCREENSHOT: notepad-hello -->

You can also type the requests in Heffy’s panel. The default talk shortcut for Chinese, Japanese and Korean keyboard layouts is **Ctrl+Shift+Space**.

[Getting started](docs/guide/getting-started.md) · [Troubleshooting](docs/guide/troubleshooting.md) · [CLI and MCP setup](skills/heffy/SKILL.md)

## What runs under the hood?

![The app sees and clicks on a laptop, the Heffy brain checks each step, and your model sits in the cloud. The app and the brain are marked as on your PC.](docs/assets/drawn/architecture.webp)

The Windows app starts a bundled Python process on your PC. The Rust client and Python brain communicate over a local WebSocket at `/v1/session`.

<details>
<summary>See how the clients and models connect</summary>

```mermaid
flowchart TD
  W[Windows app] --> C[Rust client core]
  C <--> B[Local Python brain]
  C <--> I[Windows capture and input]
  L[Rust CLI clients] <--> B
  B <--> M[Local models]
  B <-->|If selected| P[Cloud model and speech providers]
```

</details>

[Windows app](clients/windows-app/README.md) · [Rust clients](clients/README.md) · [Python brain](src/heffy/) · [Protocol](protocol/)

## How do Windows updates work?

Check for updates in **Settings → About**. Once Heffy verifies an update, it waits until you quit or choose **Restart**.

<p align="center">
  <a href="docs/assets/drawn/installer-checks.webp"><img src="docs/assets/drawn/installer-checks.webp" width="100%" alt="Heffy goes from Signed to Checked, with a magnifying glass over a package, to Installed. If the check fails, nothing installs."></a>
</p>

<details>
<summary>See the update checks in order</summary>

```mermaid
flowchart TD
  R[GitHub release] --> M[Verify the Ed25519 signature on the manifest]
  M --> V[Check for a newer version]
  V --> I[Download the MSI and check its size and SHA-256]
  I --> W[Wait for Quit or Restart]
  W --> C[Verify again and check the MSI version]
  C -->|Checks pass| U[Run Windows Installer]
```

</details>

[How maintainers sign updates](docs/releasing-updates.md)

## How do I build it from source?

Use a short checkout path on Windows x64. Install Python 3.13, Rust with the MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. Run these commands in PowerShell.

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

[Build the MSI](clients/windows/README.md) · [Contribute](CONTRIBUTING.md) · [Sponsor Heffy](https://github.com/sponsors/arcticloud)

## Sponsors and partners

Heffy is free and open source. If it is useful to you, you can sponsor its development on GitHub Sponsors: https://github.com/sponsors/arcticloud. Heffy is open to sponsors and partners: write to nikpopovai@proton.me.

Heffy is built with [Cloudroom](https://go.cloudroom.dev/ua5012bd06), where its coding agents work in the cloud.

Thanks to [Walid Boulanouar](https://github.com/walidboulanouar) and the contributors who built the original project.

## Licence

[MIT](LICENSE) · [Third-party notices](clients/windows/packaging/THIRD-PARTY-NOTICES.txt)

Heffy began as a fork of Freefall by Walid Boulanouar (MIT).
