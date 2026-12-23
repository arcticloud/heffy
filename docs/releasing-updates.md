# Releasing an update Heffy can install by itself

An installed Heffy updates only from a release that carries `heffy-update.json`
and `heffy-update.json.sig`. The `.sig` is an Ed25519 signature made with the
update key, and every Heffy build carries the public half of that key in
`src/heffy/update_keys.json`. The manifest names each installer with its
SHA-256 and size. Heffy refuses a manifest that does not verify, a version
that is not newer than the installed one, and an installer whose bytes differ
from the manifest by even one bit. It checks all of that again right before
it installs, and the installer's own ProductVersion has to be the signed
version.

The private key never goes to GitHub, not even as a CI secret. So someone who
takes over the GitHub account or the release workflow can publish a release,
but no installed Heffy takes it unless the key holder signs it. That only
helps if the key holder signs an installer the attacker could not have made.
So the installer you sign is never one that came from GitHub, not even from
the draft: you build it yourself, on your own PC, from the release tag, and
the signing script refuses to run unless this checkout is that tag with
nothing changed. When there is a certificate, the script also requires the
installer to carry a valid, timestamped Authenticode signature from that one
certificate, named by its thumbprint (a name would not do: anyone can get a
certificate that carries the same name). While there is no certificate yet,
`--allow-unsigned` signs the unsigned MSI you built yourself, and the
protection is exactly as strong as your PC and the tag's source.

Before you build, check that the tag is the commit you mean to ship: the same
commit hash you reviewed in your own clone, or a tag you made and signed
yourself. A tag someone else pushed to the repository is not a reason to
trust the source.

The current key is `2026-12`, made in December 2026. A build with no key in
`update_keys.json` refuses every update.

## Retries, mirrors and the result file

A short network failure no longer ends in a vague error. The brain
(`src/heffy/update.py`) and the Windows app (`update/retry.rs`) use the same
error classes: `offline`, `rate_limited`, `timeout`, `http_server`,
`bad_manifest`, `hash_mismatch`, `size_mismatch`, `bad_signature`,
`uac_declined` and `msi_failed`.

Only `offline`, `rate_limited`, `timeout` and `http_server` are retried. The
Windows app (`update/retry.rs`) retries a failed `check`, `download` or
`verify`: three attempts in total, with a backoff of 2 s before the second
attempt and 8 s before the third, plus a little jitter so retries do not line
up. The app retries by the error class the brain's JSON answer carries
(`error_class`), never by guessing again from the words — an HTTP 400 arrives
as `bad_manifest` and is not mistaken for a server problem. A `Retry-After`
header on a 429, 403 or 5xx answer defers the next attempt until the
deadline the server named (at least the backoff): the server's instruction is
honoured in full, however long it is, and decimal seconds are kept exactly
while an HTTP-date is rounded up (never down) so the app never wakes before
the deadline. Across mirror sources the latest `Retry-After` deadline wins, so
a later transient answer without a deadline does not discard an earlier
source's longer wait. The person can always quit Heffy and start it again. A
bad manifest, a SHA-256 or size mismatch and a bad signature are never
retried; a non-retryable class from any source (for example an HTTP 400,
`bad_manifest`, or an integrity failure) is final and stops mirror fallback at
once, so no later mirror's transient error can turn it into a retry. The
folder ACL, held handles, waiter and `msiexec` checks are unchanged.

**Staged rollout for mirrors.** An older client refuses a manifest that
carries fields it does not know, so `mirrors` may appear in a signed manifest
only after a Heffy release that understands it is out and is the minimum
installed version: ship the mirror-aware release first (it reads `mirrors`,
and ignores a manifest without them), and only then start signing manifests
with a `mirrors` list. Until then, publishing `mirrors` would make every
older copy refuse the update.

The signed `heffy-update.json` may carry an optional `mirrors` list of direct
URLs for the installer file:

