# Questions and answers

## Is Heffy free?

Heffy is free and open source under the MIT licence. The model and speech provider you choose may charge you for use. If you use your own key, the provider bills your account. If you use "Keep it on this PC", the models run on your PC and cost nothing. Heffy sends no telemetry to its makers by default.

## Do I need an API key?

Not always. You can use your ChatGPT plan through the Codex app, you can use "Keep it on this PC", or you can use a model through Ollama or LM Studio without a key. Other cloud models and cloud speech services need an API key. Heffy keeps keys in Windows Credential Manager under `dev.heffy.app`.

## What do "Do it for me" and "Only show me" mean?

"Do it for me" puts Heffy in Background mode. Background opens apps and acts inside the one app you pick in "App to share", while your pointer stays free. With no app picked, Heffy still opens apps, folders and links you ask for directly and shows what it would do inside an app.

"Only show me" puts Heffy in Dry-run mode. Heffy plans the steps and shows where it would click without clicking or typing, but it still opens apps, folders and links you ask for directly.

The panel also has "Drive" and "Guide". Drive uses your real mouse and keyboard, and you must turn it on in Settings under "General" with "Allow Drive mode". Guide explains and points at the screen and never clicks or types in the app.

## How do I stop Heffy?

Press `Esc` twice quickly to stop everything. You can also press "Stop" in the panel, choose "Stop" in the tray menu, or say `Heffy, stop` when the wake word is on. In Drive and Dry-run, touching the mouse or keyboard stops Heffy too.

## Does Heffy work without the internet?

Yes, if you choose "Keep it on this PC" in Settings under "Models & keys". Heffy downloads a small vision model and a speech model once, about 2.2 GB together, and then works with the internet off. It asks for no key, and your screenshots, voice and requests stay on the PC. Wake word listening and short commands also run on the PC without a model.

If you use a cloud model or cloud speech service, Heffy needs the internet while it works, because your request, screenshot or voice goes to that provider.

## Does Heffy send anything to its makers?

No, not by default. Heffy sends no telemetry, and crash reports are off by default and sent only if you explicitly turn them on. This version has no crash report sender yet, so in this build nothing goes to Heffy's makers. Your screen, voice, typed text and the names of buttons and fields go only to the model and speech providers you picked. GitHub receives update checks and model downloads from the hosts Heffy uses. Read [Safety and privacy](safety.md) for the exact list of what stays on the PC and what goes out.

## Can Heffy see my passwords?

Heffy never reads or sends the value inside a password field. Before each screenshot goes to the model, the Windows app checks the screen with Windows UI Automation and paints password fields black. If Heffy cannot tell whether the focused field is a password field, cannot read its bounds or cannot use UI Automation, it sends no screenshot at all. Fields an app does not report to UI Automation are not covered, and a password field in a background window can show until the next scan, which happens at most every 5 seconds.

## Can I type instead of talk?

Yes. Press `Alt+Shift+Space` to open the panel and type your request in the box. With the talk keys or in the panel, `what can I say` lists the short commands that run on this PC without a model. When Heffy answers a question, press "Insert" to type the answer into the field you were using.

## Can I change the wake word or turn it off?

Yes. Open Settings, choose "Voice", and change "Name" or turn off "Listen for the name". The name must be 3 to 20 Latin or Cyrillic letters and not an everyday word. Press "Test the name" to check how it sounds. Pay attention to the panel: "Voice" shows whether the detector hears the name. With "Listen for the name" off, use the talk keys to speak to Heffy.

## Can I use a different model or provider?

Yes. Open Settings, choose "Models & keys", and press "Change" or "Switch" to pick another model or provider. You can also open "Connect a model" from the panel. Setup checks the new model or key before it switches to it. Saving a key restarts the brain that runs on this PC.

## What is Live mode?

Live is an optional switch in the panel that keeps the microphone open so you can talk while Heffy watches and acts. It needs a Gemini Live or OpenAI Realtime key in Settings under "Models & keys". It is off when you use "Keep it on this PC" or a speech model on this PC, because those keep your voice on the PC.

## Does Heffy start when I sign in?

When you install from a release MSI, the installer offers to start Heffy with Windows, and a new install turns on "Open Heffy when I sign in" in Settings under "General". You can turn it off or on in Settings under "General".

## How do I uninstall Heffy, and what stays behind?

Open Windows Settings, choose Apps, find Heffy and uninstall it. The installer removes the program, the Start menu entry and the "Open Heffy when I sign in" option. Your settings, history and keys stay in case you install Heffy again.

To remove those too, delete `%APPDATA%\Heffy`, `%LOCALAPPDATA%\Heffy` and `%USERPROFILE%\.heffy`, then open Control Panel, choose Credential Manager and Windows Credentials, and remove the entries that start with `dev.heffy.app/`.

## Which languages does Heffy support?

The interface is in English. Short commands run without a model in English, Russian, Spanish, Portuguese, German, French, Chinese, Japanese, Korean, Arabic and Hindi. You can speak other languages with a cloud model and speech service, or with a speech model on this PC. Set the language you speak under "Language" in Settings under "Voice".
