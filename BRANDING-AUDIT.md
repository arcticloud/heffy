# Branding audit

Branch: `branding/heffy-public` (based on `arcticloud/heffy-024`, 0.2.4)
Scope: repo fully renamed to Heffy; only the single README attribution line keeps the upstream name.

## What changed in this pass

### Public surface (user-facing)

- **README.md**: Heffy hero image (`docs/assets/heffy-product.png`), demo GIF (`docs/assets/heffy-demo.gif`), architecture diagram and link to `ARCHITECTURE.md`; fixed the default-mode claim (setup asks once — **Do it for me** / Background recommended, or **Only show me** / Dry-run; `heffy-cli` still defaults to Dry-run); all repo links point to `arcticloud/heffy`; exactly one subtle attribution line at the very end: `Heffy began as a fork of the upstream project by Walid Boulanouar (MIT).`
- **docs/i18n/README.*.md** (10 translations): removed the Heffy attribution paragraph; added the Heffy hero image; updated repo links (already `arcticloud/heffy`); fixed the two stale claims: start-mode default (setup recommends Background) and self-update (signed update manifest, installs on Quit/Restart). Remaining `heffy` hits are only Cargo crate names (`heffy-app`, `heffy-windows`).
- **Architecture docs**: new `ARCHITECTURE.md` with 3 Mermaid diagrams (components, request/safety/acting flow, install/update trust pipeline) and 3 rendered PNGs:
  - `docs/assets/heffy-architecture.png`
  - `docs/assets/heffy-safety-flow.png`
  - `docs/assets/heffy-update-pipeline.png`
  Sources live in `docs/diagrams/{architecture,safety-flow,update-pipeline}.html` + `diag.css` (site visual system: night, cobalt, mono pills, Funnel/JetBrains Mono).
- **Site**: replaced the old white/pink site with the current Heffy design (dark night palette, cobalt accent, Funnel typography, origami-plane companions, loop videos) from `C:/ft-site/deploy` / heffy.dev; new Heffy favicon + 180px touch icon (origami plane, no old upstream mascot); added 1200×630 `site/assets/img/og.png` and OG/Twitter meta tags; `site/index.html` is now static and `site/build.py` validates it.
- **Visuals**: `docs/assets/heffy-product.png` and `docs/assets/heffy-demo.gif` + poster regenerated from the new Heffy site design and loop `02-invoices-to-anna-desk`; dark/cobalt diagrams in `docs/diagrams/*.html` + `diag.css`; sources kept in `docs/diagrams/`.
- **WebP recompression**: reverted all `site/assets/img/*.webp` recompression. The previous pass collapsed all four `panel-*.webp` files to the same image (identical MD5, 15192 bytes) and changed `screen-confirm-800.webp` visibly (RMSE ~0.24); originals are back. Kept `og.png` (new Heffy card).
- **docs/install.sh**: clearly marked **LEGACY** (upstream macOS/Linux script; Heffy preview is Windows-only, points to `scripts/install.ps1` and README); repo URL updated to `arcticloud/heffy`; legacy asset names (`Heffy-macOS.dmg`, etc.) and `HEFFY_*` env vars kept so existing tests still pass.
- **CONTRIBUTING.md / SECURITY.md / clients docs**: fixed "Dry-run stays the default" rule (setup recommends Background; CLI stays Dry-run); fixed stale `Heffy's` brand words in `clients/windows/README.md`; `clients/MONOREPO.md` now says Heffy; added a note that internal source names are still `heffy` and tracked in `BRANDING-TASKS.md`; SECURITY `/tmp` command references labeled as internal CLI names.
- **Verification**: added `scripts/check_public_brand.py` (Markdown/HTML relative assets, site build, public Heffy grep/allowlist, legacy script, old URLs, required visuals/Mermaid).

### Legal (unchanged on purpose)

- `LICENSE` keeps both copyright lines (`Heffy contributors` + `Heffy contributors`).
- `clients/windows/packaging/THIRD-PARTY-NOTICES.txt` keeps the Heffy section and `https://github.com/walidboulanouar/heffy`; `tests/test_brand.py` asserts it.
- `clients/windows/packaging/LICENSE.txt` (shown in the app) stays Heffy-only.

