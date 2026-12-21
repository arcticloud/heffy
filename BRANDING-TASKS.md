# Branding tasks and architecture decisions

This file is the handoff for the remaining **internal** rename. The public surface is done on `branding/heffy-public`; source identifiers are still `heffy` so the public PR stays small and reviewable.

## Current state (public vs internal)

| Area | Now | Decision needed |
|---|---|---|
| README, docs, site, OG cards, diagrams | Heffy (done) | Keep legal attribution only in `LICENSE` + `THIRD-PARTY-NOTICES.txt` + one line at end of English `README.md` |
| Python package (`src/heffy`, console `heffy`, pip extra `heffy[voice]`) | `heffy` | Full rename vs compatibility shim |
| Rust crates (`heffy-app`, `heffy-windows`, `heffy-linux`, `heffy-client-core`, `heffy-protocol`, `heffy-brain-*`) | `heffy-*` | Full rename; binaries already `heffy.exe` / `heffy-cli.exe` |
| Env vars (`HEFFY_*`, e.g. `HEFFY_BRAIN_CMD`, `HEFFY_DEV`, `HEFFY_WINDOWS_E2E`, `HEFFY_UPDATE_TEST_FEED`) | `HEFFY_*` | Add `HEFFY_*` with old fallback, then drop old after a release |
| Protocol schema file `protocol/heffy-protocol.v1.json` | filename + `$id` `urn:heffy:protocol:v1` + title `Heffy client-brain protocol v1` | Rename file to `heffy-protocol.v1.json`? Bump `$id`/schema title? Keep v1 wire compatibility |
| Protocol labels / HMAC proof strings (`heffy/0.2`, `"heffy owner app\n"`, `"heffy owner brain\n"`) | `heffy` | Changing HMAC strings breaks app↔brain handshake if versions mismatch; version both together or accept both for one release |
| Swift targets (`HeffyApp`, `HeffyClient`, `Heffy` module, `dev.heffy.app`, `Application Support/Heffy/models`) | `heffy`/`Heffy` | Rename targets + bundle id; data migration needed on macOS |
| Data/config (`%APPDATA%\Heffy`, `%LOCALAPPDATA%\Heffy`, `~/.heffy` already Heffy; legacy `~/.heffy` migration in `home.py`, `heffy.toml`, `Heffy` registry leftovers) | mixed | Verify no live path uses old name; keep one-release migration |
| macOS/Linux support (legacy `docs/install.sh`) | legacy script kept | Decide if Heffy ships macOS/Linux builds or archive script |

## Recommended sequencing

### Issue 1 — Internal rename phase 1: safe compatibility layer (no breakage)
- Add `HEFFY_*` env vars as primary and read `HEFFY_*` as fallback (log deprecation once).
- Add CLI aliases: `heffy`/`heffy-brain` entry points alongside `heffy` console script; make `heffy-cli`/`heffy-brain.cmd` the documented ones.
- Rename protocol schema title to Heffy while keeping filename/`$id` unchanged for wire compatibility (update `protocol/README.md` and tests).
- Change user-facing error/log strings and docs references (`SECURITY.md`, `clients/*/README.md`).
- Keep `tests/test_brand.py` and `tests/test_brand_texts.py` green; extend allowlist rationale.

### Issue 2 — Python package and Rust workspace rename
- `src/heffy` → `src/heffy` (or `src/heffy_brain` if owner prefers avoiding product name as module name; **decide**).
- Update `pyproject.toml` package/scripts/extras, imports in `tests/`, `scripts/`, `benchmarks/`, `clients/scripts/fake_brain.py`, MSI staging, brain host command line (`-m heffy.cli` → `-m heffy.cli`).
- Rust: `heffy-app` → `heffy-app` (or keep app crate internal?), `heffy-windows` → `heffy-windows`, `heffy-client-core` → `heffy-client-core`, `heffy-protocol` → `heffy-protocol`, brain crates; update `Cargo.toml`/lock, CI, Makefile, `clients/windows` scripts, build-msi.
- Keep compatibility aliases for one release if user configs/CI may reference old names.

### Issue 3 — Protocol compatibility
- Decide: keep `heffy-protocol.v1.json` filename for v1 forever and only rename on v2, or rename file + `$id` and keep `heffy/0.2` brain label dual-read.
- Owner proof HMAC strings (`"heffy owner app\n"`, `"heffy owner brain\n"`) are a hard handshake break: either accept both during transition or bump session protocol and ship app+brain together (MSI always ships both, but CLI/MCP/third-party clients may lag).
- Update `protocol/keys.v1.json` "about" text only after tests are updated (`tests/test_brand_texts.py` currently asserts the old string).

