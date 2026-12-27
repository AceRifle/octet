# Octet

**One native app and terminal harness for all your AI coding agents.**

Octet runs Claude, GPT, Gemini, and other coding AIs side by side from a single desktop app (Windows and macOS), a terminal UI (`octet` on Windows, macOS, and Linux), and a phone app (Android and iOS). Connect the services you already pay for — using official vendor CLIs for subscriptions or your own API keys — and run any number of coding threads in parallel with isolated git workspaces, review, undo, failover, and cross-device sync.

- **Windows:** Native desktop app (Tauri + Rust) and terminal CLI (`octet`).
- **macOS:** Native desktop app (`.dmg` / `Octet.app`, Tauri + Rust) and terminal CLI (`octet`) for Apple Silicon and Intel Macs. *(Built and checked on CI; not yet run on a physical Mac.)*
- **Linux:** Terminal CLI (`octet`) and headless hub/worker node for [Octet Connect](docs/GUIDE.md#octet-connect). *(Built and tested on CI; not yet run on a real Linux server.)*
- **Android & iOS:** Phone app connected to your machines through Octet Connect, with voice dictation (and background notifications on Android). *(Android tested in an emulator; iOS built unsigned for the iOS Simulator on CI; neither has been run on a physical phone yet.)*

> Looking for full setup details, CLI commands, security notes, or known limitations? See the **[Full Guide](docs/GUIDE.md)**.

---

## Highlights

- **Bring your own subscriptions or API keys** — Drives official vendor CLIs (Claude Code, Codex, Antigravity, and ACP agents) in per-account profile folders without ever touching your subscription tokens. API keys are kept in the system key store and never written to Octet's database or logs.
- **Multiple accounts, usage tracking, and failover** — Connect several accounts per provider, inspect live rate limits, and set up [Model Profiles](docs/GUIDE.md#when-usage-runs-out-failover-and-model-profiles) so long tasks keep going across models or accounts when usage runs out.
- **Unlimited parallel threads** — Every active thread runs in its own background runner process, so closing the app, losing SSH, or updating Octet never stops running work.
- **Git worktrees, diff review, and checkpoints** — Give a thread its own git worktree copy, review inline or side-by-side diffs with line comments, commit/merge/open PRs, and rewind both conversation and files to earlier checkpoints.
- **Sub-agents, skills, MCP, and hooks** — Use built-in or custom agents, `/commands`, skills, working rules, project-scoped hooks, MCP tool servers, and named secrets that the AI can invoke without reading their values.
- **Built-in browser, Computer Use, voice dictation, and safety guards** — Let threads inspect and test local web apps in a dedicated browser pane, opt in per machine to watchable desktop [Computer Use](docs/GUIDE.md#computer-use-controlling-desktop-apps) (accessibility first, per-app approvals, permanent blocklists, live Take Over / Emergency Stop, virtual desktops & sandboxes), dictate messages locally or via cloud speech APIs, and block catastrophic shell commands automatically.
- **Octet Connect** — Reach all your computers from Windows, macOS, Android, or iOS over Tailscale (`tailscale serve`) or a Cloudflare Tunnel (custom domain), with end-to-end encrypted messaging, synced settings, and an offline mirror of your threads.

---

## Supported services

| Service | Connection | Status |
|---|---|---|
| **Claude** (Claude Code) | Subscription (`claude`) | Tried with the real program |
| **ChatGPT** (Codex) | Subscription (`codex`) | Tried with the real program |
| **Gemini** (Antigravity) | Subscription (`agy acp` / headless) | Tried with the real program (1.5.17); some edge cases still untried |
| **Cursor**, **OpenCode**, **GitHub Copilot**, **Kimi Code**, **Grok** | Subscription (ACP) | Tested against a stand-in; not yet tried with the real programs |
| **Anthropic**, **OpenAI**, **Gemini**, **xAI**, **Moonshot (Kimi)**, **OpenRouter**, **OpenAI-compatible** | API key (Octet's own agent loop) | Tested against a stand-in; not yet tried with real keys |

See [Which services work, and how sure we are](docs/GUIDE.md#which-services-work-and-how-sure-we-are) and [What only you can try](docs/GUIDE.md#what-only-you-can-try) for the full breakdown. If something misbehaves against a real provider, please report it in [Issues](https://github.com/AceRifle/octet/issues).

---

## Quick start

### Windows & macOS (Desktop app + CLI)

- **Windows:** Download `Octet-Setup.exe` from the [latest release](https://github.com/AceRifle/octet/releases/latest) and run it (no administrator rights needed; installs both the app and the `octet` CLI).
- **macOS:** Download `Octet-aarch64-apple-darwin.dmg` from the [latest release](https://github.com/AceRifle/octet/releases/latest), drag `Octet.app` to Applications, and open it (unsigned builds require Right-click → Open or `xattr -cr /Applications/Octet.app` on first launch; opening the app also installs the `octet` CLI).
- Open **Settings → Accounts** to sign in with a subscription or add an API key. Octet can install Claude Code, Codex, and Antigravity with their makers' official installers if they are missing.
- Pick a project folder (or *No project folder*), type a task, and press Enter.

### Linux, macOS, or Windows terminal

```sh
# Linux or macOS
curl -fsSL https://raw.githubusercontent.com/AceRifle/octet/main/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/AceRifle/octet/main/install.ps1 | iex
```

Then open a new shell, connect an account, and launch Octet inside any project folder:

```sh
octet account add claude      # or codex, antigravity, openai-api, anthropic-api, ...
octet
```

### Android & iOS

- **Android:** Install `Octet.apk` from the [latest release](https://github.com/AceRifle/octet/releases/latest) (or straight from your Connect hub) and scan the pairing QR code. See [The phone app (Android)](docs/GUIDE.md#the-phone-app-android).
- **iOS:** Build and install via Xcode on a Mac (`npm run build:ios:sim` in `apps/mobile` for the iOS Simulator, or sign with your Apple ID / TestFlight for a physical iPhone), then scan the pairing QR code.

---

## How it works

Octet keeps its core in Rust and runs locally with **no open network ports** unless you explicitly enable Octet Connect (and even then, the hub binds `127.0.0.1` only).

| Process | Role |
|---|---|
| **Window** (desktop app or `octet` TUI) | The interface you look at — safe to close at any time. |
| **Engine** | Lightweight local coordinator (starts automatically). |
| **Runner** (one per active thread) | Owns that thread's AI process and append-only event log. |
| **Connect & Link** *(optional)* | Encrypted hub (`127.0.0.1`) and outbound machine links for multi-device access and offline conversation mirroring. |

All local data lives in `~/.octet`.

---

## Documentation

| Guide | What's inside |
|---|---|
| **[Full Guide](docs/GUIDE.md)** | Complete manual: [Accounts](docs/GUIDE.md#accounts) · [Installing AI programs](docs/GUIDE.md#installing-the-ai-programs) · [The app](docs/GUIDE.md#the-app) · [Working with a thread](docs/GUIDE.md#working-with-a-thread) · [Failover & Model Profiles](docs/GUIDE.md#when-usage-runs-out-failover-and-model-profiles) · [Sub-agents](docs/GUIDE.md#sub-agents) · [MCP](docs/GUIDE.md#tool-servers-mcp) · [Projects & Git](docs/GUIDE.md#projects) · [Octet Connect](docs/GUIDE.md#octet-connect) · [Phone app](docs/GUIDE.md#the-phone-app-android) · [Browser](docs/GUIDE.md#a-browser-the-ai-can-use) · [Computer Use](docs/GUIDE.md#computer-use-controlling-desktop-apps) · [Dictation](docs/GUIDE.md#dictation) · [CLI Commands](docs/GUIDE.md#commands) · [Known limitations](docs/GUIDE.md#known-limitations) |

---

## Building from source

Requires **Rust (stable)**; the desktop app also requires **Node.js** (Windows and macOS).

```sh
# CLI, engine, and runner
cargo build --release
cargo test

# Desktop app (Windows or macOS)
cd apps/desktop && npm ci && npm run build
cargo build --release -p octet-desktop
```

For local speech dictation (`--features speech`), Android APK builds/signing, release workflows, and test environment switches, see [Building from source](docs/GUIDE.md#building-from-source) and [Releases](docs/GUIDE.md#releases).

---

## Repository layout

| Path | Description |
|---|---|
| `crates/` | Rust workspace (`octet-core`, `octet-backend`, `octet-runner`, `octet-engine`, `octet-accounts`, `octet-routing`, `octet-update`, `octet-workspace`, `octet-sandbox`, `octet-speech`, `octet-connect`, `octet-window`, `octet-browser`, `octet-computer`, `octet-cli`) |
| `apps/desktop/` | Windows and macOS Tauri desktop shell (`src-tauri/`) and shared React/TypeScript UI (`src/`) |
| `apps/mobile/` | Android and iOS Tauri shell (`src-tauri/`) reusing `apps/desktop/src`, plus build/sign/smoke scripts |
| `builtin/` | Built-in sub-agents, skills, `/init`, and default working rules |
| `tests/fake-agent/` | Offline stand-in simulating vendor CLIs and API providers for automated tests |
| `docs/` | Full user guide (`GUIDE.md`) |

See [Repository layout](docs/GUIDE.md#repository-layout) for the full per-crate breakdown.
