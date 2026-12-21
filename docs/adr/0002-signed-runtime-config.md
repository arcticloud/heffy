# ADR 0002: A signed runtime config for channels, staged rollout and kill switch

Status: Proposed for the owner's decision.

## Context

Heffy's product behaviour is currently fixed at build time. Defaults and validation live in
`src/heffy/config.py` in the `Config` dataclass, with TOML, environment and command line overrides and
the `CWD_CONFIG_UNTRUSTED` and `APP_CONFIG_ALLOWED` allow lists. The Windows app's settings live in
`clients/windows-app/src/contracts.rs` and `clients/windows-app/src/settings.rs` at
`%APPDATA%\Heffy\settings.json`. The safety fields are copied to Windows Credential Manager by
`clients/windows-app/src/seal.rs` as `SETTINGS_SAFETY`, encrypted for the Windows user, and that
protected copy wins at startup. If the copy is missing or unreadable, `restrictive()` applies safer
values and the app asks before restoring less restrictive choices. Keys live in Windows Credential
Manager through `clients/windows-app/src/keys.rs`. Provider and decider choices are checked by
`src/heffy/safety/egress.py`, and outbound connections go through `src/heffy/net.py` with certifi roots,
no environment proxy and an optional configured proxy.

The only signed remote data today is the update manifest. `src/heffy/update.py` checks
`heffy-update.json` and `heffy-update.json.sig` with Ed25519 against the public keys in
`src/heffy/update_keys.json`, requires a strictly newer version, verifies the installer SHA-256 and
size, and allows only GitHub hosts over HTTPS. `scripts/release-sign-manifest.py` signs the manifest
with a private key kept outside the repository on the owner's PC, and `docs/releasing-updates.md`
describes that custody. Updates are checked only when the user presses Check now or after the user
turns on the optional daily check.

There is no channel (stable or beta), no staged rollout percentage, no feature flag, no minimum OS or
architecture gate and no remote kill switch today. Changing a default, pausing a new behaviour or
stopping a bad feature requires shipping code and a release, and issue #14 asks for a small signed
runtime config without weakening the sealed safety settings. The open questions for the owner are the
channels, the rollout strategy and the key custody. The issue is tracked as issue #14 at
https://github.com/arcticloud/heffy/issues/14.

## Options

### Option 1: A static signed JSON file at a pinned HTTPS host with its own Ed25519 key

Heffy fetches one versioned JSON document from a fixed HTTPS URL, verifies a detached Ed25519
signature against one or more public keys shipped in the build, and applies it. The schema holds a
channel (`stable` or `beta`), allowed version ranges, a staged rollout percentage or bucket scheme,
feature flags, minimum OS and architecture, a kill switch, and an optional default mode for new
installs. A separate Ed25519 key signs this document, with the private half kept offline like the
update key and the public halves listed by key id so keys can rotate. The app caches the last good
document in a file only the user can change, uses built-in defaults on first run, and keeps using the
cache or defaults when offline or when the signature, schema or expiry check fails. The rollout bucket
can be a random local number stored on the PC, so the request itself carries no machine or user id.

- **What it costs.** A new module and schema validator, signature verification and cache logic, a
  dedicated signing key and a short runbook for key generation, signing and rotation, a pinned host in
  `src/heffy/net.py` and `src/heffy/safety/egress.py`, and a new request to that host with no identifier
  in the body. The owner must decide who holds the key and how often it is used.
- **What it protects against.** It protects against a compromised GitHub account or CDN serving a
  modified config, because the signature must verify against the shipped public key. It lets the team
  stop a bad feature, pause a rollout or force a more conservative mode without waiting for a release.
  The schema and the review rule keep the remote config from weakening sealed safety settings: remote
  values may only make Heffy more conservative, such as turning confirmations on, forcing Private
  capture, disabling Drive or Live, restricting providers, or limiting a feature. Remote values never
  overwrite the protected `SETTINGS_SAFETY` copy with a weaker value.
- **What the user sees (Rule zero).** The normal path adds no question, click or wait. Startup reads the
  cached config or built-in defaults immediately, and any network refresh happens later without
  blocking a request. The only visible effect is that rollout choices or a kill switch take effect
  after the app refreshes, and the diagnostics view can show which config and source are active.
- **What changes in code and CI.** New runtime config code in the brain and app verifies the signature,
  validates the schema, checks the version range, OS and architecture, computes the rollout bucket,
  applies conservative-only clamps around the sealed settings, and stores the last good copy
  atomically. The allow list in `src/heffy/net.py` and the egress rules in
  `src/heffy/safety/egress.py` gain the one pinned config host. Diagnostics show the effective config
  and whether it came from defaults, cache or remote. Tests use a fake server on 127.0.0.1 and cover
  a bad signature, schema mismatch, expired config, rollout buckets, kill switch, offline cache and
  built-in defaults. CI runs those tests and checks that changing only remote flags cannot weaken
  sealed safety settings. A signing script or a new subcommand of `scripts/release-sign-manifest.py`
  signs the config document, and CI only hosts the signed file; the private key stays off CI.