### Issue 4 — Swift / macOS rename and data migration
- Rename targets `HeffyApp` → `HeffyApp`, `HeffyClient` → `HeffyClient`, `Heffy` module, resources/plists, bundle id `dev.heffy.app` → `dev.heffy.app` (align with Windows Credential Manager service).
- Migrate `~/Library/Application Support/Heffy/models` → `Heffy/models`, keychain service, defaults; one-release read-old migration, test with fixture home.
- Decide whether `app/` (Swift) is still a shipping target or dev-only relative to Windows preview.

### Issue 5 — Data/config migration audit
- Audit every `~/.heffy`, `%APPDATA%\Heffy`, `%LOCALAPPDATA%\Heffy`, `Heffy` registry key, `heffy.toml`, lock file (`acting.lock` legacy path), update helper folder; keep reading old locations once, write only new.
- Ensure `home.py` legacy migration has tests for ACL/locked-file failure cases (Windows ACL path noted in handoff docs).
- Remove `app/Resources/Heffy-Info.plist` or rename after Swift target rename.

### Issue 6 — Branch / main merge strategy (main is stale)
- `main` is at `e5f4d783ff114e8655d5065ee0acbebbf7098568`; this branch is based on `arcticloud/heffy-024` (`f8495eb`, 0.2.4). The draft PR to `main` therefore includes **0.2.4 + branding**.
- Recommended order:
  1. Merge 0.2.4 (`arcticloud/heffy-024`) to `main` first, or merge this PR and accept it carries 0.2.4.
  2. Land 0.2.5 first if it is ready, then rebase/merge branding on top (expect conflicts in `README.md`, `site/index.html`, `docs/i18n/*`, `clients/windows-app/README.md`).
  3. Never force-push shared branches; resolve README/attribution conflicts by keeping exactly one attribution line at the end of English README and legal notices untouched.
- Verify `python3 site/build.py` output is committed and `scripts/check_public_brand.py` runs in CI after merge.

### Issue 7 — Visual / GIF pipeline follow-ups
- Current sources:
  - Hero: `site/index.html` → `docs/assets/heffy-product.png` (Chromium headless, 1600×1000).
  - OG: `site/index.html` → `site/assets/img/og.png` (1200×630).
  - Demo GIF: `docs/assets/heffy-demo.gif` generated from `site/assets/loops/02-invoices-to-anna-desk.mp4` with ffmpeg palette (`fps=12,scale=816:-1`, 489 KB); poster `docs/assets/heffy-demo-poster.png`.
  - Diagrams: `docs/diagrams/*.html` + `diag.css` → `docs/assets/heffy-{architecture,safety-flow,update-pipeline}.png` (Chromium headless).
- Follow-ups: add a tiny render script/Make target so visuals don't drift; if a better demo capture exists, re-cut GIF (or use `<video autoplay muted loop playsinline poster=...>` and keep GIF fallback); keep `site/assets/img/og.png` referenced in site meta + GitHub social preview upload separately in repo settings; regenerate OG when copy changes.
- The previous webp recompression was reverted (panel states collapsed to one image); if re-attempted, compare MD5 per file and perceptual diff before committing.

### Issue 8 — Public docs polish
- Translations still carry a "translation of commit 4f0ff43" note and lack 0.2.4 sections (install script, CLI doctor/mcp, local-model option, simple commands); do a proper translation sync after 0.2.5 text freeze.
- The 0.2.4 handoff notes moved to `docs/history/0.2.4/HANDOFF-0.2.4-*.md` (internal Russian notes) in the public repo.
- `docs/install.sh` is legacy; either update artifact naming when macOS/Linux builds return or drop it from docs.

## Open questions for the owner (senior-model decisions)

1. Internal Python package name: `heffy` or `heffy_brain`? (affects imports, pip extras, `-m` module, logs, Protocol labels)
2. Rust crate names: `heffy-*` full rename now, or keep `heffy-app` for this cycle? (binary already `heffy.exe`)
3. Keep wire filename `protocol/heffy-protocol.v1.json` for v1 compatibility, or rename with a compatibility window?
4. macOS/Linux: ship Heffy builds (and rename bundle id/data paths) or keep legacy `docs/install.sh` archived until later?
5. Keep or remove the README fork attribution link to upstream (`walidboulanouar/heffy`) vs the current subtle word-only line?
6. Keep the moved 0.2.4 handoff notes in `docs/history/0.2.4/` before the repo goes public wider?
