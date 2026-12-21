# Windows test stand

This guide shows a contributor how to test Heffy on a clean Windows 11 machine without touching the owner's daily computer. A test stand is a machine or virtual machine that you can wipe or restore from a snapshot after every run. Keep one clean snapshot before installing Heffy, and take a new snapshot for every experiment you want to repeat.

## Pick the cheapest option that tests what you need

- **GitHub Actions Windows runner.** The existing CI workflows build the installer, run the Python tests, run the Rust client tests, run the desktop end to end fixture tests, and install and remove the MSI once. Use this for build, unit and offline tests. It cannot tell you how SmartScreen, the UAC prompt, a real microphone, real speakers, or a second monitor feel to a person.
- **Windows 11 virtual machine with Hyper-V or VMware and snapshots.** This is the best choice for a complete test pass. It can test the installer UI, UAC, SmartScreen, WebView2 windows, the tray icon, the Start menu and desktop shortcuts, screen capture, multiple monitors, audio playback, and a virtual microphone. Restore a snapshot when a test leaves settings, keys or files behind. A VM can test real audio and microphone only when you pass through a host microphone or enable the VM's audio device in both directions.
- **Cheap Windows VPS or RDP desktop.** Use this for installer and UAC basics, registry and PATH checks, and simple headless tests. It usually cannot test a real microphone or speakers, and it may not show SmartScreen the same way as a desktop. Some providers give only one virtual display, so multi monitor behaviour needs another option.

Tests that need real audio, microphone or GPU hardware are marked **needs real hardware** below. Everything else can run headless on a runner or a VM.

## Prepare a clean Windows 11 VM

1. On a Windows host with Hyper-V, open **Turn Windows features on or off**, enable **Hyper-V** and the management tools, and restart the host. In VMware, create a new Windows 11 virtual machine instead.
2. Download a Windows 11 x64 ISO from Microsoft. In Hyper-V, use **New > Virtual Machine**, choose **Generation 2**, give it at least 4 GB of memory and 60 GB of disk, create a virtual switch with a network connection, and attach the ISO. Enable the virtual TPM and Secure Boot for Windows 11.
3. Install Windows 11 with a local administrator account that is only for testing. Do not sign in with the owner's Microsoft account and do not copy any owner files into the VM.
4. Install Windows updates once, then install PowerShell 7. The Microsoft way is `winget install --id Microsoft.PowerShell --source winget`, or download the PowerShell 7 MSI from its GitHub release and install it. Check that `pwsh --version` works in a new terminal.
5. Take a snapshot called `clean-windows-11` before installing Heffy. Shut the VM down cleanly before reverting to it, or use the hypervisor's revert command while it is off.

A cloud VM follows the same idea. Create a fresh Windows 11 instance, install PowerShell 7, take a snapshot in the provider's console, and connect with RDP for the GUI steps.

## Get the MSI for the current stand

There is no published GitHub release and no `v*` tag in the repository yet (`gh release view` returns release not found and `git tag` is empty). The `/releases/latest/download/...` URL and a plain `-Download` without a tag do not work today. Use one of the paths below, and record the SHA-256 of the exact MSI you install.

### Build the MSI locally (works today)

Run this on a Windows x64 build machine with the tools `clients/windows/packaging/build-msi.ps1` expects: Python 3.13 on the host with pip, the pinned Rust toolchain, Visual Studio C++ build tools with `dumpbin`, and the Windows SDK with `rc.exe`. See the comment at the top of the script for details.

```powershell
pwsh -NoProfile -File clients\windows\packaging\build-msi.ps1 -HostPython python
$msi = "clients\windows\packaging\out\Heffy-0.2.4-x64.msi"
$msi = (Resolve-Path -LiteralPath $msi).Path
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $msi).Hash
$hash | Set-Content -LiteralPath "$msi.sha256"
Copy-Item -LiteralPath $msi -Destination "$env:TEMP\Heffy-0.2.4-x64.msi"
Copy-Item -LiteralPath "$msi.sha256" -Destination "$env:TEMP\Heffy-0.2.4-x64.sha256"
```

Copy the MSI and the recorded `.sha256` file to the test VM. Keep the printed hash as the build side record. The script builds a file and does not publish or upload it. Never recompute the expected hash only from the copy on the destination VM.

### Use a tagged release CI artifact (when a tag exists)