## Remaining `heffy` references (exact counts)

Measured with `git grep -I -i heffy` on the tree **excluding `BRANDING-AUDIT.md` and `BRANDING-TASKS.md`** (which deliberately mention the old name):
**4,521 matching lines in 652 files**.

| Category | Lines | Files |
|---|---:|---:|
| Python tests & fixtures (`tests/`, `benchmarks/`) | 1,869 | 235 |
| macOS Swift app (`app/`) — targets `HeffyApp`, `HeffyClient`, `FixtureApp`, bundle names | 824 | 167 |
| Rust/Swift clients other (`clients/core`, `protocol`, `windows`, `linux`, `brain`, docs, scripts) | 800 | 106 |
| Rust Windows desktop app (`clients/windows-app`) | 444 | 48 |
| Python package sources (`src/heffy/*`) | 255 | 55 |
| `scripts/` (build/CI/release scripts, `check_public_brand.py`) | 142 | 12 |
| Build/config (`Makefile`, `pyproject.toml`, `.env.example`) | 38 | 3 |
| Legacy `docs/install.sh` | 38 | 1 |
| `docs/history/0.2.4/HANDOFF-0.2.4-*.md` internal handoff docs | 34 | 2 |
| `.github/` CI workflows | 24 | 2 |
| Translated READMEs (`docs/i18n/`) — crate names only | 20 | 10 |
| Root public docs (`README.md`, `CONTRIBUTING.md`, `SECURITY.md`, `BENCHMARKS.md`, `ARCHITECTURE.md`) | 14 | 5 |
| Protocol schema/keys (`protocol/`) | 11 | 3 |
| Legal (`LICENSE`, `THIRD-PARTY-NOTICES.txt`) | 5 | 2 |
| `docs/releasing-updates.md` (`src/heffy/update_keys.json` path) | 3 | 1 |
| `site/` | 0 | 0 |

### Remaining public-surface hits after this pass

- `README.md`: 2 Cargo crate names in build/test commands (`heffy-app`, `heffy-windows`) + the single attribution line.
- `docs/i18n/README.*.md`: only `heffy-app` / `heffy-windows` in build/test commands.
- `site/` (HTML, src, concepts, alternatives, llms.txt): **zero**.
- `ARCHITECTURE.md`: internal paths/names only (`src/heffy`, `heffy-*` noted as pending rename).
- `docs/install.sh`: 38 lines, all under the **LEGACY** header (legacy asset names, env vars, macOS app name).
- `LICENSE`, `THIRD-PARTY-NOTICES.txt`: legal attribution.
- `CONTRIBUTING.md`: internal package path, protocol filename, crate/env note.
- `SECURITY.md`: `heffy connect`, `heffy run` internal command names.
- `BENCHMARKS.md`: `HEFFY_MODELS_DIR` env var.
- `clients/*`: technical crate/binary/env names in READMEs (`heffy-app`, `heffy-windows.exe`, `HEFFY_*`, `heffy serve`, etc.); no stale "Heffy's" brand sentences left.
- `protocol/`: filename `heffy-protocol.v1.json`, `$id` `urn:heffy:protocol:v1`, title "Heffy client-brain protocol v1", examples (`Heffy.app/0.2`, `heffy/0.2`) and `keys.v1.json` about text (asserted by tests).
- `docs/releasing-updates.md`: `src/heffy/update_keys.json` path.
- `docs/history/0.2.4/HANDOFF-0.2.4-*.md`: internal working paths/crates (public repo files, but handoff notes).

## Checks run

```text
python3 scripts/check_public_brand.py     # all public branding checks passed
python3 site/build.py                     # validates the static site/index.html
sh -n docs/install.sh                     # syntax ok
git diff --stat
```

No code paths changed; no Python/Rust test environment was installed in this sandbox (pytest/heffy not present), so only docs/site/script checks + install.sh smoke were run here. `tests/test_install_script.py` expectations (legacy asset names, env vars) were preserved.
