# Progress

Last updated: 24 December 2026. Phase 0, the Windows prototype, works.

## Who is in charge

**Our own Rust program is the manager.** It decides what happens. It plans, checks the rules, asks you, guards the wallet, keeps the memory and writes the log.

- **Simple commands use no AI.** "Open Chrome", "pay", "delete this file" and "stop" run in our own code.
- **Bigger everyday requests** can use a small, cheap planning model. You do not have one connected yet. See "What does not work yet".
- **Claude Code and Codex are only workers.** They get hard coding jobs and nothing else. They cannot see the wallet, change the rules or say yes for you.
- **If Claude Code is missing, everything else still works.** Tests prove this.

## What to click

1. Open the folder `C:\dev\AgenticOS\dist` and double-click **MascotSetup**.
2. Windows may show a blue warning, because the program is not signed. Click **More info**, then **Run anyway**.
3. Say Yes. The blue mascot appears at the bottom right. Click it.
4. Follow the list in [docs/DEMO.md](docs/DEMO.md). It takes about 10 minutes.

To remove it: Windows Settings > Apps > Mascot > Uninstall.

## What works

| You say | What happens |
|---|---|
| "Run Claude and make this small project" | It asks, makes the project, runs the tests, and shows which files are new |
| "Research this topic and make a summary file" | It saves Wikipedia sources and a summary with links |
| "Pay for this test item" | It checks your limits, asks, pays with **test money**, and gives a receipt |
| "Delete this file", "Send this message", "Publish this" | It always asks first |
| "Stop" | All work ends in about a second |
| "Open Chrome and do this" | It opens its own Chrome, fills in forms, and asks before it presses a button |
| "Order a pizza for me" | It asks for the pizza, the address and a yes, then makes a **pretend** order |

It also has a memory you can read and delete, a log that shows if somebody changed it, and a button that freezes the wallet.

## What does not work yet

- **Free talk.** "Write me a poem" needs a planning model, and none is connected. The mascot says so. To fix it, you can let me download a free model, or connect a cheap online one.
- **Real sending and posting.** There is no email or blog account. The mascot makes a draft, and you press Send.
- **Real money.** Test money only, as you asked.
- **Codex.** It is not installed here, so I tested it only with a stand-in.
- **Your voice.** It understands a computer voice, and holding **Talk** turns the microphone on. Nobody has tried it with a real person yet. Wait for "Listening" before you talk.
- **The box for new code is not perfect.** Code that Claude made cannot change your files when its tests run. But it can read them and use the internet. The mascot tells you this before you say yes.
- **It is not an operating system yet.** That is Phase 1 and 2.

## Checked on this laptop

- All automatic tests pass.
- All 7 tests from the plan passed in the real window, with the real Claude Code and the real Chrome.
- Install, update and uninstall work without administrator rights.
- A code review and a security review are done, and the problems they found are fixed.

## I need you for

1. **The planning model:** a free download, or an online one with a key.
2. **The final name.** "Mascot OS" is a placeholder.
3. **The license.** This is a legal choice. Until you choose, nobody else may use the code.
4. **Public or private.** The project on GitHub is public now, so anybody can read the plan.
