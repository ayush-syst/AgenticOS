# Progress

Last updated: 25 December 2026.

- **Phase 0, the Windows app:** finished.
- **Phase 1, the system that starts by itself:** everything that we planned for the virtual machine works. Three parts are open, and you decided on 24 December 2026 that they wait: a real laptop, Wi-Fi (it needs the real laptop), and coding workers inside the system.

## Your laptop is safe: permanent rule

**Your main laptop always stays a normal Windows laptop.** This holds for all phases.

- We never erase, replace, format or split up your disk. We never set up dual-boot. We never change how Windows starts.
- **Phase 0** is a normal Windows app. You can remove it like any other app.
- **Phases 1, 2 and 3** run only in a virtual machine, from a USB stick that does not install anything, or on a spare laptop.
- Only you can change this rule, in clear words, after a backup was made and checked.

## Phase 1: it starts by itself

There is now a small system that starts straight into the Mascot and its task board. There is no Windows in it and no desktop. It runs inside **QEMU**, a program that plays a computer in a window. Your Windows does not change.

**Try it:** open the folder `C:\dev\AgenticOS` in a terminal and run this line. The first time takes some minutes.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\appliance.ps1
```

The first start asks you to **choose a password**. After that it asks for this password at each start. Then it shows a **recovery code**. Write the code on paper: if you forget the password, type the code in its place. **If you lose both, nobody can open your data again.**

To change the password, tick "Then I want to choose a new password" on the password screen. If you made your disk before there were codes, do this once to get a code.

Then type, for example, "Pay 20 rupees to Test Shop for a pen". To end it, click **Turn off**. **Sleep** stops it for a while, and any key wakes it.

**Where your data is:** in the file `C:\dev\AgenticOS\disk\mascot.img`. For the virtual machine it is a disk. For Windows it is a normal file. It can hold 1 GB, and it takes only the space that it needs. Everything in it is encrypted. Your laptop's real disk is not touched. To begin again with nothing, delete this file.

**Be honest about what it is.** The Mascot, the manager, the wallet, the rules, the screen and the first program are ours. The kernel, the lowest part that talks to the hardware, is **Linux** for now. Other people wrote it. It is scaffolding, like the poles around a house that is being built. So this is **not yet "completely ours"**. [DECISIONS.md](DECISIONS.md), entry 17, says why, and how we get rid of it later.

| Works in the virtual machine | Not done yet |
|---|---|
| Starts straight into the Mascot | Wi-Fi. It needs a real laptop |
| Typed commands, mouse and keyboard | A full web browser, and coding workers |
| Free requests, with a small planning model inside it | |
| Test payments, limits and the wallet freeze | |
| Files: write, read, list, delete with a yes | An address on the internet that has updates |
| Memory notes, rules and the log | A real laptop. Only the virtual machine is tested |
| It remembers all of this after it turns off, on an encrypted disk | |
| A power cut does not lose what was done before | |
| A wall: the part that does the work can't use the microphone, the speaker, the keyboard or the screen | |
| The power button turns it off cleanly | |
| After a crash, the window and the service start again | |
| Research with Wikipedia, over your laptop's internet | |
| Reads a website: "Go to wikipedia.org", then "Click English". Only words and links | |
| Sleep. It asks for the password when it wakes | |
| Battery: a warning at 10%, and a clean end at 3% | |
| It hears: hold **Talk** and say it. The sound stays on this computer | |
| It speaks: when you ask with **Talk**, it says the answer. Press **Talk** again, and it is quiet | |
| Updates from a disk, only if we signed them. The old version comes back if the new one fails | |

## Phase 2: our own operating system

**It has started.** We now have a small kernel of our own, and it runs without Linux. The plan has 11 steps, and they are in [SPEC.md](SPEC.md).

| Step | State |
|---|---|
| 1. It starts, shows itself, keeps the time, and turns off with the power button | Done, in a virtual machine |
| 2. Programs that can't touch each other, and only use what they were given | Done, in a virtual machine |
| 3. Disk, keyboard, mouse and screen work through normal programs that come back after a mistake | Done, in a virtual machine |
| 4. The rules, the wallet and the storage of Phase 1 run there, unchanged, with all their tests | Done, in a virtual machine |
| 5. Files stay on an encrypted disk, also after a power cut | Done, in a virtual machine |
| 6. The Mascot, its board, the password screen and the service run there, the same files as on Linux | Done, in a virtual machine |
| 7. The internet, over a network card | Done, in a virtual machine |
| 8. Updates that we signed, and a recovery disk that repairs a computer that does not start | Done, in a virtual machine |
| 9. The rest of Phase 1: the voice, the battery and sleep, several processors, the planning model | Done, in a virtual machine |
| 10. A security check of the whole kernel | Done, in a virtual machine |
| 11. Good enough for every day, on one real laptop | Waits for a spare laptop |

The Mascot now runs on our own kernel, without Linux: the board, typed commands, test payments, files, memory, the encrypted disk, the internet, updates, the voice, the battery, sleep and the planning model. The MascotOS that you normally start is still the one with Linux, because your files are on its disk, and our own kernel can't read that disk.

**Try the one with our own kernel:**

```powershell
powershell -ExecutionPolicy Bypass -File scripts\appliance.ps1 own
```

It keeps its files in another way, so it has its own disk, `disk\own.img`. It begins empty. Your disk of the other system stays as it is.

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

- **Free talk is simple.** The planning model is small. In my test it got 37 of 40 requests right. It can write something silly, so read the result.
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
- **The encrypted disk** passed its own tests: a new password, a wrong password, everything still there after a restart, a power cut, a damaged disk, and a disk that is not ours. The test also searched the disk file for the password, the notes and the log, and found no readable word.
- These tests found two faults, and both are fixed. Letters that were typed very early or very fast got lost, so a right password could look wrong. And one disk file could be used by two virtual machines at the same time, which would damage it. Now the second start is refused.
- The code review found one more: the power button did nothing while the disk was being opened. It is fixed.

- **The internet connection** passed its tests with the real Wikipedia: research, private words that ask first, a pulled cable, and the cable back again without a restart. Wrong and old certificates are refused. Nothing in the system can be called from outside.

- **The recovery code** passed its test: it opens the disk, the notes are still there, and the old password and the old code stop working.

- **Battery and sleep** passed their tests with a make-believe battery, because a virtual machine has none. It slept, woke with a key, asked for the password, and the notes and the internet were still there.

- **The voice** passed its test: a person asked by talking, the computer said the answer, and our own ears understood it. In a second test with 12 sentences, the ears got 126 of 128 words right. A comparison with the official program shows that our code makes the same sound.

- **The planning model** passed its tests in the real image, without any network card. You can now write freely, for example "put a shopping list with milk and bread into shop.txt and then show me all my files". It asks before it deletes, as always. Without the model, or with a damaged one, the screen says so, and clear commands still work.
  - **How fast it is:** most requests take 2 to 5 seconds. The first one after the start takes about 15 seconds, because the model must load. Long texts take longer: it writes about 15 words in a second. On battery, Windows can make all of this slower.
  - **How good it is:** in a test with 40 free requests, it planned 37 well. 20 of them it had never seen before, and of these 19 were right. It is a small model. It knows little and can write something wrong, so its answers say that an AI wrote them. It is weak at finding things on websites.
  - **What it needs:** about 3 GB of free memory in Windows. With less, the system starts without it and tells you.

- **The wall** passed its test inside the system. A program with the rights of the service tried to open every microphone, speaker, keyboard and the screen, and to look into the window. The kernel refused all of it. The window could open them, so the test is a real one.

- **Slow clicks** now count. Before, a click that took longer than 0.8 seconds did nothing, on Windows too. A test on a busy computer showed it.

- **Three old faults** are fixed. One test on GitHub failed once, because two tests disturbed each other. Another one failed later, because Windows sometimes gives out a connection number that is still blocked. Our program now asks for another one. And a new version that is too large for an old system disk is now refused with a clear text, before anything is written.

## What was wrong with the voice

The fault was in the program, not in the way you speak. The speech engine of Windows cannot cope with Indian English. It also failed on clean sound files of Indian computer voices, and the new ears understand those. The Mascot now has its own ears: a small speech model called Moonshine, inside the installer. If it ever fails to start, the Windows engine takes over and the window tells you.

## I need you for

Nothing right now.

You already decided:

- The system that starts by itself asks for a password at each start.
- The project on GitHub stays public for now, so Muse can check it.
- No license yet, so nobody may reuse the code.
- The final name comes later. "Mascot OS" is a placeholder.
