# Agentic OS

A small desktop agent you talk to. It plans, does real work, asks before anything risky, and keeps a receipt for everything.

"Mascot OS" is only a working name. All money in it is test money. There are two versions, built from the same core:

- **Phase 0, the Windows app.** It works today.
- **Phase 1, the appliance.** A small system that starts straight into the mascot. It runs only in a virtual machine for now. Its kernel is Linux, as scaffolding: see [DECISIONS.md](DECISIONS.md), entry 17. So it is not our own operating system yet.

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
| `crates/voice` | Push to talk, the offline speech model, and the speaking voice |
| `crates/mascot-ui` | The window, and the installer for Windows |
| `crates/thinker` | Runs the planning model inside the appliance |
| `crates/os-shell` | The appliance: the first process, the screen, the keyboard and the mouse |
| `crates/os-boot` | The appliance's loader, started by the computer's firmware |
| `crates/disk-keys` | How the password and the recovery code open the disk, for Linux and for our own kernel |
| `crates/os-core` | Our own kernel (Phase 2). It will replace Linux in the appliance |
| `crates/os-update` | The rules for a new version of the system, for the loader, for Linux and for our own kernel |
| `crates/os-program` | Programs for our own kernel, also the drivers, the one that keeps the files, and the helper that lets programs for Linux run there |
| `crates/os-image` | Builds the appliance's disk image, as a normal file |

## Build and test

You need Windows 10 or 11 and [Rust](https://rustup.rs). The tests also need Python and Chrome or Edge. The speech model is not in this repo, so fetch it once (166 MB).

```powershell
scripts\get-ears.ps1             # the speech model, with checksums
cargo test                       # all tests, with stand-ins for Claude Code and the AI model
cargo test -- --ignored          # the real Claude Code, Wikipedia, Ollama and the microphone
scripts\build-installer.ps1      # makes dist\MascotSetup.exe
scripts\test-installer.ps1       # installs it for real, checks it, removes it
scripts\demo.ps1                 # the 7 acceptance tests in the real window, with pictures
```

### The appliance

One script gets the base files (270 MB, checked by checksum), builds the image and starts it in QEMU. It installs nothing in Windows and never touches a real disk. The user's data is on an encrypted disk for the virtual machine, which is the normal file `disk\mascot.img` (it holds up to 1 GB). The first start asks for a new password. The planning model is a copy of `lfm3:1.7b` from [Ollama](https://ollama.com) on the same computer. Without it, or with less than 3 GB of free memory, only clear commands work.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\appliance.ps1        # build it and start it in a window
powershell -ExecutionPolicy Bypass -File scripts\appliance.ps1 own    # the same with our own kernel, without Linux
powershell -ExecutionPolicy Bypass -File scripts\appliance.ps1 test   # the acceptance tests, inside the virtual machine
```

![The appliance in the virtual machine asks before it pays](docs/pictures/appliance.png)

## Read more

- [PROGRESS.md](PROGRESS.md): what works and what does not, in simple words
- [SPEC.md](SPEC.md): the full plan
- [DECISIONS.md](DECISIONS.md): what was decided and why
- [docs/VOICE-TEST.md](docs/VOICE-TEST.md): how well it hears, and how to test it with your own voice
- [docs/PRIVACY.md](docs/PRIVACY.md): what stays on your computer and what leaves it
