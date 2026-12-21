# Dependency and supply-chain audit for Heffy 0.2.6

Audit date: 2026-12-19. Base commit: `9a4d5cc` on `arcticloud/026-integration`.
This report covers the Python pins and lock files, the Rust lock file, the GitHub Actions
workflows, the Dependabot configuration, and `SECURITY.md`. No dependency and no workflow
was changed in this task.

## Summary

- `pip-audit` found no known vulnerabilities in the Python pins or in any of the three lock files.
- `cargo-audit` found no known vulnerabilities in the 177 crates in `clients/Cargo.lock`.
- `cargo-audit` reported three unmaintained-crate warnings for `zbus` 5.x helper crates on the
  Linux client. They are informational, not vulnerabilities, and `clients/deny.toml` already
  records and ignores exactly these three advisories while the Linux client pins `zbus =5.13.2`.
- Every GitHub Action in `.github/workflows` is pinned by a full 40-character commit SHA.
- Workflow permissions are already minimal at the top level and only grant write access to the
  jobs that upload security results, publish a draft release, or sign provenance.
- One low-severity supply-chain process gap was noted for Dependabot coverage of the two hashed
  brain lock files.

## Findings

| ID | Finding | Severity | Affected version | Fixed version | Reached by Heffy | Recommended action |
| --- | --- | --- | --- | --- | --- | --- |
| AUD-01 | `zvariant` is unmaintained (RUSTSEC-2026-0370). | Low | `zvariant` 5.9.2, pulled in by `zbus` 5.13.2 | None in the 5.x line. The types are folded into `zbus` 6.0.0. | Yes on Linux. `clients/linux/src/atspi_dbus.rs` and `clients/linux/src/portal_dbus.rs` use `zbus` for AT-SPI and xdg-desktop-portal calls, and D-Bus values pass through `zvariant`. | Move the Linux client from `zbus` 5.13.2 to `zbus` 6.x in a separate dependency change, then delete the ignore entry in `clients/deny.toml`. |
| AUD-02 | `zbus_names` is unmaintained (RUSTSEC-2026-0371). | Low | `zbus_names` 4.3.1, pulled in by `zbus` 5.13.2 | None in the 4.x line. The types are folded into `zbus` 6.0.0. | Yes on Linux at build and run time through `zbus` D-Bus name handling used by the AT-SPI and portal connections in `clients/linux`. | Move the Linux client to `zbus` 6.x, then delete the ignore entry in `clients/deny.toml`. |
| AUD-03 | `zvariant_derive` is unmaintained (RUSTSEC-2026-0372). | Low | `zvariant_derive` 5.9.2, pulled in by `zvariant` 5.9.2 and `zbus` 5.13.2 | None in the 5.x line. The derive macros are provided by `zbus` 6.0.0. | Yes during Linux client compilation. `zbus` derives `Type` and related traits for D-Bus values in `clients/linux`. The crate does not process untrusted input at run time. | Move the Linux client to `zbus` 6.x, then delete the ignore entry in `clients/deny.toml`. |
| AUD-04 | Dependabot does not directly watch the two hashed brain lock files. | Low | `scripts/brain-lock.txt` and `scripts/brain-lock-windows.txt` (all current pins) | Not a vulnerability. Fixed by adding manifest coverage or a CI consistency check. | Not applicable to vulnerable code. If a lock file goes stale, the packaged brain keeps the old version until someone re-locks it. | Add a check that both brain lock files match the exact versions in `pyproject.toml`, or add a Dependabot manifest that covers them. Re-lock both files whenever a Python pin changes. |

## Audit runs

### Python dependencies

`pip-audit` 2.10.1 was run with Python 3.13.18 on 2026-12-19. The four input sets were the exact
pins extracted by `scripts/ci/gate.py pins`, both brain hash locks, and the CI tools lock:

```text
python scripts/ci/gate.py pins --out .scratch/ci/pins.txt
pip-audit --strict --progress-spinner off --no-deps --disable-pip -r .scratch/ci/pins.txt
pip-audit --strict --progress-spinner off --require-hashes --disable-pip -r scripts/brain-lock.txt
pip-audit --strict --progress-spinner off --require-hashes --disable-pip -r scripts/brain-lock-windows.txt
pip-audit --strict --progress-spinner off --require-hashes --disable-pip -r scripts/ci/requirements-tools.txt
```

All four runs exited 0 with `No known vulnerabilities found`. The runs covered 64 packages from
`pyproject.toml` and `scripts/ci/gate.py pins` (runtime, build, all extras, and dev tools), 54
packages in `scripts/brain-lock.txt`, 49 packages in `scripts/brain-lock-windows.txt`, and 36
packages in `scripts/ci/requirements-tools.txt`.

The version pins in `pyproject.toml` match the versions in both brain lock files. The Linux lock
contains the runtime and `local-stt` packages plus the macOS `pyobjc` packages. The Windows lock
contains the runtime and `local-stt` packages plus `pywin32`, `pyreadline3`, and `sherpa-onnx`.
No lock contains a version that differs from its pin in `pyproject.toml`.

