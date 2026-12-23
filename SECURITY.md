# Security

Heffy can see your screen and, once you allow it, control your mouse and keyboard. Treat it like any tool with those powers.

## Reporting a vulnerability

Please report it privately: [open a security advisory](https://github.com/arcticloud/heffy/security/advisories/new) on GitHub, only the maintainers see it. Do not open a public issue for a vulnerability. We aim to reply within 7 days.

## What Heffy sees and sends

- Screenshots of your screen go to the model provider you choose. The decision provider also sees them for risk and verification checks.
- Heffy shares the whole screen by default. Private mode shares only the app you choose. Setup shows what will be shared and with which providers before you accept.
- Before the wake word, what the microphone hears stays on this PC: the name detector listens, and a speech model that runs on this PC checks what sounds close to the name. After the name, an online speech service receives each phrase.
- Crash reports are off by default. Nothing is sent unless you turn them on.
- Nothing else is sent anywhere except the providers you configure and the hosts you choose to download a model from.

Details: [what leaves the computer](docs/security-details.md#what-leaves-the-computer), [what the microphone sends](docs/security-details.md#what-the-microphone-sends), [crash reports](docs/security-details.md#crash-reports).

## What it does without asking and what it asks about

- Opening an app, a folder or a known site runs without a question. Ordinary clicks, typing, scrolling and switching windows do too.
- Heffy asks before deleting, sending or posting, paying, entering passwords or card data, changing system settings, installing software, or running a terminal command.
- It can ask when it cannot tell what a click or keystroke would do.
- It can ask before a web address sends text you did not provide to a site you did not name. File and network-share addresses always ask. Script and data addresses are refused.
- It can ask **Heard: ...** before a request it heard, for example an unfamiliar address while the PC was playing sound.
- Turning confirmations off skips ordinary risk questions for typed and talk-key requests. Command execution, close and quit shortcuts, payment or credential steps marked for a click, and risky steps after the name still ask.

Details: [questions before risky steps](docs/security-details.md#questions-before-risky-steps), [opening apps directly](docs/security-details.md#opening-apps-directly), [commands without a model](docs/security-details.md#commands-without-a-model).

## How to stop it

- Press Esc twice within one second to stop a run and release held keys.
- Moving the mouse or pressing a key also stops a run in Drive and Dry-run.
- Say **Heffy, stop** to stop the running task.
- When screenshots stop, Heffy pauses instead of acting on an old one. The run stops if the hold lasts.
- Every step carries an id and runs once. A step that was already applied is never run again, and an interrupted step is not repeated without a fresh screenshot.

Details: [the stop](docs/security-details.md#the-stop), [password fields](docs/security-details.md#password-fields), [every step runs once](docs/security-details.md#every-step-runs-once).

## Where your keys and history are

- Keys you paste are kept in Windows Credential Manager, not in a file. Heffy reads keys from environment variables at call time.
- Logs record variable names, never key values.
- Settings are in `%APPDATA%\Heffy`. History, planner memory and logs are in `%LOCALAPPDATA%\Heffy`.
- History and memory are pruned to 30 days. History records how many characters were typed, never the text.
- The brain keeps its own data and downloaded speech models in `%USERPROFILE%\.heffy`.
- Uninstalling leaves these, the keys and the settings' protected copy in Credential Manager.

Details: [keys](docs/security-details.md#keys), [Heffy's own windows and files](docs/security-details.md#heffys-own-windows-and-files).

## What it does not protect from

- The protected settings copy and local files are kept from other Windows users, not from other programs running under your own account.
- Fields an app does not report to Accessibility and custom controls are not covered by password hiding.
- Password hiding in Chrome and other Chromium browsers on macOS is best effort.
- A path typed into Windows 11 Explorer's address bar before it opens, recent-file lists and drag and drop are not covered.
- The one-line installer's hash comes from the same release as the installer and is not signed separately. The MSI is not signed yet.
- Other temporary popups may still appear in screenshots.

Details: [password fields](docs/security-details.md#password-fields), [Heffy's own windows and files](docs/security-details.md#heffys-own-windows-and-files), [the installer](docs/security-details.md#the-installer), [dependencies](docs/security-details.md#dependencies).

## For contributors

Follow [rule zero](AGENTS.md) when changing security checks. Get the maintainer's approval before adding friction to an ordinary request.