```json
{
  "schema": 1,
  "version": "0.3.0",
  "tag": "v0.3.0",
  "published": "2026-12-20T10:00:00Z",
  "notes_url": "https://github.com/arcticloud/heffy/releases/tag/v0.3.0",
  "assets": { "windows-x64": { "name": "Heffy-windows-x64.msi", "sha256": "...", "size": 60000, "publisher": null } },
  "mirrors": ["https://github.com/arcticloud/heffy/releases/download/v0.3.0/Heffy-windows-x64.msi"]
}
```

`mirrors` is covered by the existing Ed25519 signature like every other
field; at most 4 URLs of at most 2048 characters, HTTPS (or HTTP only for the
loopback test feed) with no user info. Sign them with
`python scripts/release-sign-manifest.py sign ... --mirror URL` (repeat
`--mirror` up to 4 times). Every URL goes through the existing egress and host
rules (`Feed.check_url`): only hosts already allowed by the update client are
contacted (`github.com`, `api.github.com`, `objects.githubusercontent.com`,
`release-assets.githubusercontent.com`, and the loopback test feed in tests).
A mirror on any other host is ignored and never fetched; adding a new mirror
host means adding it to the egress rules and the host list on purpose. A
mirror URL must name the same installer file as the manifest. When the
primary download fails, the mirrors are tried in order; each source gets the
same retries for transient failures and the same file-name, size-cap, exact
size and SHA-256 check, and a failed part file is deleted before the next
source is tried. A source that sends the wrong bytes — a SHA-256 or size
mismatch, or something that is not the signed update — or answers with any
other non-retryable class (such as an HTTP 400 `bad_manifest`) is refused at
once and no further source is tried: another mirror cannot fix wrong bytes or
a terminal refusal, and trying on would turn a refusal into a retry loop.

Each attempt of each stage writes one record to
`%LOCALAPPDATA%\Heffy\update-result.json` through `record_update_result(...)`
in `clients/windows-app/src/update/retry.rs`, as it happens: a download that
retries leaves the first attempt's record behind for a moment, and the file
always holds the last attempt when the stage ends. The record carries the
real attempt number, the from and to versions, when the stage started and when
the attempt ended (Unix seconds), the reason code, which checks passed, and
whether a restart is due or the person declined (no URL, key or path from the
brain is stored):

```json
{
  "schema": 1,
  "from": "0.2.5",
  "to": "0.2.6",
  "stage": "install",
  "attempt": 1,
  "ok": false,
  "error_class": "hash_mismatch",
  "reason": "hash_mismatch",
  "verified": { "signature": false, "sha256": false, "size": false },
  "reboot": false,
  "declined": false,
  "message": "The downloaded installer no longer matches the signed manifest, so it was not installed.",
  "current": "0.2.5",
  "version": "0.2.6",
  "started": 1766150400.0,
  "at": 1766150402.5
}
```

`error_class` is omitted when `ok` is true. `stage` is one of `check`,
`download`, `verify` or `install`; `current` and `version` are kept beside
`from` and `to` for older readers. `reason` is
`updated` for an installed update, `declined` when Windows' permission prompt
was declined, `msi_cancelled` when the person cancelled the installer
(`msiexec` 1602, which also keeps `declined: true` and has its own sentence),
or the error class that stopped the stage. `verified.signature`,
`verified.sha256` and `verified.size` are recorded from completed checks only:
an `up to date` or `no key` check answer claims no signature check, a size or
hash error claims nothing that did not complete, and an install that never
passed the check before install reports those checks as false. `reboot` is
true when `msiexec` answered 3010. A startup
verification never overwrites a recorded install outcome: it writes its own
record at the top level and keeps the install outcome (the same fields) under
`previous`, and later verification attempts carry that `previous` record
forward. A new stage other than `verify` replaces the whole record. Reading
the file happens only when Heffy is not elevated, holds the validated folder
chain, and enforces the byte cap on the same no-reparse, single-name handle.

