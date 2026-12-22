# Questions and answers

## Is Heffy free?

Heffy is free and open source under the MIT licence. Cloud model and speech providers may charge for use. "Keep it on this PC" uses downloaded models without a provider account.

## Do I need an API key?

You can use a ChatGPT plan through Codex or use local models without a key. Other cloud model and speech providers may need a key. Heffy stores saved keys in Windows Credential Manager.

## What do "Do it for me" and "Only show me" mean?

"Do it for me" selects Drive, which uses your mouse and keyboard. "Only show me" previews steps and still opens apps, folders and links you ask for directly. In the panel, the buttons are "Do it" and "Show me". "More modes" offers "Background" for one app and "Guide" for pointing and explaining.

## How do I stop Heffy?

Press `Esc` twice quickly, choose "Stop" in the panel or tray, or say `Heffy, stop` with wake listening on. Moving the mouse or using the keyboard lets you take over in Drive.

## Does Heffy work without the internet?

Yes. Choose "Keep it on this PC" under "Models & keys". Heffy downloads the vision and speech models once. Your screen, voice and requests can then stay on your PC.

## Does Heffy send anything to its makers?

Crash reports are off by default. You can turn them on during setup or in Settings → "Privacy". See [Safety and privacy](safety.md#what-stays-on-your-pc-and-what-goes-out) for what is sent.

## Can Heffy see my passwords?

Heffy leaves password field values out of the data it reads from Windows. It also blacks out fields that Windows identifies as passwords before sending a screenshot. See [the limits of screenshot masking](safety.md#what-stays-on-your-pc-and-what-goes-out).

## Can I type instead of talk?

Yes. Press `Alt+Shift+Space` to open the panel and type your request. Type `what can I say` there to see the short commands that run on this PC.

## Can I change the wake word or turn it off?

Yes. In Settings → "Voice", change "Name" or turn off "Listen for the name". Pick a name of 3 to 20 Latin or Cyrillic letters that you rarely say in conversation. Use "Test the name" to check that Heffy hears it.

## Can I use a different model or provider?

Yes. Open "Models & keys" in Settings to change the model, or use "Connect a model" from the panel. Heffy checks the new connection before switching.

## What is Live mode?

Live lets you talk to a streaming model while Heffy watches and acts. It needs a Gemini Live or OpenAI Realtime key, and is unavailable with local speech. The ordinary conversation after saying Heffy's name works with the speech service you already chose.

## Does Heffy start when I sign in?

The MSI offers to start Heffy with Windows. You can change "Open Heffy when I sign in" under "General".

## How do I uninstall Heffy, and what stays behind?

Find Heffy under Apps in Windows Settings and uninstall it. Settings, history and API keys stay on your PC. To remove those too, delete `%APPDATA%\Heffy`, `%LOCALAPPDATA%\Heffy` and `%USERPROFILE%\.heffy`. In Windows Credential Manager, remove entries starting with `dev.heffy.app/`.

## Which languages does Heffy support?

The interface follows Windows by default and is available in English and Russian. Change it in Settings → "System" → "App language". Short commands cover English, Russian, Spanish, Portuguese, German, French, Chinese, Japanese, Korean, Arabic and Hindi. To change the language you speak, use "Language" under "Voice".