### Rust dependencies

`cargo-audit` 0.23.0 was run against `clients/Cargo.lock` with the RustSec advisory database at
commit `5d94d31` (1662 advisories, last updated 2026-12-18):

```text
cargo-audit audit --file clients/Cargo.lock
```

The run scanned 177 crates and exited 0 with zero vulnerabilities. It reported three unmaintained
warnings, which are the three AUD-01 to AUD-03 findings above:

- `RUSTSEC-2026-0370` for `zvariant` 5.9.2.
- `RUSTSEC-2026-0371` for `zbus_names` 4.3.1.
- `RUSTSEC-2026-0372` for `zvariant_derive` 5.9.2.

The advisories state that no fixed upgrade is available in the current standalone crates and
that the code moved into `zbus` 6.0.0. Heffy reaches these crates only through the Linux client's
`zbus =5.13.2` dependency. `clients/deny.toml` already ignores exactly these three advisory IDs,
with a comment that explains the planned `zbus` 6 move.

The audit environment had no crates.io index, so `cargo-audit` printed a warning that it could not
update the index and could not check yank status during this run. The CI `cargo-deny` gate has
`yanked = "deny"` and an online index, so it still enforces yank status on every run.

### GitHub Actions pinning

`.github/workflows` contains four workflows and 42 `uses:` entries. Every external action is pinned
by a 40-character commit SHA with a version comment. No action uses a tag or a branch.

| Action | Pinned commit SHA | Version comment |
| --- | --- | --- |
| `actions/checkout` | `3d3c42e5aac5ba805825da76410c181273ba90b1` | v7.0.1 |
| `actions/setup-python` | `6d4fd22b20465ccc0f7354476588e8df7c9ca0e0` | v7.1.0 |
| `actions/dependency-review-action` | `bbc44d14a204704ccc493733616cd1e93a0321ec` | v5.0.1 |
| `actions/upload-artifact` | `cf430e030ddbb5b0abf93d22962f4752f3646cd9` | v7.0.2 |
| `actions/download-artifact` | `9000827ccba6bdab643e8b6fd33ac0654aef8333` | v8.0.2 |
| `actions/attest-build-provenance` | `4d101475d8b20a2381f78447822ac1eab6504dd8` | v4.2.2 |
| `github/codeql-action/init` | `1bd86f2fdb4b86187fa4059f16f31a3202acc9ea` | v4.39.4 |
| `github/codeql-action/analyze` | `1bd86f2fdb4b86187fa4059f16f31a3202acc9ea` | v4.39.4 |
| `github/codeql-action/upload-sarif` | `1bd86f2fdb4b86187fa4059f16f31a3202acc9ea` | v4.39.4 |
| `ossf/scorecard-action` | `23f22cd43608bae7a1f1fa2603d7314dee9538a5` | v2.6.0 |

`python scripts/ci/gate.py workflows` reports `workflows: ok`. No workflow uses
`pull_request_target`, every job has `timeout-minutes`, and no job uses `continue-on-error`.

### Workflow permissions

Every workflow sets a read-only top-level `permissions` block. Write access appears only on jobs
that need it:

- `ci.yml`: top level is `contents: read`, and no job adds any write scope. The jobs only read the
  repository and run local checks.
- `codeql.yml`: top level is `contents: read`. The `analyze` job adds `security-events: write` to
  upload CodeQL results to code scanning, which is the only write scope it needs.
- `release.yml`: top level is `contents: read`. The build jobs (`dmg`, `appimage`, `msi`) stay
  read-only. The `draft-release` job adds `contents: write` for the draft release,
  `id-token: write` for provenance signing, and `attestations: write` for storing the attestation.
- `scorecard.yml`: top level is `permissions: {}`. The `scorecard` job adds `contents: read` to read
  the code, `security-events: write` to upload SARIF, `id-token: write` for `publish_results`, and
  `actions: read` to read workflow runs for its checks.

No job has an unnecessary write permission. The one broad job is the release job, and each of its
three write scopes maps to a documented step in that job.

### Dependabot and security policy

`.github/dependabot.yml` schedules weekly grouped updates with a 14-day cooldown. It covers
`github-actions` in `/`, `pip` in `/` and `/scripts/ci`, and `cargo` in `/clients`. The two brain
hash locks are under `scripts/` and are not standard requirements manifests, which is the AUD-04
process gap. `SECURITY.md` states that Python dependencies are pinned exactly, the Windows brain
uses a hash lock, and installer files are pinned by SHA-256. That matches the files audited here.

## Not done in this task

No dependency was bumped and no workflow was edited, because both need the hash lock and the
project owner. Recommended follow-up work is to move the Linux client to `zbus` 6.x, re-lock both
brain lock files, and close the AUD-04 Dependabot coverage gap.
