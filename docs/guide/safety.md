# Safety and privacy

Heffy can see your screen and use your mouse and keyboard. See [SECURITY.md](../../SECURITY.md) for technical details.

## What runs at once

Opening apps, folders or ordinary links, scrolling, switching windows, clicking and typing ordinary text run without approval. This applies to requests you say after the name, speak with the talk keys or type. A click can go ahead even when Windows gives Heffy no name for the spot.

Heffy handles one acting task at a time. You can keep talking during a conversation. Heffy hides its own windows from the model's screenshots by default. Some settings can only be changed after the task ends.

## What asks, and why

- Heffy asks before deleting, sending or posting, paying, entering a password or card details, changing system settings, installing software or running a terminal command. Opening a page in Windows Settings is an ordinary request.
- A plain request to close a tab or window can run at once. Heffy can ask when a step would use `Ctrl+W`, `Ctrl+F4`, `Alt+F4` or `Ctrl+Q` without a clear request to close, or when closing could discard work.
- A click with an unclear target can still ask if the context suggests it might send something, run a command or change a setting.
- Opening an ordinary site by address follows the same rules whether you speak or type. Heffy can ask if a web address would send extra text to a site you did not name. That check also applies when Heffy follows an address from the browser's address bar. It asks before opening a file or network share address and refuses script and data addresses.

Some checks, including running commands and opening file or share addresses, still ask when ordinary confirmations are off.

## What needs a click

Say “yes” or “no” when the question offers a voice answer and your PC is quiet. Payments, passwords, card details and questions with a long text to read require a click. Use your mouse to choose "Allow" or "Don’t send" after the question appears in full.

If the time runs out, the step is declined. The default is 12 seconds. Change it under Settings → "General" → "Countdown".

## How to stop Heffy

Press `Esc` twice quickly, choose "Stop" in the panel or the tray, or say `Heffy, stop` with wake listening on. In Drive, you can also move the mouse or use the keyboard to take over.

If Heffy cannot capture the screen safely, it pauses clicks and keystrokes until capture works again.

## Where keys live

API keys live in Windows Credential Manager under `dev.heffy.app`. Heffy checks a key before saving it and uses it with the matching provider. A protected copy of safety settings takes precedence when Heffy starts. Windows also protects your saved routines.

## What stays on your PC, and what goes out

The name detector runs locally. It keeps only a short audio buffer before it hears the name. Settings, history and logs stay on your PC. History can include request titles and answers. It records typed actions by character count.

When you say a command in your own words, Heffy remembers those words on this PC, so that next time it acts at once. It does this only while Memory is on, and clearing Memory deletes them.

Depending on the providers you choose, your voice, requests, screenshots and the names of controls can leave the PC. "Keep it on this PC" runs the vision and speech models locally after downloading them. Update checks and model downloads contact their hosts.

Heffy blacks out password fields Windows identifies through UI Automation. If it cannot safely check the focused field, it holds the screenshot. Custom fields may be missed, and a new password field in an unchanged background window can show until the next scan. That is usually within five seconds, and within half a minute for an app that answers slowly.

Heffy sends no telemetry to its makers by default. Crash reports are off unless you turn them on. They contain version and crash details with personal data removed. "Keep it on this PC" keeps crash reports local even if you opt in.
