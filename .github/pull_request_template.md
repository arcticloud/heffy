## What and why

<!-- One or two sentences. Link the issue it closes (Fixes #NNN). -->

## Related work

<!-- Link any related issues or PRs, especially overlapping ones.
     If another PR does part of this, say so here so it is not duplicated. -->

## How it was tested

<!-- What you ran and on which platform (Windows / macOS / Linux).
     Paste the exact commands and results. Note anything you could not test. CI runs the same checks. -->

## Screenshots

<!-- For any UI, settings, overlay, installer or tray change, add before and after screenshots. -->

## Checklist

- [ ] I ran the tests from `CONTRIBUTING.md` and `make ci` passes, or I explained what could not run.
- [ ] Tests cover the change, offline: fake provider, synthetic frames, no network, no real input, fake servers on 127.0.0.1 only.
- [ ] The change stays inside the scope of the linked issue, or the PR says why it touches another file.
- [ ] No secrets, API keys, tokens or passwords in code, tests, fixtures, logs or screenshots.
- [ ] No new dependency, or it is pinned to an exact version and the reason is in the PR.
- [ ] No new network endpoint, telemetry or hosted service; anything local listens on loopback only.
- [ ] Rule zero holds: a normal request runs at once with zero questions and zero extra clicks. Only dangerous actions ask first.
- [ ] Safety rules hold: keys only in Windows Credential Manager, safety settings only in the protected copy, egress rules stay in `src/heffy/safety/egress.py` and `src/heffy/net.py`, models stay pinned by SHA-256, Esc twice stops everything, secure text fields are never read, and deletes, sends, purchases, payments, credentials, system settings, installs and terminal commands still ask first.
- [ ] Docs updated for anything a user or contributor will notice.
- [ ] For UI changes, I added screenshots above.