The `Release` workflow runs on a `v*` tag. Its `msi` job uploads the `release-msi` artifact with `Heffy-windows-x64.msi` (kept 7 days), runs `check-msi.ps1`, and the draft release adds `SHA256SUMS`. Download the artifact from the GitHub Actions run and record the `sha256 ...` line printed by `build-msi.ps1` in that run's `Build the MSI` step, or use the published `SHA256SUMS` when it exists. The ordinary `msi` job on pull requests builds and tests the MSI but does not upload an artifact.

### Use a tagged GitHub release (when one is published)

When a tag and release exist, pass the tag explicitly. The tag path is `https://github.com/arcticloud/heffy/releases/download/<tag>/Heffy-windows-x64.msi`, with `SHA256SUMS` in the same folder. This is the only network request the smoke script can make:

```powershell
pwsh -NoProfile -File scripts\windows\smoke.ps1 -Download -ReleaseTag v0.2.4
```

## Verify and install the MSI only

The smoke script has an install-only mode so a fresh VM can install, finish onboarding, and then run the separate smoke pass. With `-MsiPath`, verify the MSI against `-ExpectedSha256` or a matching `SHA256SUMS` file next to it:

```powershell
$msi = "$env:TEMP\Heffy-0.2.4-x64.msi"
$expected = (Get-Content -Raw -LiteralPath "$env:TEMP\Heffy-0.2.4-x64.sha256").Trim()
pwsh -NoProfile -File scripts\windows\smoke.ps1 -MsiPath $msi -ExpectedSha256 $expected
```

Pass the hash recorded on the build or artifact side, or use the published `SHA256SUMS`; do not derive `-ExpectedSha256` from the MSI copy on the VM after transfer, because a changed copy would then pass.

With a published tag, `-Download -ReleaseTag v0.2.4` downloads `Heffy-windows-x64.msi` and `SHA256SUMS` from that tagged release, checks the hash, installs when Heffy is absent, and exits. It does not run doctor or check logs. If Heffy is already installed, it verifies the MSI only.

You can also install by double clicking the MSI and clicking through the normal installer pages. Windows asks for administrator rights once. If SmartScreen appears on the fresh VM, record the exact warning and, if possible, take a screenshot. Continue only when the MSI is a verified artifact whose SHA-256 matches your recorded build hash or the release's `SHA256SUMS`; in that disposable test stand, click **More info** then **Run anyway**. If the hash or source is unknown, stop and record the warning instead of clicking past it. For a silent install from an administrator PowerShell window:

