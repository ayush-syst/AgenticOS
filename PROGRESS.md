# Progress

Last updated: 24 December 2026.

- **Phase 0, the Windows app:** finished.
- **Phase 1, the system that starts by itself:** the first step works in a virtual machine. More steps follow.

## Your laptop is safe: permanent rule

**Your main laptop always stays a normal Windows laptop.** This holds for all phases.

- We never erase, replace, format or split up your disk. We never set up dual-boot. We never change how Windows starts.
- **Phase 0** is a normal Windows app. You can remove it like any other app.
- **Phases 1, 2 and 3** run only in a virtual machine, from a USB stick that does not install anything, or on a spare laptop.
- Only you can change this rule, in clear words, after a backup was made and checked.

## Phase 1: it starts by itself

There is now a small system that starts straight into the Mascot and its task board. There is no Windows in it, no login and no desktop. It runs inside **QEMU**, a program that plays a computer in a window. Your Windows does not change.

**Try it:** open the folder `C:\dev\AgenticOS` in a terminal and run this line. The first time takes some minutes.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\appliance.ps1
```

Then type, for example, "Pay 20 rupees to Test Shop for a pen". To end it, click **Turn off** or close the window.

**Be honest about what it is.** The Mascot, the manager, the wallet, the rules, the screen and the first program are ours. The kernel, the lowest part that talks to the hardware, is **Linux** for now. Other people wrote it. It is scaffolding, like the poles around a house that is being built. So this is **not yet "completely ours"**. [DECISIONS.md](DECISIONS.md), entry 17, says why, and how we get rid of it later.

| Works in the virtual machine | Not done yet |
|---|---|
| Starts straight into the Mascot | Wi-Fi and network cable |
| Typed commands, mouse and keyboard | Sound and talking |
| Test payments, limits and the wallet freeze | A disk. It forgets everything when it turns off |
| Files: write, read, list, delete with a yes | Encrypted user data that stays |
| Memory notes, rules and the log | Battery and sleep |
| The power button turns it off cleanly | Updates |
| After a crash, the window and the service start again | A web browser and coding workers |
| | A planning model, so only clear commands work |
| | A real laptop. Only the virtual machine is tested |

## Who is in charge

**Our own Rust program is the manager.** It decides what happens. It plans, checks the rules, asks you, guards the wallet, keeps the memory and writes the log.

- **Simple commands use no AI.** "Open Chrome", "pay", "delete this file" and "stop" run in our own code.
- **Bigger everyday requests** go to a small planning model on your own laptop. It is called `lfm3:1.7b` and it is free. It only suggests steps. Our program still checks them and asks you.
- **The ears are something else.** They only turn your voice into text. They do not plan, and the planning model never hears you.
- **Claude Code and Codex are only workers.** They get hard coding jobs and nothing else. They cannot see the wallet, change the rules or say yes for you.
- **If Claude Code is missing, everything else still works.** Tests prove this.

## What to click for the Windows app

1. Open the folder `C:\dev\AgenticOS\dist` and double-click **MascotSetup**.
2. Windows may show a blue warning, because the program is not signed. Click **More info**, then **Run anyway**.
3. Say Yes. The blue mascot appears at the bottom right. Click it.
4. Follow the list in [docs/DEMO.md](docs/DEMO.md). It takes about 10 minutes.

The setup file is now 167 MB, because the ears are inside. To get a newer version: double-click the new **MascotSetup**. It keeps your memory and receipts.

To remove it: Windows Settings > Apps > Mascot > Uninstall.

## What works in the Windows app

| You say | What happens |
|---|---|
| "Run Claude and make this small project" | It asks, makes the project, runs the tests, and shows which files are new |
| "Research this topic and make a summary file" | It saves Wikipedia sources and a summary with links |
| "Pay for this test item" | It checks your limits, asks, pays with **test money**, and gives a receipt |
| "Delete this file", "Send this message", "Publish this" | It always asks first |
| "Stop" | All work ends in about a second |
| "Open Chrome and do this" | It opens its own Chrome, fills in forms, and asks before it presses a button |
| "Open Gmail" | It opens Gmail in your Chrome |
| "Open Claude" | It opens the Claude app. Without the app, it asks to open Claude in Chrome |
| "Write a poem about rain in rain.txt" | The planning model writes it, in about 5 to 20 seconds |
| "Order a pizza for me" | It asks for the pizza, the address and a yes, then makes a **pretend** order |

**Talking:** hold **Talk**, wait for "Talk now", speak, let go. Your words appear in the box. Fix them if needed, then press **Send**. Nothing runs before that. Your voice never leaves the laptop.

It also has a memory you can read and delete, a log that shows if somebody changed it, and a button that freezes the wallet.

## What does not work yet

- **Free talk is simple.** The planning model is small. In my test it got 14 of 15 requests right. It can write something silly, so read the result.
- **Real sending and posting.** There is no email or blog account. The mascot makes a draft, and you press Send.
- **Real money.** Test money only, as you asked.
- **Codex.** It is not installed here, so I tested it only with a stand-in.
- **Noisy rooms and headsets** are not tested. Keep the mouse on the window while you hold **Talk**, because leaving the window turns the microphone off.
- **The box for new code is not perfect.** Code that Claude made cannot change your files when its tests run. But it can read them and use the internet. The mascot tells you this before you say yes.
- **It is not our own operating system yet.** See Phase 1 above. Our own core is Phase 2.

## Checked on this laptop

- All automatic tests pass. They now also run by themselves each time Claude finishes a change.
- All 7 tests from the plan passed in the real window, with the real Claude Code and the real Chrome.
- The new ears understand your own voice. You tested them on 24 December 2026. Two Indian English computer voices also worked: 10 of 260 words were wrong.
- Install, update and uninstall work without administrator rights.
- A code review and a security review are done, and the problems they found are fixed.

**The system that starts by itself (Phase 1):**

- The real image passed a test that uses it like a person: it types, clicks Yes and No, and presses the power button. The same test also passed in a visible window. That is where I found and fixed a fault: with a visible window, QEMU hung at the start.
- The tests of the shared core also pass inside it. Left out are the ones that need Windows, Chrome or a coding worker.
- A code review found 3 real problems. They are fixed. The most important one: the program that builds the image now refuses to write to anything but a normal file, so it can never write to a disk. A security review found nothing more.

## What was wrong with the voice

The fault was in the program, not in the way you speak. The speech engine of Windows cannot cope with Indian English. It also failed on clean sound files of Indian computer voices, and the new ears understand those. The Mascot now has its own ears: a small speech model called Moonshine, inside the installer. If it ever fails to start, the Windows engine takes over and the window tells you.

## I need you for

**A yes to put this step into the main version.** It waits in a pull request on GitHub. Nothing on your laptop changes when you say yes.

You already decided:

- The project on GitHub stays public for now, so Muse can check it.
- No license yet, so nobody may reuse the code.
- The final name comes later. "Mascot OS" is a placeholder.