Settings shows the last update result in one plain sentence (the kept install
outcome when a startup verification is the latest record): for example
`Updated from 0.2.5 to 0.2.6 on 19 Dec.`, `The update to 0.2.6 failed because
the download did not match its signature.`,
`The update to 0.2.6 was not installed because the Windows permission prompt was declined.`,
or `The update to 0.2.6 was cancelled in the installer.` After a failed
last result, including a failed install record whose kept installer
verifies again after a start and lands in Ready, the same view offers
`Repair installation` as the one recovery button (Restart, Check and Retry
step aside). Like Restart, Repair only accepts a native physical click in
Settings. It runs the same brain verification as before an install (the
signed manifest, Ed25519 signature, file name, size and SHA-256) plus the
same package ProductVersion preflight the waiter runs, on the installer
already in the updates folder: only when all of that passes and no task is
running does it start the installer, without downloading again. A task that
starts while Repair verifies keeps the staged update and stops the launch;
the person presses Repair again when the task ends. If the kept installer is
missing, changed, of the wrong version, or fails launch validation, it is
removed and the update is checked fresh. A worker failure before any attempt
event (the folder could not be opened or the kept files could not be held)
still writes a terminal failure, so the result and Repair are shown. The
waiter keeps its final verification and ProductVersion checks before
`msiexec`. The panel and Settings keep showing the one next
action chosen by `action_for`: `Retry` for a transient or install failure,
`Check again` after an ordinary answer, or `Open releases` when this copy
cannot install updates or the signed update was refused as not genuine.

## Once: make the update key

You need the development environment from CONTRIBUTING.md and about ten
minutes.

1. Pick where the private key will live: a folder outside this repository on
   an NTFS drive that only you use. An encrypted USB stick (BitLocker To Go,
   formatted NTFS) that stays unplugged between releases is a good place. The
   script refuses a path inside the repository, and a folder other accounts
   can change. If the folder does not exist yet, the script makes it so that
   only your account can open it.
2. Make the key. The script asks for a passphrase twice (at least 16
   characters). Store the passphrase in your password manager or in Windows
   Credential Manager.

   ```
   python scripts/release-sign-manifest.py keygen --private F:/heffy-keys/update-key.pem --id 2026-12
   ```

   It writes the private key in a file only your account can open,
   encrypted with that passphrase (scrypt with 256 MiB of memory per guess,
   then AES-256-GCM), and prints an entry like
   `{"id": "2026-12", "ed25519": "..."}`.
3. Back up the `.pem` file to a second place, for example a second USB stick
   in a drawer. If you lose the key, the installed copies cannot take an
   update until each person installs a new MSI by hand.
4. Paste the printed entry into the `keys` list of
   `src/heffy/update_keys.json`, commit it and ship that in the next
   release. From that release on, every build accepts updates signed with
   this key.

A key made by an earlier version of the script (a PKCS8 file) still works
after one `rekey`, which keeps the same key and writes it the current way. It
asks for the old passphrase under the old rules (12 characters or more) and
then for a new one, twice, which has to be 16 characters or more. The old
passphrase can also come from `HEFFY_UPDATE_KEY_PASSPHRASE` and the new one
from `HEFFY_UPDATE_KEY_NEW_PASSPHRASE`:

```
python scripts/release-sign-manifest.py rekey --private F:/heffy-keys/update-key.pem
```

To replace the key later, add the new entry next to the old one, ship a
release with both, sign later releases with the new key, and remove the old
entry once nobody runs a build older than that.

## Every release: sign the manifest

The release version lives in three files that must agree: `clients/Cargo.toml`
(heffy.exe compares updates against it), `pyproject.toml` and
`src/heffy/__init__.py`. Raise all three together. The release workflow
and `build-msi.ps1` refuse a tag that is not that version
(`scripts/ci/release_version.py`).

Sign after the installer is final, because Authenticode signing changes the
MSI's bytes and with them its SHA-256.

1. Build the MSI yourself, from the tag.

   Check out the release tag in your own clone and build there. Do not
   download the draft's MSI to sign it, and do not take a file from CI: if
   the workflow or the account was taken over, that file is the attacker's.

   ```
   git fetch --tags
   git checkout v0.3.0
   pwsh clients/windows/packaging/build-msi.ps1 -Version 0.3.0
   copy clients/windows/packaging/out/Heffy-0.3.0-x64.msi release-0.3.0/Heffy-windows-x64.msi
   ```

   With a certificate, the build signs the binaries and the MSI itself (see
   the next section); note its thumbprint. Without one, the MSI stays
   unsigned.

