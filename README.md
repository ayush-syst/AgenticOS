# Agentic OS

A small desktop agent you talk to. It plans, does real work, asks before anything risky, and keeps a receipt for everything.

"Mascot OS" is only a working name. This is **Phase 0**: a prototype that runs on Windows. It is not an operating system yet. All money in it is test money.

![The real prototype doing the seven tests of Phase 0](docs/pictures/demo.gif)

## Try it

1. Build the installer (see below), then open `dist\MascotSetup.exe`. It needs no administrator.
2. Click the mascot at the bottom right of the screen.
3. Follow [docs/DEMO.md](docs/DEMO.md).

## What is where

| Folder | What it does |
|---|---|
| `crates/agent-core` | The manager: router, planner, skills, approvals, the background service |
| `crates/policy-engine` | The rules. Nothing runs without a permit from here |
| `crates/wallet-service` | Test money, limits, receipts, freeze |
| `crates/storage` | Encrypted files, memory, the log that shows tampering |
| `crates/tool-runtime` | Files, apps, Chrome, Wikipedia, the pretend shop |
| `crates/worker-adapters` | Claude Code, Codex and the planning model |
| `crates/voice` | Push to talk and speech, offline |
| `crates/mascot-ui` | The window and the installer |

## Build and test

You need Windows 10 or 11 and [Rust](https://rustup.rs). The tests also need Python and Chrome or Edge.

```powershell
cargo test                       # all tests, with stand-ins for Claude Code and the AI model
cargo test -- --ignored          # the real Claude Code, Wikipedia and the speakers
scripts\build-installer.ps1      # makes dist\MascotSetup.exe
scripts\test-installer.ps1       # installs it for real, checks it, removes it
scripts\demo.ps1                 # the 7 acceptance tests in the real window, with pictures
```

## Read more

- [PROGRESS.md](PROGRESS.md): what works and what does not, in simple words
- [SPEC.md](SPEC.md): the full plan
- [DECISIONS.md](DECISIONS.md): what was decided and why
- [docs/PRIVACY.md](docs/PRIVACY.md): what stays on your computer and what leaves it
