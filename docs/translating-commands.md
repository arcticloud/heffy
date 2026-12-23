# Teach Heffy your language

When you say "new tab" or "make it louder", Heffy does it at once, because it knows the phrase. When it does not know the phrase, it asks an AI
model, and that takes a few seconds. The phrases of each language live in one text file, so you can make Heffy faster for everyone who speaks
your language without writing any code.

Heffy knows eleven languages today: English, Russian, Spanish, Portuguese, German, French, Chinese, Japanese, Korean, Arabic and Hindi. Most of
the phrases were written by one person with the help of a model. A native speaker will find missing and unnatural ones in five minutes.

**You do not use GitHub or Python?** Open an [issue](https://github.com/arcticloud/heffy/issues/new/choose) and write a list: "when I say this, do
that". Somebody else will put it into the file.

## Add phrases to a language Heffy already knows

1. Set up the project as [CONTRIBUTING.md](../CONTRIBUTING.md#setup) describes. The part with `.[dev]` is enough. You need no key and no Rust.

2. Ask Heffy what it does with your words. Nothing is clicked or typed:

   ```powershell
   python scripts/phrases.py "lauter" "mach mal lauter bitte"
   ```

   Each line shows the command that would run, or `goes to the model` when Heffy does not know the phrase yet.
   `python scripts/phrases.py --language de` lists the everyday commands that have no German phrase at all.

3. Open the file of your language, `src/heffy/instant_phrases/de.json` for German, and add the phrase to the right line. `commands` holds
   scrolling, tabs, zoom and clicks. `everyday` holds shortcuts such as copy, volume, windows and media. `args` holds commands with a name in
   them, such as "open {x}".

4. One line can stand for many phrases:

   | You write | It means |
   | --- | --- |
   | `(open\|start) the browser` | one of the words: "open the browser", "start the browser" |
   | `[please ]copy` | the part in brackets may be left out: "please copy", "copy" |
   | `open {x}` | `{x}` is whatever the person names. Only in `args`. |

   Capital letters and the punctuation at the end do not matter. Words such as "please" at the start or the end are in `polite`, so you do not have to
   repeat them in every phrase.

5. Add two or three of your phrases to `tests/fixtures/instant_lang_cases.json` under your language: in `yes` with what they do, and in `no` a sentence that sounds
   close but needs the model ("copy the text into a new email").

6. Run the tests and send a pull request:

   ```powershell
   python -m pytest -p no:cacheprovider tests/test_instant_lang.py tests/test_instant_grammar.py
   ```

   If you changed how "open {x}" sounds or what an app or folder is called, run `python tests/test_open_requests_fixture.py` too. It updates the examples the
   Windows app is checked with.

## What makes a good phrase

- It is what people say out loud, not what a menu says. Short and sloppy forms are the most useful ones.
- It is the whole request. Heffy compares the complete sentence, so "copy" never fires inside "copy that file to my desktop".
- It means one thing. If a phrase could also be an ordinary request, leave it out and let the model decide. The tests refuse a phrase that stands for two commands.
- It does nothing that cannot be undone. Sending, deleting and paying never belong in these files.

## Add a new language

1. Copy `src/heffy/instant_phrases/es.json` to a file with the two-letter code of your language, for example `it.json`, and translate every part. The top of
   `src/heffy/instant_lang.py` explains what each part is for.
2. Add the code at the end of `LANGS` in `src/heffy/instant_lang.py` and in `tests/test_help_panel.py`.
3. Add the file to the list in `tables()` in `clients/core/src/open_words.rs`, so that the Windows app opens what people name in your language.
4. Add a block for the language to `tests/fixtures/instant_lang_cases.json` with ten phrases or more, and run `python tests/test_open_requests_fixture.py`.
5. Run the tests above, `tests/test_help_panel.py` and `tests/test_open_requests_fixture.py`, then send a pull request. A first version with half of the everyday
   commands is welcome.

The windows of the Windows app are translated separately. English and Russian exist; the texts are in `clients/windows-app/ui/i18n/`. Open an issue before you start on
another language there, so that two people do not do the same work.
