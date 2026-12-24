# Decisions

Each entry says what was decided and why. The newest rules win.

## 0. Permanent rule: Ayush's main laptop stays a normal Windows laptop

Ayush set this rule on 24 December 2026. It holds for **all phases** and stands above every other decision here.

**Never, on Ayush's main laptop:**

- erase or replace Windows
- format or repartition a disk
- set up dual-boot
- change the Windows boot setup

Ayush must always be able to use normal Windows.

| Phase | Where it may run |
|---|---|
| Phase 0 | As a normal Windows app |
| Phases 1, 2 and 3, all OS work | Only in QEMU or another virtual machine, from a USB/live image that **does not install**, or on a spare/reference laptop |

This rule changes only if Ayush approves it in clear words, **after** a backup was made and checked. No worker, model, script or document can give that approval.

## 1. Our Rust manager is in charge. Claude Code is not the brain.

Ayush set this rule on 24 December 2026.

| Part | Who does it |
|---|---|
| Router, planner interface, policy, approvals, wallet limits, memory, tools, audit log, verifier | **Our Rust code** |
| Simple commands ("open Chrome", "delete this file", "pay", "order a pizza", "battery?") | **Our Rust code, with no AI model at all** |
| Everyday planning of free text, choosing the next step on a web page, writing a summary | A **cheap or local model** behind our adapter |
| Hard coding tasks | **Claude Code or Codex**, as workers only |

What follows from this:

- The router tries our own rules first. It asks a model only when no rule fits.
- A model or worker only returns text. Our code reads that text as data, checks it against a fixed list of steps, and sends every step through the policy engine.
- If Claude Code is missing, everything except coding still works.
- If no model is connected, every simple command still works. For anything else the agent says what is missing.
- Tests hold these promises. See "The manager is in charge" in `crates/agent-core/tests/acceptance.rs`.

## 2. A tool cannot run without a permit

Every tool takes a `Permit`. Only the policy engine can make one, for one exact action. Code that skips the policy does not compile. What the user approved is exactly what runs.

## 3. Coding workers are boxed in

- Claude Code runs with `--restricted`: it gets file tools only, inside the chosen folder. It has no shell, no web and none of Ayush's connectors.
- Our code runs the project's tests, not the worker. New code runs on a copy of the project, at Windows "low integrity". It cannot change Ayush's files, the wallet, the rules or the log. It cannot read the agent's own data.
- **Known gap:** that new code can still read Ayush's other files and use the internet. The approval card says so. A stronger box is Phase 1 work.
- **Known gap:** Claude Code itself runs as a normal program of Ayush's. We rely on its own `--restricted` mode to keep it in the folder.

## 4. The model adapter

One adapter speaks the common "chat completions" format. The same code works with a local model (Ollama) and with cheap cloud models such as DeepSeek. Tests use a mock model server that speaks this format, so they run the real adapter.

- A model on this computer needs no approval, because nothing leaves.
- A cloud model needs a key. The first use asks. Private data asks every time. Card numbers, passwords and keys are never sent.
- Ollama can also list models that run on Ollama's own servers. Those count as cloud models, and the agent never picks one by itself.
- A cloud model also sees the text of the web page it works on. Secrets, Ayush's private notes and other values in text boxes are blanked out. Pages of the home network are never shown to it.
- A web page can carry hidden orders for the model. So an address that the model wrote itself needs a yes when it leads to another website.

## 5. Research uses open sources

The research skill searches Wikipedia through its public interface and saves a copy of each source. If Wikipedia says "too many requests", it waits as long as Wikipedia asks and tries again. It does not scrape search engines. Without a model, the summary is made of the sources' own opening lines, and it says so.

## 6. Payments always ask in Phase 0

The spec says "approval above a threshold" and also "dangerous actions always ask". So the threshold exists and starts at ₹0. Every payment asks until Ayush raises it. Hard limits cannot be lifted by a yes.

## 7. Deleting means the Recycle Bin

## 8. Sending and publishing make a draft

The agent has no email or posting account yet, and creating one needs Ayush. After a yes it saves a draft and offers to open the mail app. It says "not sent".

## 9. Chrome uses its own profile

The agent opens Chrome with a separate profile, so it never touches Ayush's own tabs, logins or history. It never types passwords and never solves CAPTCHAs. It stops and says so.

## 10. Storage is encrypted files

Windows encrypts them for Ayush's Windows account (DPAPI). There is no database, because the data is small. The log is a chain: each line carries the fingerprint of the line before it, so a changed or removed line shows up.

## 11. The window is Rust (egui)

It is one small program with no web engine inside, and it can later draw straight to a screen without Windows. The cost is a plainer look and weaker support for complex scripts.

## 12. Voice is offline

Push-to-talk and the speaking voice use the speech engines already in Windows. No sound leaves the computer. The cost is that it hears less well than cloud speech.

## 13. Our own installer

One file, `MascotSetup.exe`, is the window, the service, the installer and the uninstaller. It installs for one Windows user and needs no admin rights. It is not signed, because signing needs a paid certificate in a legal name. So Windows may show a blue warning the first time.

Removing the Mascot always keeps Ayush's own files. It asks before it deletes the agent's memory, receipts and log.

## 14. What this prototype does not protect against

Another program that already runs in Ayush's own Windows account could press the buttons in our window or use the service, as it could with any other app. Workers are kept from this: they get no shell, and new code runs in the low-integrity box. A full fix needs our own OS (Phase 1 and 2).

## 15. The tests run by themselves

When Claude Code finishes work in this project, a hook runs `cargo test`. If a test fails, Claude is sent back once to fix it. If it still fails, Ayush sees a message. The hook skips the run when the code is the same as when the tests last passed. See `.claude/settings.json` and `scripts/test-hook.sh`.

## 16. Decided by Ayush on 24 December 2026

- **The GitHub project stays public for now**, so that Muse can check it.
- **No license yet.** So nobody may reuse the code. People can only read it.
- **The final name comes later.** "Mascot OS" is a placeholder.

## Needs Ayush

- **The planning model.** Nothing is downloaded until Ayush approves one by name.