### Option 2: Reuse the signed release manifest and update key

The runtime settings travel inside the already signed `heffy-update.json` manifest, or in a second
file signed with the same update key and served from the same GitHub hosts. The app already fetches
that manifest on an update check through `src/heffy/update.py`, and it already has the public key and
the strict host checks. The manifest schema gains an optional runtime section with channels,
rollout and kill switch data.

- **What it costs.** The smallest code and process change because there is no new endpoint, no new key
  and no new key custody runbook. The cost is that runtime changes are tied to the update manifest
  cadence and to the same key that signs installers, so one compromised or lost update key affects
  both updates and runtime policy, and key rotation now changes two systems.
- **What it protects against.** It protects the same tampering cases as the update manifest, using the
  existing Ed25519 key, SHA-256 assumptions and GitHub-only HTTPS checks. It adds almost no new attack
  surface and no new network host. Its weak point is freshness: the config only reaches a user when an
  update check runs, and default installs that have not turned on the daily check may not check for
  weeks, so an emergency kill switch can be slow. It can only help where the manifest schema is
  versioned carefully so an older app ignores fields it does not know.
- **What the user sees (Rule zero).** No question, click or wait, because the existing update check
  already happens only on a user action or the optional daily schedule. There is no additional
  background request on startup. A user who never checks for updates may keep old runtime behaviour
  longer.
- **What changes in code and CI.** `src/heffy/update.py` and the Windows update code in
  `clients/windows-app/src/update/` extend the manifest schema and parser, verify the existing
  signature, and expose the runtime section to the brain and app. `scripts/release-sign-manifest.py`
  includes the runtime section when signing, and `docs/releasing-updates.md` documents it. The app
  caches the last good manifest values beside the update cache and falls back to defaults offline.
  Tests extend `tests/test_update.py` and add schema, rollout and conservative-clamp tests. No new
  host or secret is added. The owner must accept slower kill switch delivery and shared key blast
  radius.

### Option 3: A dedicated runtime config service or hosted feature flag dashboard

A small service or a hosted feature flag provider holds the config, lets the owner edit channels,
rollouts and kill switches in a dashboard, and serves signed JSON responses to Heffy. The client
sends a request with an installation or rollout identifier so the server can select a bucket, and it
still verifies a signature and caches the last good response locally.

- **What it costs.** Ongoing server or vendor cost, an account and dashboard, API keys or client
  tokens, availability monitoring, backups and a new network dependency. If the service signs
  responses online, its signing key or vendor trust becomes part of the trust boundary. Sending an
  installation identifier also adds a privacy question and likely changes the "No telemetry" wording
  and documentation. The team must maintain server code or vendor configuration outside the repository.
- **What it protects against.** It gives the fastest and most precise control: the owner can flip a
  kill switch or pause a rollout for one channel, platform or percentage immediately, without waiting
  for a release or an update check, and can see rollout changes in a dashboard. It has the largest
  attack surface and adds an outage dependency. If the service is down, the app must still start from
  cache or defaults, so offline correctness is mandatory. A service compromise can target rollouts
  unless the response is also signed with an offline key.
- **What the user sees (Rule zero).** No question and no click, but the app now talks to one more host
  in the background. Startup must not wait for the service, so the cached or default config applies
  first. Privacy documentation must explain what identifier, if any, the request sends and what the
  service records.
- **What changes in code and CI.** The client gains an HTTP call with retry and timeout, an identifier
  or bucket scheme, signature and schema checks, a local last-good cache and conservative-only clamps.
  The pinned host is added to `src/heffy/net.py` and `src/heffy/safety/egress.py`. Tests use a fake
  server on 127.0.0.1 for outage, bad signature, schema mismatch, rollout, kill switch and safe
  defaults. CI tests the client, while the service or vendor dashboard lives outside this repository
  and needs its own deployment and key custody process. The owner must choose a channel model, rollout
  strategy, retention policy and key custody.

## Recommendation

Choose Option 1, a static signed JSON file at a pinned HTTPS host with its own Ed25519 key. It fits the
current release model because the repository already uses an offline Ed25519 signing key for updates and
already has strict host and signature code to copy, while a separate key keeps a compromised config
signer from signing an installer. It needs no server, dashboard or vendor account, keeps the normal path
free of questions and waits, and still gives the team channels, staged rollout and a kill switch that
works offline through the last good cache. The main cost is a new key to keep offline and a small
verified parser, which is much smaller than running a service. Option 2 is a reasonable fallback if the
owner wants the smallest possible change and can accept that a kill switch arrives only on update
checks. Option 3 is worth it only if the owner wants immediate targeted dashboard control and accepts
the extra service, privacy and key-custody work.
