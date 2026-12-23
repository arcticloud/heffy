# Heffy architecture

Heffy is a Windows desktop app (`heffy.exe`) with a bundled Python brain. The app, its Rust client core and the brain speak one WebSocket protocol on loopback (`/v1/session`). The brain plans and runs the safety gate; the client captures the screen, reads UI Automation and executes input. No telemetry leaves the PC except calls to the model and speech providers the user picked.

These diagrams are also available as rendered PNGs under [`docs/assets/`](docs/assets/) and as Mermaid source below. The visual language matches [heffy.dev](https://heffy.dev).

## 1. Components

![Heffy architecture diagram](docs/assets/heffy-architecture.png)

```mermaid
flowchart TB
  subgraph Win["Heffy app — heffy.exe (Rust + WebView2)"]
    UI["Desktop UI: onboarding, panel, Settings, History"]
    Overlay["Companion overlay, pointer, confirm card"]
    Secrets["Credential Manager keys + DPAPI safety copy"]
    Helper["Update helper / waiter"]
  end

  subgraph Brain["Local brain — Python 3.13 (bundled)"]
    WS["Session server · /v1/session"]
    Planner["Planner loop"]
    Gate["Safety gate"]
    Voice["Local STT / wake word / TTS / simple commands"]
    MCP["heffy-cli + MCP server"]
  end

  subgraph Client["Client core — Rust"]
    Capture["Capture + UI Automation + password mask"]
    Exec["Executor: mode boundary + input"]
  end

  Providers["Model providers: ChatGPT plan, OpenRouter, OpenAI, Anthropic, Gemini, DeepSeek, Groq, Ollama / LM Studio"]

  Win <-->|"WebSocket JSON protocol"| WS
  WS --> Planner
  Planner --> Gate
  Gate --> Exec
  Capture --> WS
  Exec --> Capture
  Planner --> Providers
  Voice --> WS
  MCP --> WS
  Secrets --> Win
  Helper --> Win
```

Key pieces:

- **Heffy app (`clients/windows-app`)** — Windows UI, overlay, hotkeys, Credential Manager, brain host, update helper. Keys live in Credential Manager under `dev.heffy.app/`; the brain is started with an allow-listed environment and a kill-on-close job.
- **Local brain (`src/heffy`, Python 3.13)** — WebSocket session server, planner loop, safety gate, local speech and wake word, simple commands without a model, routines, MCP server and `heffy-cli`.
- **Rust clients (`clients/core`, `clients/windows`, `clients/windows-app`)** — capture, UI Automation, privacy masking, input backends and mode enforcement (`dry-run`, `background`, `drive`, `guide`). Crate/bin names are still `heffy-*` pending the internal rename.
- **Providers** — cloud APIs or local Ollama/LM Studio; when a local model and local speech are chosen, nothing leaves the PC.
- **Data** — settings in `%APPDATA%\Heffy`, history/logs/updates in `%LOCALAPPDATA%\Heffy`, brain data and models in `%USERPROFILE%\.heffy`.

## 2. Request, safety and acting flow

![Heffy request, safety and acting flow diagram](docs/assets/heffy-safety-flow.png)

```mermaid
flowchart TD
  Ask["Request: Ctrl+Space, 'Heffy ...', panel text, routine, heffy-cli"] --> Capture["Capture screenshot + UI Automation; mask password fields; hold stale frames"]
  Capture --> Plan["Plan next step: local simple command or model"]
  Plan --> Gate{"Safety gate: deny rules, always-confirm rules, risk score, risky target-name floor"}
  Gate -->|Deny| Deny["Stop command and explain"]
  Gate -->|Confirm| AskUser["Dangerous-step gate: ask in panel; default No; only own mouse click answers; Esc twice stops"]
  Gate -->|Allow| Mode{"Mode gate"}
  AskUser -->|Yes| Mode
  AskUser -->|No| Deny
  Mode -->|Dry-run| Dry["Record plan, touch nothing"]
  Mode -->|Guide| Guide["Point and explain, never act"]
  Mode -->|Background| Bg["Act inside one bound app; pointer stays free"]
  Mode -->|Drive| Drive["Real mouse and keyboard; consent required in Settings; user touch stops"]
  Dry --> Next["Verify result, plan next step"]
  Guide --> Next
  Bg --> Exec["Client checks target app, freshness, own windows; executes"] --> Next
  Drive --> Exec
  Next -->|More steps| Capture
  Next -->|Done / stopped / question| End["History records counts and outcomes, not typed text"]
```

Mode notes:

- **New-install default:** setup asks once — **Do it for me** (Background, recommended) or **Only show me** (Dry-run). `heffy-cli` still runs in Dry-run unless another mode is requested.
- **Dangerous-step gate:** sending, deleting, paying, entering credentials and terminal commands ask first. Some steps always ask even with confirmations off: quit/close shortcuts, terminal/Run/Task Manager typing, opening programs or scripts. In Dry-run a confirm verdict is reported as "would ask".
- **Esc twice** stops everything; in Drive and Dry-run, touching the mouse or keyboard also stops the run.
- **Password privacy:** frames are masked through UI Automation before sending; if the app cannot tell where a password field is, that frame is not sent.

## 3. Install and update trust pipeline

![Heffy install and update trust pipeline diagram](docs/assets/heffy-update-pipeline.png)

```mermaid
flowchart TD
  subgraph Release["Release (maintainer PC + GitHub)"]
    Tag["Tag vX.Y.Z (versions agree)"] --> Build["Build MSI on clean PC; optional Authenticode"]
    Build --> Sign["Sign heffy-update.json with offline Ed25519 key → .sig; manifest has SHA-256 + size"]
    Sign --> Upload["Upload MSI + SHA256SUMS + manifest + .sig to GitHub release"]
  end

  subgraph First["First install (scripts/install.ps1)"]
    Sums["Read SHA256SUMS"] --> Folder["Secure held folder (ACL, no links)"] --> Hold1["Hold file handle + check SHA-256"] --> MSI1["System32 msiexec.exe with UAC once"] --> Installed["Program Files Heffy + Start menu"]
  end

  subgraph Update["In-app update (app + brain helper)"]
    Check["Check now or opt-in daily GitHub API; HTTPS GitHub hosts only"] --> Verify["Verify Ed25519 signature with public key shipped in build; require newer version"]
    Verify --> Stage["Stream MSI into held %LOCALAPPDATA% Heffy updates folder; size cap + SHA-256"]
    Stage --> Held["Staged: re-verified on each start; waits for Quit or Restart; never restarts itself"]
    Held --> Waiter["Waiter copy of heffy.exe holds files; brain re-verifies manifest + MSI ProductVersion"]
    Waiter --> MSI2["System32 msiexec.exe /i ... /passive /norestart"]
    MSI2 --> App["New Heffy opens (only on Restart)"]
  end

  Upload --> Sums
  Upload --> Check
```

Trust rules, matching [`docs/releasing-updates.md`](docs/releasing-updates.md) and `clients/windows-app/src/update/`:

- Updates require `heffy-update.json` plus `heffy-update.json.sig`, signed with an offline Ed25519 key. The public key is shipped in `src/heffy/update_keys.json`; no key in the build means no verified updates (fail closed).
- The manifest version must be strictly newer, and the installer's size and SHA-256 must match the manifest before it is kept, and again right before install.
- Staging is a held folder under `%LOCALAPPDATA%\Heffy\updates` (ACL: user, Administrators, SYSTEM; no links). The waiter copy of `heffy.exe` holds the files open while `System32\msiexec.exe` runs.
- The app never restarts itself: an update installs when the person quits Heffy or presses **Restart**.
