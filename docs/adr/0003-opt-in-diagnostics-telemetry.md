# ADR 0003: Opt-in diagnostics telemetry with anonymous crash reports

Status: Accepted. The owner decided to send anonymous crash reports only after explicit opt-in, with
the checkbox in onboarding unchecked by default, to the project's own server, covered by a privacy
policy. Each report has exactly six fields: `app_version`, `os_build`, `arch`, `error_code`, the
redacted `stack`, and a random `report_id`, and reports are kept for 90 days.

## Context

Heffy currently promises that nothing is sent to the project. `src/heffy/telemetry.py` is a local JSONL
log of timings and events under `runs/`, and its module docstring says that nothing ever leaves the
machine. It does say that typed text is stored there, so the local files are private. `SECURITY.md`
has the line "No remote telemetry" and explains that timing logs are local files and that data goes
only to the providers the user configures. `README.md` says "No telemetry" and that Heffy sends
nothing to the team. `CONTRIBUTING.md` rule 4 says there is no remote telemetry or analytics, ever,
and that only local JSONL is allowed.

The Windows app keeps local logs in `%LOCALAPPDATA%\Heffy\logs\app.log` through
`clients/windows-app/src/controller/applog.rs`, which records errors by code and length rather than
their text, and `brain.log` holds the brain's output with keys redacted. History, planner memory and
settings stay local as described in `SECURITY.md`. This is strong for privacy, but the team learns
about install, update and task failures mostly when a user reports them. Issue #16 asks whether Heffy
should add optional opt-in diagnostics, and the owner has now decided to add anonymous crash reports
that are sent only after an explicit opt-in. The issue is tracked as issue #16 at
https://github.com/arcticloud/heffy/issues/16.

## Options

### Option 1: Keep local-only logging and send nothing remote

The status quo keeps the current promise and documentation unchanged. Local JSONL logs, `app.log` and
`brain.log` remain on the PC, and a user can export or copy diagnostics by hand when reporting a
problem.

- **What it costs.** Almost no new code, no server, no privacy policy or consent screen, and no new
  network host or secret. Support depends on users finding and sending logs themselves.
- **What it protects against.** It gives the strongest privacy position because there is no remote
  request at all and no telemetry setting to misunderstand. A bug in a telemetry client cannot leak
  anything because there is no telemetry client.
- **What the user sees (Rule zero).** No question, no click, no wait and no change at all. The downside
  is that a user with a failure must do manual work to report it.
- **What changes in code and CI.** No production code changes. Documentation stays as it is. CI only
  needs the existing leak tests that keep local logs private. The team still cannot measure how often
  installs or updates fail across users.

### Option 2: Opt-in anonymous crash reports to the project's own server (chosen)

Onboarding gets one checkbox that is unchecked by default, and Settings gets the same switch later.
Only when the user ticks it does Heffy send an anonymous crash report to the project's own HTTPS
endpoint. The report has exactly six fields: `app_version`, `os_build`, `arch`, `error_code`, the
error `stack` after Heffy redacts keys and other secrets, and a random `report_id` UUID that the app
makes for that report. The server stores the six fields for 90 days and deletes older reports
automatically. The report never contains screen content, voice, clipboard text, typed text, window
titles, API keys, file contents or the IP address. With the checkbox off there are zero network
requests. A privacy policy describes exactly what is sent, why it is kept and the 90-day retention.
Local queuing, retry behaviour and clearing any waiting report on opt-out are implementation choices
for the client task unless already settled there.

- **What it costs.** The project must run its own server or collector, keep its HTTPS endpoint and
  certificate, store and delete reports after 90 days, publish a privacy policy, and maintain the
  six-field schema and tests. The code needs an onboarding checkbox, a Settings switch, an allowlisted
  host in `src/heffy/net.py` and `src/heffy/safety/egress.py`, redaction of the error stack, a random
  report id, and tests for the opt-in path. Documentation updates are needed in `README.md`,
  `SECURITY.md`, `CONTRIBUTING.md`, the privacy policy and the PR template.
- **What it protects against.** It gives the team real visibility into crash and failure rates, Windows
  builds and architectures while keeping the default install fully private. Because the server is the
  project's own and the schema is an exact six-field allowlist, it avoids a third-party SDK and limits
  accidental data collection. The privacy test can assert that the payload contains exactly those six
  fields and no secret, screen, voice, clipboard or typed text field.
- **What the user sees (Rule zero).** The onboarding checkbox is unchecked by default, so a normal user
  can finish setup without clicking it and without any extra wait or question beyond the step that
  already exists. With it unchecked, nothing changes and no network request is made. A user who opts
  in sees plain language about what is sent, and can turn it off in Settings at any time even offline.
- **What changes in code and CI.** New diagnostics client code builds only the six allowlisted fields,
  sends the report over HTTPS to the single allowed host, and redacts secrets from the stack before
  sending. The onboarding UI in `clients/windows-app/ui/app.js` and the settings model in
  `clients/windows-app/src/contracts.rs` gain the opt-in field with default false, and the protected
  settings copy in `clients/windows-app/src/seal.rs` may carry the choice so an external edit cannot
  turn it on. `SECURITY.md`, `README.md` and `CONTRIBUTING.md` rule 4 are updated to say the default is
  still no remote data and telemetry is opt-in only. Tests use a fake server on 127.0.0.1, prove zero
  requests when off, prove persistence of opt-in and opt-out offline, and assert the payload has the
  six fields and no secret, screen, voice, clipboard or typed text fields.

### Option 3: Opt-out telemetry on by default with a managed third-party crash service

Heffy sends anonymous crash reports by default and the user can turn them off in Settings, and the
reports go to a hosted crash or analytics service with a dashboard and grouping.

- **What it costs.** A vendor account and subscription or free tier, a third-party host and SDK or API,
  a data processing agreement, and a privacy policy that names the vendor. The app must send or store
  an installation id for grouping, and the default install makes a network request even when the user
  never opts in. Migration must handle existing settings and the previous "No telemetry" promise.
- **What it protects against.** It gives the broadest failure coverage because almost every install
  reports crashes without user action, and a hosted dashboard groups crashes, shows trends and sends
  alerts with less server work for the team. It protects against silent failures best, at the cost of
  sending data by default to a third party and changing the current privacy promise.
- **What the user sees (Rule zero).** No question and no click, because telemetry is already on, but a
  privacy-conscious user must find Settings and switch it off. The onboarding copy and Settings need
  clear opt-out wording, and the first report can go out without any action from the user.
- **What changes in code and CI.** The app gains the vendor SDK or API, an installation identifier, a
  default-on setting that is migrated carefully for existing installs, retry and queue logic, and a
  new allowed host. The protected safety copy must prevent an external edit from turning telemetry off
  or on unexpectedly. Documentation and the privacy policy change more broadly, and tests need to prove
  that opting out stops requests and clears queued data. CI may add vendor SDK compatibility and
  dependency pinning checks.

## Recommendation

Accept Option 2, the owner's decision: anonymous crash reports are sent only after an explicit opt-in,
with the onboarding checkbox unchecked by default, to the project's own server, with exactly the six
fields `app_version`, `os_build`, `arch`, `error_code`, redacted `stack` and random `report_id`, kept for
90 days, and covered by a privacy policy. It gives the team useful failure visibility without changing
the default no-network behaviour, it keeps the payload under an exact allowlist the project controls,
and it does not add a third-party crash SDK or send data before consent. Option 1 is the fallback if
the team does not want to run even a small collector, and Option 3 gives the most data but breaks the
current default privacy promise and adds a vendor.
