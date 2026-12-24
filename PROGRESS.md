# Progress

Last updated: 24 December 2026. Phase 0, the Windows prototype.

## Who is in charge

**Our own Rust program is the manager.** It decides what happens. It plans, checks the rules, asks you, guards the wallet, keeps the memory and writes the log.

- **Simple commands use no AI.** "Open Chrome", "pay", "delete this file" and "stop" run in our own code.
- **Bigger everyday requests** can use a small, cheap planning model. You do not have one connected yet. See "What does not work yet".
- **Claude Code and Codex are only workers.** They get hard coding jobs and nothing else. They cannot see the wallet, change the rules or say yes for you.
- **If Claude Code is missing, everything else still works.** Tests prove this.
