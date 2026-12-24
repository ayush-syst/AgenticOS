# Progress

Last updated: 24 December 2026. Phase 0, the Windows prototype, works.

## Your laptop is safe: permanent rule

**Your main laptop always stays a normal Windows laptop.** This holds for all phases.

- We never erase, replace, format or split up your disk. We never set up dual-boot. We never change how Windows starts.
- **Phase 0** is a normal Windows app. You can remove it like any other app.
- **Phases 1, 2 and 3** run only in a virtual machine, from a USB stick that does not install anything, or on a spare laptop.
- Only you can change this rule, in clear words, after a backup was made and checked.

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

To get a newer version: double-click the new **MascotSetup**. It keeps your memory and receipts.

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

- **Free talk.** "Write me a poem" needs a planning model, and none is connected. The mascot says so. I proposed a free one. I download it only after your yes.
- **Real sending and posting.** There is no email or blog account. The mascot makes a draft, and you press Send.
- **Real money.** Test money only, as you asked.
- **Codex.** It is not installed here, so I tested it only with a stand-in.
- **Your voice.** It understands a computer voice, and holding **Talk** turns the microphone on. Nobody has tried it with a real person yet. Wait for "Listening" before you talk. Keep the mouse on the window while you hold the button, because leaving the window turns the microphone off.
- **The box for new code is not perfect.** Code that Claude made cannot change your files when its tests run. But it can read them and use the internet. The mascot tells you this before you say yes.
- **It is not an operating system yet.** That is Phase 1 and 2.

## Checked on this laptop

- All automatic tests pass. They now also run by themselves each time Claude finishes a change.
- All 7 tests from the plan passed in the real window, with the real Claude Code and the real Chrome.
- Install, update and uninstall work without administrator rights.
- A code review and a security review are done, and the problems they found are fixed.

## I need you for

**The planning model:** say yes or no to the free download.

You already decided:

- The project on GitHub stays public for now, so Muse can check it.
- No license yet, so nobody may reuse the code.
- The final name comes later. "Mascot OS" is a placeholder.