2. Plug in the key and sign. The passphrase is asked for at the prompt; it
   can also come from `HEFFY_UPDATE_KEY_PASSPHRASE`, but never from an
   argument.

   ```
   python scripts/release-sign-manifest.py sign --version 0.3.0 \
       --windows release-0.3.0/Heffy-windows-x64.msi --publisher <the certificate's thumbprint> \
       --key F:/heffy-keys/update-key.pem --out release-0.3.0/signed
   ```

   The script refuses unless this checkout is the clean tag `v0.3.0`. It
   copies the MSI into a new folder only your account can open and keeps it
   open there, so nothing can change it, while it hashes it, reads its own
   ProductVersion (which must be `--version`) and asks Windows whether it
   carries a valid, timestamped Authenticode signature from the certificate
   with the thumbprint you pinned in `--publisher`. When the certificate is
   renewed, the thumbprint changes: pass the new one. Without a certificate,
   use `--allow-unsigned` instead of `--publisher`. Add `--macos` and
   `--team-id` for the DMG and `--linux` for the AppImage.

   The files go into `--out`, a folder only your account can change (the
   script makes a new one that way and refuses one that others can change).
   They are written as new files, read back from disk the way an installed
   Heffy reads them, and only then moved over the final names, so a link
   that was already there is replaced and never written through. The script
   also refuses a key that `update_keys.json` does not list, so a release
   can't go out signed with a key no build trusts.
3. Wait until every job of the release workflow has finished. Its last job
   writes CI's files over the draft, also when a slow or repeated Mac job
   ends much later, so a file you upload before that is silently replaced.

   Then unplug the key, upload the two files and your own MSI to the draft
   (replace the one CI attached) and update `SHA256SUMS` for the MSI you
   uploaded:

   ```
   gh release upload v0.3.0 release-0.3.0/signed/heffy-update.json release-0.3.0/signed/heffy-update.json.sig
   gh release upload v0.3.0 --clobber release-0.3.0/Heffy-windows-x64.msi release-0.3.0/SHA256SUMS
   ```

   Compare the digests GitHub shows with your own files, and only then
   publish:

   ```
   gh release view v0.3.0 --json assets --jq '.assets[] | .digest + "  " + .name'
   sha256sum release-0.3.0/Heffy-windows-x64.msi release-0.3.0/SHA256SUMS release-0.3.0/signed/*
   ```

GitHub drops the `dmg` job when no Mac is free for 15 minutes. Ask again with
`gh run rerun <run id> --failed`. If the release is public by then, the last
job refuses to touch it: download the `release-dmg` artifact, and upload the
DMG and a new `SHA256SUMS` yourself.

## Signing the Windows binaries (Authenticode)

`clients/windows/packaging/build-msi.ps1` signs `heffy.exe`, `heffy-cli.exe`
and the MSI when it is given a certificate, and builds exactly as before when
it is not (it then says the output is unsigned). It uses SHA-256 file digests
and an RFC 3161 timestamp, and checks each file with `signtool verify /pa`.
No password or secret goes on a command line or into the build log.

A certificate in the Windows certificate store, for example one on a
hardware token:

```
pwsh clients/windows/packaging/build-msi.ps1 -Version 0.3.0 -SignCertThumbprint <40 hex characters>
```

Azure Artifact Signing (the signtool dlib and a metadata file; the Azure login
comes from the environment, as `DefaultAzureCredential` reads it):

```
pwsh clients/windows/packaging/build-msi.ps1 -Version 0.3.0 -SignAzureDlib <path>\x64\Azure.CodeSigning.Dlib.dll -SignAzureMetadata <path>\metadata.json
```

`-SignTool` picks a `signtool.exe` (the newest one in the Windows SDK by
default) and `-SignTimestampUrl` a timestamp server.
