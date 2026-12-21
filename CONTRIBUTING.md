# Contributing to Heffy

Thanks for helping. Heffy sees the screen and can control the mouse and keyboard, so a few rules keep it safe to run on people's machines.

## Rule zero (release requirement)

A normal request runs at once with zero questions and zero extra clicks. Only truly dangerous actions ask first: delete, send or post, pay, password or card, system settings, install, and terminal commands. Never add a question, a click or a wait to the normal path. Every release must meet this requirement; the current integration base is stricter on a few paths described below.

## Setup

Heffy has two parts to build and test: the Python brain in `src/heffy` and the Rust app and clients in `clients/`.

### Windows

Install [Rust](https://rustup.rs) with the MSVC toolchain, the Windows SDK (it provides `rc.exe`, which puts the icon into the exe), and Python 3.13. Speech on your PC and the wake word need Python 3.12 or 3.13, so 3.13 is the safe choice. To build the installer you also need PowerShell 7.

From a checkout in PowerShell:

```powershell
git clone https://github.com/arcticloud/heffy
cd heffy
py -3.13 -m venv .venv
.\.venv\Scripts\Activate.ps1
python -m pip install -e ".[dev]"       # tests
python -m pip install -e ".[local-stt]" # the brain with local speech for the app
```

Keep Cargo's output in a short folder, because a deep checkout hits Windows' 260-character path limit:

```powershell
$env:CARGO_TARGET_DIR = "C:\ft"
cargo build --locked --manifest-path clients/Cargo.toml -p heffy-app
C:\ft\debug\heffy.exe
```

Run the brain and Windows client tests offline:

```powershell
python -m pytest -p no:cacheprovider
cargo test --locked --manifest-path clients/Cargo.toml -p heffy-app -p heffy-windows
```

The Windows test stand entry point is [clients/windows/README.md](clients/windows/README.md). Its Tests section explains `make test-windows`, `make check-windows`, `make test-clients` and the real Windows desktop tests in `tests/e2e_windows.rs`.

Keep Win32 calls behind platform checks. Test event encoding with a fake dispatcher, use synthetic frames, and bind local test servers to loopback only. The Swift app builds on macOS only.

### Linux and macOS

The brain works anywhere with Python 3.11 or newer. `uv` is optional, and the Makefile uses it when it is installed.

```bash
uv venv --python 3.13 .venv
. .venv/bin/activate
uv pip install -e ".[dev]"
python -m pytest -p no:cacheprovider
```

The Rust tests for the clients run on any OS with fake backends:

```bash
cargo test --locked --manifest-path clients/Cargo.toml
```

The Swift app in `app/` builds on macOS only.

### Running tests with the Makefile

The Makefile wraps the exact commands CI runs. On Windows, run the PowerShell commands above because the Makefile expects `.venv/bin/python`.

| Purpose | Target | What it runs |
| --- | --- | --- |
| Brain tests | `make test-brain` | `.venv/bin/python -m pytest -p no:cacheprovider` |
| Client tests | `make test-clients` | `HEFFY_PYTHON=$(abspath .venv/bin/python) cargo test --locked --manifest-path clients/Cargo.toml` |
| Windows client tests | `make test-windows` | `cargo test --locked --manifest-path clients/Cargo.toml -p heffy-windows` |
| Linux client tests | `make test-linux` | `cargo test --locked --manifest-path clients/Cargo.toml -p heffy-linux` |
| macOS app tests | `make test-macos` | `app/scripts/test.sh` |
| Protocol tests | `make test-protocol` | `.venv/bin/python -m pytest -p no:cacheprovider tests/test_protocol_spec.py`, `app/scripts/test.sh --filter ProtocolSpecTests`, `cargo test --locked --manifest-path clients/Cargo.toml -p heffy-client-core --test spec`, `cargo test --locked --manifest-path clients/Cargo.toml -p heffy-protocol --test spec` |
| Safety gate parity | `make test-gate-parity` | `.venv/bin/python -m pytest -p no:cacheprovider tests/test_gate_parity_fixture.py`, `cargo test --locked --manifest-path clients/Cargo.toml -p heffy-gate`, `cargo test --locked --release --manifest-path clients/Cargo.toml -p heffy-gate --test backtracking` |
| Everything | `make test-all` | `make test-brain`, `make test-macos` and `make test-clients` |

Run `make venv` to create `.venv` and install the dev dependencies. Run `make tools` to install the pinned CI tools into `.tools/`. Run `make fmt` to format Python and Rust and apply safe lint fixes. Run `make ci` before sending a change.

## The merge gate: `make ci`

Nothing merges unless `make ci` passes. CI runs the same targets, one job per part, on every pull request (macOS, Linux and Windows). It stops at the first problem:

| Part | Target | What it checks |
| --- | --- | --- |
| Lint | `make ci-lint` | `ruff check`, `ruff format --check`, `cargo fmt --check`; mypy prints its error count (report only for now) |
| Schema | `make ci-schema` | `.venv/bin/python -m pytest -p no:cacheprovider --basetemp .scratch/pytest-tmp tests/test_protocol_spec.py` |
| Python | `make ci-python` | `.venv/bin/python -m coverage run -m pytest -p no:cacheprovider --basetemp .scratch/pytest-tmp`, with a line coverage floor on macOS |
| Rust | `make ci-rust` | `cargo clippy -D warnings` for every target including the Windows backends, every client test, and the release timing test |
| Swift | `make ci-swift` | `swift build` and `swift test` on macOS only |
| Security | `make ci-security` | gitleaks on the full history, pip-audit on every pin and lock, cargo-deny, actionlint, zizmor, the workflow policy and the leak scan |

The tools are pinned and checksum-verified into `.tools/` by `scripts/ci/tools.sh` (`make tools`). Rust is the pinned toolchain from rustup (`rustup toolchain install 1.98.1 --component clippy,rustfmt` and `rustup target add x86_64-pc-windows-msvc --toolchain 1.98.1`). The standalone `make ci-leaks` and `make ci-conflicts` scans use an existing project interpreter or Python 3.11 or newer on the path. `make ci-workflows` checks the tool selection. To run just that check offline, use `sh scripts/ci/test_tools.sh`.

Workflow policy (checked by `make ci-workflows`): no `pull_request_target`, every action pinned by full commit SHA, a read-only token by default, a timeout on every job, no `continue-on-error`. A test that cannot pass on Windows yet is skipped by name in `tests/conftest.py` with its reason and issue, never the whole job.

## How Heffy behaves on this base

Rule zero above is the release requirement. The current integration base matches it on the normal path and is stricter on a few paths:

- On a new install, setup asks once: **Do it for me** (Background, the recommended default) or **Only show me** (Dry-run). Acting mode is the default after that one-time consent.
- The safety gate still asks only before dangerous steps: delete, send or post, pay, password or card, system settings, install, and terminal commands. Some steps always ask even with confirmations off, such as quit or close shortcuts and opening a program or script.
- `heffy-cli` runs in Dry-run unless you ask for another mode.
- A request heard after the wake word (`Heffy, ...`) follows extra rules in [SECURITY.md](SECURITY.md). It asks for a physical Yes to the heard words or a physical click on **Do it for real** before it acts, even in a quiet room. It always asks before a risky step and before opening a web address whose site the words did not name, and when this PC was playing sound (or Heffy cannot tell) it starts only after you click Yes on the **Heard: ...** question.
- Esc twice stops everything. In Drive and Dry-run, touching the mouse or keyboard also stops the run.
- Tests stay offline. There is no remote telemetry by default; timing logs are local JSONL files only.

## Safety rules contributors must keep

1. **API keys only in Windows Credential Manager.** Keys live in Credential Manager under `dev.heffy.app/` and go only to the brain the app starts. Logs record variable names, never values. Never put a key in a file, test fixture, log or commit.
2. **Safety settings only in the protected copy.** The app keeps a copy of safety settings in Credential Manager, encrypted for the Windows account. That copy takes precedence over `settings.json`. While a task runs, settings that make Heffy less careful cannot change.
3. **Egress rules live in `src/heffy/safety/egress.py` and `src/heffy/net.py`.** Do not send data to a new host or through a new path outside those rules.
4. **Models use SHA-256 pins.** Check every downloaded model file against its pinned hash.
5. **Passwords stay out.** Never read or send password field values. Mask screenshots before sending, and send no frame when the app cannot tell where a password field is.
6. **Dangerous steps still ask.** Anything that injects input must go through `act/executor.py`, the safety gate and the kill switch. Do not weaken the tell that a step needs the user's Yes.
7. **Tests stay offline.** No network and no real screen injection. Use `providers/fake.py`, `decide/fake.py`, `httpx.MockTransport`, synthetic frames and fake servers on `127.0.0.1` only.
8. **No remote telemetry by default.** Local JSONL only.
9. **No vendor SDKs.** Provider adapters use httpx directly and follow `providers/base.py` (`create(model, config)`, set `self.timing`, never put keys in errors).
10. **Pin exact versions** for any new dependency and explain why it is needed.

## Commit style

Each commit message is one plain sentence that says what now happens. For example:

- `Keep the last two answers in History`
- `Ask before a routine deletes a file`
- `Move the 0.2.4 handoff notes into docs/history`

Keep the sentence short and clear. Do not write a list of internals in the subject.

## Adding a provider

1. Add `src/heffy/providers/<vendor>.py` with `create(model, config) -> Provider`.
2. Register the vendor alias in `providers/__init__.py` (`VENDORS`).
3. Add a key env var default in `config.py` (`DEFAULT_KEY_ENVS`) and a base URL if needed.
4. Add a mocked streaming test in `tests/test_providers.py`.

## Adding a decider

Implement `decide/base.py`'s `Decider` protocol in `decide/<name>.py` with `create(spec_rest, config)`, register it in `decide/__init__.py`, and test it with a mocked transport.

## Windows and Linux clients

The Windows and Linux clients are Rust, in `clients/` (shared core plus one crate per OS). Every test runs on any OS with fake backends: `make test-clients`. The wire protocol is `protocol/heffy-protocol.v1.json` (technical filename; see [BRANDING-TASKS.md](BRANDING-TASKS.md)); change it first, then the brain and the clients (`make test-protocol`). Layout, technology choice and the first tasks per OS: [clients/MONOREPO.md](clients/MONOREPO.md). Architecture: [ARCHITECTURE.md](ARCHITECTURE.md).

Internal source names use `heffy`: the Python package (`src/heffy`), the `heffy-*` Cargo crates and `HEFFY_*` environment variables. These are the Heffy names used in code, imports and commands today. See [BRANDING-TASKS.md](BRANDING-TASKS.md) and [BRANDING-AUDIT.md](BRANDING-AUDIT.md).

## Labels

Issues use labels to show priority, area and size:

- `priority: p0` blocks the next release or core promise. `priority: p1` is important for the next milestone. `priority: p2` is useful later.
- `area: agent`, `area: diagnostics`, `area: installer`, `area: trust`, `area: dx`, `area: i18n` and `area: ux` name the part of the project.
- `good first issue` is small and has a clear starting point. `help wanted` is open for anyone to pick up.
- `bug`, `enhancement`, `documentation`, `security`, `needs-owner-decision`, `needs-windows-hw`, `size: S`, `size: M` and `size: L` give extra context.

The public roadmap is in [ROADMAP.md](ROADMAP.md). Security reporting rules are in [SECURITY.md](SECURITY.md).

## Style

Python 3.11 or newer, type hints, small modules, plain docstrings that say why. Run `make ci` before sending a change.
