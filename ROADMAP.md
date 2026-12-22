# Heffy roadmap

Heffy is an early version of a project that one person started, and co-authors are welcome. Today it opens apps and sites by voice, scrolls, clicks and types for you, and understands everyday commands in eleven languages. After you download its models it can work without the internet. This page says what comes next and where your help matters most. [How to contribute](CONTRIBUTING.md).

## Now

This is the work for 0.2.8.

- Everyday commands such as volume, tabs and windows work in all eleven languages, and Heffy opens more than 250 sites by name.
- YouTube listens to your voice: full screen, skip ahead, subtitles, speed.
- Heffy changes the screen brightness and locks the computer when you ask.
- Heffy understands everyday requests said in your own words without waiting for a large model.
- The Windows app speaks Russian. [#8](https://github.com/arcticloud/heffy/issues/8)
- The contributor guide, the security page and this roadmap match what Heffy does today. [#10](https://github.com/arcticloud/heffy/issues/10)

## Next

- Sign the Windows installer, so that Windows stops warning about an unknown publisher. [#4](https://github.com/arcticloud/heffy/issues/4)
- Tell Heffy's own chime from music, so that a request in a quiet room starts right away. [#1](https://github.com/arcticloud/heffy/issues/1)
- Notice other sound on the computer even when it plays at the same moment as Heffy's own. [#12](https://github.com/arcticloud/heffy/issues/12)
- Add tests that a request for an app that is already open brings its window forward and is reported once. [#3](https://github.com/arcticloud/heffy/issues/3)
- Walk through the test stand on a clean Windows machine with a real microphone. [#9](https://github.com/arcticloud/heffy/issues/9)
- Make sure on macOS and Linux that no action runs twice, the way Windows already does. [#11](https://github.com/arcticloud/heffy/issues/11)
- Decide how a new version reaches people in steps and how a bad one is stopped. [#14](https://github.com/arcticloud/heffy/issues/14)

## Good first issues

- Teach Heffy your language: add the phrases that people really say. You do not have to write code. [How to do it](docs/translating-commands.md).
- Follow the test stand guide on a spare Windows machine and tell us which step was unclear. [#9](https://github.com/arcticloud/heffy/issues/9)
- Write the two missing tests for apps that are already open. [#3](https://github.com/arcticloud/heffy/issues/3)

## Done

- #2 Heffy acts by default after setup since 0.2.5.
- #5 Windows startup checks give clear reasons and next steps since 0.2.6.
- #6 Settings can export a diagnostics file without private data since 0.2.6.
- #7 Settings carry a version and move to new versions by themselves since 0.2.6.
- #13 Updates try again after a failure and can use a verified mirror since 0.2.6.
- #15 Settings show how the last update went and can repair it since 0.2.6.
- #16 Anonymous crash reports exist and stay off until you turn them on since 0.2.6.