```powershell
$msi = "$env:TEMP\Heffy-0.2.4-x64.msi"
$log = "$env:TEMP\heffy-install.log"
Start-Process msiexec.exe -Wait -ArgumentList @("/i", "`"$msi`"", "/qn", "/norestart", "/l*v", "`"$log`"")
```

## Finish onboarding and prepare the offline run

Do all downloads while the network is still connected, then disconnect before the launched-app check. The smoke run requires this offline setup so the default `heffy-cli doctor` path cannot ask the brain to refresh a remote provider check.

1. Open Heffy from the Start menu or the desktop shortcut. The onboarding window opens and the tray icon appears.
2. On the Brain step, click **Try the demo model**, then click **Continue**. The Demo model is `fake:demo`, uses no API key, and is the only supported model for the offline stand check.
3. On the Share and access step, read what leaves the computer, choose **Whole screen** or **Private mode**, click **I understand**, and allow microphone access if Windows asks.
4. On the Voice and mode step, choose **Do it for me** or **Only show me**. Finish downloads here, while online: either let the 61 MB wake word name detector download finish before leaving the step, or uncheck listening / open **Advanced** and choose **No, I'll hold** before leaving the step. If you want an on-device speech model, download it here too. Clicking **Try your voice** and saying "Heffy" **needs real hardware**.
5. On the Ready step, pick a companion if you want one, optionally click **Show me** for the practice run, then click **Finish**. Closing the app is not required; the smoke script stops and restarts it.
6. Quit any other app that may use the network. Disconnect the VM's network adapter (Windows Settings > Network & internet, or in an administrator PowerShell window `Disable-NetAdapter -Name "<adapter name>"`). Keep the network disconnected until the smoke pass ends.

Do not download anything during the offline run. If the wake word box stayed checked, its detector must already be on disk. The local MSI or release artifact, the MSI hash, and PowerShell 7 are already on the machine.

## Manual smoke path: separate Demo, typed and voice checks

Start Heffy from the Start menu if it is not already running. Do these checks once on the base build before you run the smoke script. They are separate on purpose: the Demo model is scripted and only shows a dry-run plan, a typed `open` uses the built-in launch step with no model, and voice has its own confirmation rules.

1. **Demo model check (scripted, dry run only).** In the panel, type `summarize this screen` and press Enter. The Demo model gives a scripted example: the panel shows dry-run plan lines such as `This is a dry run. I plan every click and key, and post nothing.` and ends with `dry run finished, nothing was sent to your apps`. It does not click or type into a real app and does not prove that a real model works. Watch it move to **Done** without Notepad opening.
2. **Typed launch check (no model).** In the panel, type `open Notepad` and press Enter. This is the built-in launch step, so it opens Notepad for real even when **Only show me** is selected and the Demo model is active. Expect no confirmation question: the panel shows an opened line such as `Opened Notepad` (and `Work in Notepad` when offered), and the task reaches **Done**. Notepad opens.
3. **Talk key voice check (needs real hardware).** Hold Ctrl+Space and say "open Notepad", then release. On the 0.2.4 direct-launch contract this starts without a confirmation card; if a `Heard: open Notepad` card appears first, click **Yes** with the real mouse. While a question waits, the panel shows **Asking**. After approval or a direct start, Notepad opens and the task reaches **Done**.
4. **Wake word voice check (needs real hardware).** If wake listening is on, say "Heffy, open Notepad". Expect a `Heard: open Notepad` question when the PC was playing sound or the app cannot tell whether it was, with text such as `(this computer was playing sound)`. Click **Yes** with the real mouse. In a quiet room the 0.2.4 direct contract may start it without a question, but do not expect zero questions: `SECURITY.md` says the wake launch step can ask even for open. After Yes or a direct start, Notepad opens and the task reaches **Done**.
5. Open `%LOCALAPPDATA%\Heffy\logs\app.log` and `brain.log` and check that the manual tasks reached done and there are no `ERROR` lines from this run.

Run `pwsh -NoProfile -File scripts\windows\smoke.ps1 -Uninstall` after this path to check the checker and then the cleanup in one pass.

## Run the smoke script offline

The script is `scripts/windows/smoke.ps1` and it needs PowerShell 7. First print the steps without changing anything:

```powershell
pwsh -NoProfile -File scripts\windows\smoke.ps1 -DryRun
```

Then run the real check on the onboarded machine with the network disconnected:

```powershell
pwsh -NoProfile -File scripts\windows\smoke.ps1
```

The script enforces the offline setup and defines the tested run boundary:

- It checks that Apps and features has one Heffy entry with an installed version, that `heffy.exe` and `heffy-cli.exe` exist in the install folder, and that `bin` is on machine PATH.
- It reads `%APPDATA%\Heffy\settings.json` and requires the provider to start with `fake:`. This is the offline enforcement: with the Demo model, `heffy-cli doctor` reports the model ready without asking the brain to run a remote provider model-list check. If a hosted model is selected, the script fails before doctor. It never reads API keys or Credential Manager.
- It always checks that no non-loopback network interface is available on the prepared offline test stand. There is no bypass switch, so the started app cannot quietly use an automatic update check. Finish all downloads before disconnecting the network adapter.
- It stops any running installed Heffy process and its installed brain, waits until they are gone, then records the byte length and SHA-256 of every `.log` file in `%LOCALAPPDATA%\Heffy\logs`. That is the run boundary. It then starts a fresh `heffy.exe` from the install folder.
- It runs `heffy-cli doctor` until it exits 0. On Windows the installed CLI runs the brain's `doctor --json` path against the running app. If doctor fails, the script prints its output and exits with a non zero code.
- It reads only bytes written after the run boundary, requires at least one new non-empty log line from this fresh run, and fails on any new `ERROR` line. Old lines from an earlier run do not fail the check. The script fails instead of passing if the fresh run wrote no lines at all. If startup rotates `app.log` to `app.1.log` or `brain.log` to `brain.1.log`, the check matches the old content by hash and skips it, while still reading all new lines before and after the rotation.

The script itself does not use the network unless you pass `-Download`. With the adapter disconnected, the Demo model selected, and all downloads finished first, the check run makes no network request; loopback traffic between the app and its brain stays local. Run the real check only on the prepared offline test stand. If `settings.json` has a non-Demo provider, doctor may ask the brain to refresh the remote provider check.

To check that uninstall removes the install and its shortcuts, pass `-Uninstall`:

```powershell
pwsh -NoProfile -File scripts\windows\smoke.ps1 -Uninstall
```

This runs the normal checks first, then uninstalls Heffy and checks that the install folder, Start menu shortcut, desktop shortcut, machine PATH entry, sign in value and saved installer choices are gone. User data under the profile, such as settings, history and logs, stays by design. Restore the clean snapshot if you want a completely empty machine.

## Where files and logs live

- Install folder: `%ProgramFiles%\Heffy`, with programs in `%ProgramFiles%\Heffy\bin` and the bundled brain in `%ProgramFiles%\Heffy\brain`.
- App log: `%LOCALAPPDATA%\Heffy\logs\app.log`, rotated to `app.1.log` when it grows past 5 MB.
- Brain log: `%LOCALAPPDATA%\Heffy\logs\brain.log`, rotated to `brain.1.log`. Key values in both logs are replaced with `[redacted]`.
- Settings: `%APPDATA%\Heffy\settings.json`. The protected copy of the safety settings and the provider API keys live in Windows Credential Manager under the service `dev.heffy.app`.
- Local data: `%LOCALAPPDATA%\Heffy\history.json`, `memory.json`, `updates` and the WebView2 profile.
- Brain data and downloaded local models: `%USERPROFILE%\.heffy`.
- Installer check log: the path you passed to `/l*v`. The smoke script writes its own installer log under `%TEMP%`.

The tested run boundary is explicit: the script stops old installed Heffy processes, records each log file's length and hash, starts a fresh `heffy.exe`, runs doctor, and checks only bytes after that boundary. It handles `app.log` and `brain.log` rotating to `.1.log` when the new process starts or while it runs. A run with no new log bytes fails, so an already-running process cannot make the check pass silently.

## Test an upgrade if you changed packaging

Install the older MSI first, finish onboarding, then install the newer MSI over it with `/passive` or by double clicking it. Check that Apps and features shows the new version, the saved installer choices and the sign in choice are kept, and Heffy still starts. Uninstall after the check and confirm the files are gone.

## Reset the VM after a run

The fastest reset is the clean snapshot. Shut down the VM cleanly, open Hyper-V Manager, and choose **Revert** on the `clean-windows-11` checkpoint, or restore the snapshot in VMware or your cloud provider. Start the VM again and you have a new clean machine. Take a fresh snapshot before the next test if you want to keep a mid test state.

If you cannot restore a snapshot, uninstall Heffy first, then remove these leftovers in an administrator PowerShell window:

```powershell
$msi = "$env:TEMP\Heffy-0.2.4-x64.msi"
if (Test-Path $msi) { Start-Process msiexec.exe -Wait -ArgumentList @("/x", "`"$msi`"", "/qn", "/norestart") }
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue "$env:APPDATA\Heffy"
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue "$env:LOCALAPPDATA\Heffy"
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue (Join-Path $env:USERPROFILE ".heffy")
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue "HKCU:\Software\Heffy"
Remove-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "Heffy" -ErrorAction SilentlyContinue
```

Delete any saved provider keys from Credential Manager under `dev.heffy.app` if you entered one, then remove the temporary release folder and reconnect the network adapter. Never reuse a VM snapshot that contains the owner's real keys or files for another person's test run.

## Headless checks and CI

The Windows GitHub Actions job already runs the headless subset: Python tests, Rust client tests, the desktop fixture tests, and one MSI install, check and uninstall. A contributor can also run `pwsh -NoProfile -File scripts\windows\smoke.ps1 -DryRun` on any runner with PowerShell 7, because it only prints the steps. The full smoke script needs a real Windows machine with the app installed and onboarded, so it is a stand check rather than a Linux check. The representative log-slice test runs on any machine with PowerShell 7.

Tests marked **needs real hardware** are the microphone and wake word checks, spoken replies and audio playback, multi monitor capture, and any GPU or WebView2 visual check. Screen capture, UIA and input fixture tests, installer checks, registry checks, PATH checks and uninstall checks do not need physical audio hardware.
