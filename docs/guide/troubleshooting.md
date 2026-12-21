# Troubleshooting

These are the ten problems people are most likely to hit on Windows. Each one has one fix to try first. If you still need help, you can check the logs in `%LOCALAPPDATA%\Heffy\logs` before you ask for support.

## 1. Heffy does not hear my voice

Open Settings, choose "Voice", and pick the microphone you actually use in "Microphone". If "Microphone access" says Blocked, press "Open Settings" and turn on microphone access for desktop apps in Windows. Then press "Try your voice" or "Test the name" to check that Heffy hears you.

## 2. Heffy hears me in the wrong language

Open Settings, choose "Voice", and set "Language" under "Speech to text" to the language you speak. If you use a speech model on this PC, the page also suggests the model that works best for that language.

## 3. Heffy does not wake when I say its name

Open Settings, choose "Voice", and make sure "Listen for the name" is on. If the "Name detector" row has a "Download" button, press it. Then press "Test the name", say the name, and set "Sensitivity" to "High" if the detector still misses you.

## 4. Heffy says no model is connected

Open the panel and press "Connect a model", then follow the steps to connect your model or paste a working key. If a key was refused, paste a new key in Settings under "Models & keys" and press "Save key". After the model connects, Heffy starts listening again.

## 5. Heffy only opens apps and shows steps instead of acting inside them

Open Settings, choose "General", set "Share" to "Private: one app", and pick the app you want Heffy to work in under "App to share". In Background mode Heffy only acts inside the one app you share. After Heffy opens an app for you, you can also click the button that starts with "Work in" in the panel instead.

## 6. Windows SmartScreen or my antivirus warns about the installer

The MSI is not code-signed yet. Check the file against `SHA256SUMS` from the same release first. If the hash matches and SmartScreen says it protected your PC because the publisher is unknown, choose **More info** and then **Run anyway**. That is a publisher warning for the unsigned, hash-checked MSI, not an antivirus detection. If your antivirus reports the file as a detection, read what it detected and decide whether to allow that file in your antivirus or wait for a signed release; do not turn off your antivirus protection just to install Heffy.

## 7. An update fails or does not install

Open Settings, choose "System", and find the Updates section. Press "Check now" to check and download the update again. When the update is ready, press "Restart" and allow Windows to make changes when it asks. An update also installs when you choose "Quit Heffy" from the tray menu with your own mouse click. If Heffy is running as administrator, start it normally so it can update itself.

## 8. Heffy uses a lot of CPU or feels slow

If you chose "Keep it on this PC" in Settings under "Models & keys", the model runs on your own processor, so each step can take up to a minute and the PC can feel busy. Pick a cloud model there instead. The model then runs on the provider's computer and Heffy uses much less CPU.

## 9. A confirmation question goes away before I answer

Heffy treats no answer as "Don’t send" when the countdown ends. Open Settings, choose "General", and raise "Countdown" so you have more time to read and click. Click "Allow" with your real mouse inside the open panel or on the question pill, not with a touch screen or a pen, and wait for the question to appear in full first.

## 10. Heffy says another agent is acting on this computer

Another Heffy run is holding the acting lock, for example a command-line run or a coding agent using Heffy. Press `Esc` twice or press "Stop" to end the running task, then ask again. If you started another Heffy run from a terminal, stop that run too.

## Still stuck

Open Settings, choose "System", and press "Run setup again" to walk through model and voice setup once more. Your settings and agreement stay as they are. The logs in `%LOCALAPPDATA%\Heffy\logs` show what happened, and the [FAQ](faq.md) answers common questions about keys, stopping, privacy and uninstalling.
