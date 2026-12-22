# Troubleshooting

## 1. Heffy does not hear my voice

In Settings → "Voice", choose the microphone you use. If access is blocked, choose "Open Settings" and allow microphone access for desktop apps in Windows.

## 2. Heffy hears me in the wrong language

In Settings → "Voice", set "Language" under "Speech to text" to the language you speak.

## 3. Heffy does not wake when I say its name

In Settings → "Voice", turn on "Listen for the name". If the "Name detector" offers a download, use it. Press "Test the name". If it still misses you, raise "Sensitivity".

## 4. Heffy says no model is connected

Choose "Connect a model" in the panel and follow the steps. If a provider refused your key, check it in Settings → "Models & keys" or choose another provider.

## 5. Heffy shows steps when I want it to act

Choose "Do it" in the panel to use Drive. If you want to use "Background", open Settings → "General", choose "Private: one app" and pick the app under "App to share".

## 6. Windows warns about the installer

The MSI is currently unsigned. [Check the download](getting-started.md#install-heffy) before you open it. If your antivirus reports a detection, review what it found before proceeding.

## 7. An update fails or does not install

Open Settings → "System" → "Updates". Use "Check now" to look for an update or "Repair installation" if it appears. A ready update installs when you quit Heffy or choose "Restart". If Windows denied permission last time, choose "Restart" to try again.

## 8. Heffy uses a lot of CPU or feels slow

"Keep it on this PC" runs the model on your own hardware. If it is too slow, you can choose a cloud model under "Models & keys".

## 9. A confirmation disappears before I answer

Raise "Countdown" in Settings → "General". If the card offers a voice answer, say “yes” or “no” while your PC is quiet. If you use the mouse, wait for the full question to appear before clicking.

## 10. Heffy says another agent is acting on this computer

Stop the task in the other Heffy session, then ask again. If it was a command-line run, stop it from the terminal where you started it.

## Still stuck

To go through setup again, open Settings → "System" and press "Run setup again". Your settings and consent stay in place. Logs in `%LOCALAPPDATA%\Heffy\logs` can show what went wrong. See the [FAQ](faq.md) for common questions.
