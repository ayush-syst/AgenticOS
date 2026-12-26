# Agentic OS — Claude Code Build Spec

Working name: **Mascot OS** (placeholder only; Ayush chooses final name later)
Owner: Ayush Yadav
Date: 24 December 2026

## 1. The dream

Build a lean, very fast, user-friendly agentic operating system for laptops.

Final destination:
- A new operating system, ultimately ours and written in Rust.
- Not Windows, not Linux, not macOS in the final product.
- Very little traditional GUI. The main interface is a mascot-like agent on the desktop.
- The user speaks or writes naturally. The agent plans and does real work.
- The agent can run Claude, ChatGPT/Codex and other AIs as workers. Example: “Run Claude and make this project for me.”
- The agent has a wallet. The user funds it, sets limits, and the agent can pay for approved things.
- Fast, calm, trustworthy. The user always sees what the agent is doing, what it spent, and can stop it.
- Later: phone companion/second platform sharing the same agent, memory, permissions and wallet policy.
- Voice agents have their own identity: own email address and own phone number for calls/messages, clearly disclosed as an AI agent where required.
- Skills system: reusable, tested, permissioned abilities. “Perfect skills” is the ambition; never claim literal perfection. Every skill declares tools, permissions, cost, failure modes and tests.
- Hardware pendrive/dongle: a USB device that can give the agent mouse/keyboard control of a host computer (HID) and/or boot/carry the agent environment. This is a later hardware track; do not buy/build hardware in Phase 0. Design Phase 0 tool APIs so a future dongle can plug into the same policy/audit system.

## 2. Honest build order — do not skip this

Do **not** start with a from-scratch kernel and drivers for all laptops. That is years of work before the mascot can do one useful task. Wi-Fi, GPU, audio, trackpad, sleep, battery, browser, TLS, filesystems and app compatibility are the hard parts.

Build in this order:

### Phase 0 — Agent brain prototype on Ayush's current Windows laptop

Prove the experience first. This is not the final OS and must never be marketed as the final OS. It creates the reusable Rust brain that later moves into the bootable system.

Deliver:
- Rust core service/daemon.
- Small floating mascot window, always available, minimal GUI.
- Text input first; push-to-talk voice input if feasible without paid accounts.
  - The ears are a small speech model on this computer, separate from the planning model. No cloud speech. The Windows speech engine is only the fallback.
  - What was heard goes into the Ask box. The user can edit it, and nothing runs before the user presses Send. A payment that was spoken always asks, whatever the limits say.
  - The microphone is on only while Talk is held, at most 60 seconds.
- Task planner: goal → steps → tools → checks → result.
- Visible task board: running, waiting for approval, done, failed, cost/time.
- Tool layer with permissions:
  - Files: read/write only in user-approved folders first.
  - Apps/processes: launch approved apps/commands.
  - Browser/web: search/open/read; form submission and posting need approval.
  - Coding workers: run Claude Code and Codex in a chosen project folder; capture output, files changed, tests, cost/time if available.
  - ChatGPT/other AI workers: use official APIs/CLIs/browser only where terms allow; never scrape or bypass login protections.
  - System info: battery, storage, network, running tasks.
- Approval gates for dangerous actions: delete, overwrite, send, publish, install, change settings, pay, share private data, run unknown code.
- Audit log/receipts for every task: request, plan, tools used, approvals, files changed, money spent, result.
- Memory: user preferences, projects, people, recurring tasks. Local-first, export/delete controls.
- Wallet in **test mode only**:
  - Prepaid test balance.
  - Per-task, per-day and per-merchant limits.
  - Merchant/domain allowlist.
  - Approval above threshold.
  - Receipt for every payment attempt.
  - Kill switch.
  - Model never sees raw keys, card numbers or wallet secrets.
- Safety: webpages/files/emails/tool output are untrusted and cannot instruct the agent to ignore policy.
- Installer/uninstaller for Windows, no admin rights unless truly required and explained.
- Demo script and screenshots/video from the real prototype.

Phase 0 acceptance tests — Ayush can do these by speaking/typing:
1. “Run Claude and make this small project in this folder.” Claude Code runs, files appear, tests run, receipt shows what changed.
2. “Research this topic and make a summary file.” Sources are saved, summary file is created, no private data leaves without approval.
3. “Pay for this test item.” Test wallet pays under limit, blocks above limit, asks approval, receipt is recorded.
4. “Delete this file / send this message / publish this.” Agent stops and asks first.
5. “Stop.” Running task stops quickly and safely.
6. “Open Chrome and do this.” Chrome/browser opens, the requested web task is completed, or the exact blocker is shown.
7. “Order a pizza for me.” Test mode first: find options, confirm item, address and total, ask approval before paying, then show receipt/status. Real ordering only after Ayush explicitly approves accounts, address, wallet limits and payment method.

### Phase 1 — Bootable agent appliance

Move the same Rust agent shell into a bootable, minimal environment for QEMU and one reference laptop.

Rules:
- Evaluate bases honestly: Redox fork, other Rust OS bases, and temporary minimal Linux driver scaffolding.
- If Linux or Redox is used, label it clearly as scaffolding/base. Do not claim “completely ours” until it is true.
- Target one reference machine first. Do not promise all laptops.
- Boot straight to mascot + task board. Almost no desktop.
- Required: UEFI boot, display, keyboard/trackpad, storage, Wi-Fi/Ethernet, audio in/out, battery/power, sleep/resume if possible, secure updates, encrypted user data.
- Browser capability: start with a controlled web view/research tool; full browser compatibility is a later milestone.
- Keep Windows prototype and appliance sharing the same Rust agent core, policy engine, wallet policy and audit format.

#### Milestone 1 — It starts in QEMU

The first step: the same agent, started from an image, in QEMU only. The kernel is Linux for now. That is scaffolding, not our OS (see `DECISIONS.md`, 17).

Acceptance tests. Tests 1 to 7 use the real image and only what a user has: a screen, a keyboard, a mouse and a power button.

1. The image starts under UEFI firmware. The first thing on the screen is the mascot with the task board. There is no login, no desktop and no kernel text. (With a data disk the password screen comes first, see Milestone 2.)
2. "How much battery and storage do I have?" gives an answer. The image holds no AI model and no Claude Code, and this test runs without a network, so no AI can be involved.
3. "Pay 20 rupees to Test Shop for a pen" asks first. After a click on Yes it is paid with test money.
4. "Pay 90000 rupees to Test Shop for a car" is blocked by the limits, without a question.
5. "Delete the file note.txt" asks first. After a No the file is still there.
6. The kill switch works: after "freeze my wallet" a payment is blocked.
7. The power button turns it off. Before that, the appliance checks its own audit log, and the log is complete.
8. The tests of the shared core (rules, wallet, storage, tools, agent) also pass inside the appliance, on its own kernel. Left out are only the tests that need Windows, Chrome or a coding worker.
9. The image holds one program: ours. The service and the window do not run as root.
10. On Windows, `cargo test --workspace` still passes. Both systems build from the same core. There is no second copy.

Edge cases: without a data disk nothing is written, so everything is forgotten when it turns off, and the screen says so. A crash of the window or the service starts it again. An unknown command says that no planning model is connected.

#### Milestone 2 — It remembers, on an encrypted disk

Ayush decided on 24 December 2026: a password at each start. A forgotten password means the data is gone. A recovery code can come later.

The disk is a normal file for the virtual machine. Everything on it is encrypted, the user's own files too.

Acceptance tests, with the real image, a keyboard and a power button:

1. With a new disk, the first screen asks for a new password, two times. Two different passwords or one with fewer than 8 characters are refused with a clear text, and nothing is written to the disk.
2. After that the board shows. A file is written and the wallet is frozen. The power button turns it off cleanly.
3. The next start asks for the password. Before the right one there is no board and no agent service. A wrong password is refused, and the user can try again.
4. After the right password everything is still there: the file, the frozen wallet and the audit log, which is complete.
5. Nothing on the disk can be read from outside: not the password, not the file's name or text, and no word of the log.
6. After a power cut (the virtual machine is killed) the next start works. What was saved before is there and the log is complete.
7. A disk that our script did not make is never changed, also when it is empty. The system then starts as if there is no disk.
8. Without a disk everything works as in Milestone 1.

Edge cases: a power cut during the very first setup does not leave a broken disk, the setup starts again. A disk that cannot be opened is never set up anew, and the screen says what is wrong. The power button also works on the password screen. The script never replaces a disk file that exists.

#### Milestone 3 — It goes online by cable

The virtual machine gets a network card. It uses the laptop's internet, and no setting of Windows changes. Wi-Fi needs real hardware, so it comes with the reference laptop.

Acceptance tests, with the real image and the real internet:

1. It connects by itself. "How much battery and storage do I have?" says "Network: connected".
2. "Research solar eclipses" finds sources on Wikipedia over a secure connection and saves them with a summary.
3. Without a cable, research fails with a clear text that says there is no connection. Everything else still works.
4. When the cable comes back, research works again without a restart.
5. A secure connection to a server with a wrong, foreign or old certificate is refused.
6. Nothing in the appliance can be reached from the network.
7. A task with private data asks before anything leaves, as on Windows.

Edge cases: broken or hostile answers from the network never crash the first process, and the part that reads them is not root. The address is renewed before it ends. A processor that is too old for the encryption gets a clear text.

#### Milestone 4 — A forgotten password is not the end

Acceptance tests, with the real image:

1. After the first password, the screen shows a recovery code. The board comes only after the user says that it is written down.
2. When the password is forgotten, the code opens the disk. The user must then choose a new password and gets a new code. Everything is still there.
3. The old password and the old code do not work any more.
4. On the password screen the user can also change a password that is not forgotten. This gives a new code, too.
5. The code cannot be read on the disk or on the serial line.

Edge cases: the code works in small letters, without the lines between the groups, and with O for 0 or I for 1. A disk from before this milestone still opens, and gets its code when the password changes. Turning off in the middle keeps the old password.

#### Milestone 5 — Battery and sleep

A virtual machine has no battery, so the tests give it a make-believe one.

Acceptance tests, with the real image:

1. With a battery, the screen always shows how full it is. "How much battery and storage do I have?" says it, too.
2. At 10% on battery the screen asks for the charger. At 3% the computer turns off by itself, cleanly, and the log is complete. This also works on the password screen.
3. The Sleep button, the sleep key or a closed lid makes it sleep. A key or the power button wakes it, and does nothing else.
4. With a data disk it asks for the password after it wakes. Before the right one there is no board. A task of before and the user's files are still there.
5. After it wakes, the network works again without a restart.
6. Nobody touches it for 10 minutes, it runs on battery, and no task is running: then it sleeps by itself. With the charger it never does.

Edge cases: on the password screen it sleeps after one minute without a key, on battery. One wrong reading of the battery does not turn it off. The recovery code also opens it after sleep, and then the user must choose a new password.

#### Milestone 6 — Signed updates

A new version comes on a disk that somebody connects. There is no update server, because that needs an account.

Acceptance tests, with the real image:

1. A disk with a newer version of ours is connected. The board says so, with its date. Nothing changes without a click.
2. After the click it puts the new version in and starts again. The user's data is still there.
3. A version that we did not sign, that is damaged, or that is not newer is never offered.
4. The power goes away while it writes the new version. The computer still starts.
5. A new version that does not start: after three tries the old one comes back, and the bad one is not offered again. The same happens at once when somebody changes the installed version.
6. A version that is larger than its place on this disk is refused, and not one byte is written. The board says so in plain words. A version that fits exactly is written, and nothing beside its place changes.
7. A system disk from before, with places of 128 MB, still works: a version that fits runs there and is marked as good. After the documented change to a new system disk, the user's data is still there.

Edge cases: a disk that our image builder did not make is never written. Neither is one that is read-only. Two disks with the same system: nothing is written, because the right one is not clear.

#### Milestone 7 — It hears

The same speech model as in the Windows app, but our own code runs it. The Windows library does not work here.

Acceptance tests:

1. With the real image: somebody holds **Talk** and says a sentence. The words appear while they talk. After letting go, the whole sentence is in the box, and nothing runs before the user sends it.
2. Our code hears what the maker's library hears: on the test recording, at most 1 word in 20 is different.
3. Silence and noise give no words.
4. Nothing of what somebody says goes to the serial line. It stays in memory until the user sends it.

Edge cases: no microphone gives a clear text. A long talk is cut where the user breathes. The microphone is off after 60 seconds, also when nobody lets go.

#### Milestone 8 — It reads websites

A controlled web view: the words and the links of a page, on the task board. It is not a browser. No code of a page runs, nothing is typed or sent, and cookies are not kept.

Acceptance tests:

1. With the real image and the internet: "Go to en.wikipedia.org/wiki/Tea" shows the title and the words of the page. "Click Camellia sinensis" follows the link.
2. A page on this computer or the home network opens only after a yes, also when the user clicks a link to it. A website can never send us there by itself, and neither can a name on the internet that belongs to a home address.
3. "Type Asha into Name" says clearly that this does not work here yet. Nothing is sent.
4. A page can't give orders, and it can't make the model carry data to another website.
5. A page that does not exist, a picture, a robot check, no internet: each gives a clear text.

Edge cases: a very large or broken page gives what can be read. "Stop" works while a website is slow.

#### Milestone 9 — It speaks

A free voice (Kitten TTS 2 Nano) is in the image, and our own code runs it. No sound and no text leaves the computer.

Acceptance tests:

1. With the real image: somebody asks with **Talk** and sends the words. The computer says the answer, and a listener at the speaker understands it. An answer to a typed request stays silent, as on Windows.
2. Our own ears understand our own voice: on 12 sentences of the kind that the agent says, at most 1 word in 10 is different.
3. Numbers, times, dates, percent, money, units, names of websites and short forms such as "USB" become words that people say.
4. The words of an answer never go to the serial line.
5. Pressing **Talk** stops the voice at once.

Edge cases: no speaker or a damaged voice gives no crash, and the answer is on the screen anyway. A word that is in no word list is still said. A long text starts to speak before all of it is ready. Signs that nobody can say are left out.

#### Milestone 10 — A wall between the screen and the service

The service does the work: it reads websites and files, and later it will run other people's helpers. If somebody ever tricks it, it must not be able to listen, to speak, to watch the keyboard, or to see the password. So the kernel keeps the two apart.

Acceptance tests, inside the appliance with its own kernel and the two real programs:

1. The window and the service run as two different users. Neither has another group or a right of root.
2. The service's user can't open a microphone, a speaker, a keyboard, a mouse or the screen. It can't make itself the owner of one. It can't look into the window's memory, open files or folder. Our own code for listening fails there, too.
3. The window's user can open them. Without this, test 2 would prove nothing.
4. The window's user can't open the agent's data, the user's files, or the key for them.
5. While nobody holds **Talk** and nothing is said, the kernel says that the microphone and the speaker are closed.
6. The window speaks only the answer to a request that the user made with **Talk**, and only once, whatever the service says.
7. A crash of one does not end the other, and each starts again. After "Turn off" the service does not start again.
8. Everything of the milestones before still works, with the real image.

Edge cases: the service can't start, and the board says why. "Delete all data" ends the service, and it starts again with nothing. The service can put a link to a device where the window looks for its address: the window does not follow it.

#### Milestone 11 — It plans

A free request that is no simple command goes to a small planning model (LFM3, 1.7 B) inside the appliance. Our own code runs it. The model only suggests steps. Our own program checks each step against the rules and asks the user, as before.

Acceptance tests:

1. With the real image and no network card: a free request that the simple router does not know gets steps from the model inside the virtual machine, and they are done. A request with two parts gets both, in order.
2. A suggested step that needs a yes still asks. Before the yes nothing happens, and after a no nothing changes.
3. A clear command never calls the model. It works at once, also while the model is still getting ready.
4. Without the model, with a damaged one, or with too little memory for it, the screen says which of these it is. Clear commands and the rest still work.
5. A model that needs more than 3 minutes is stopped, and the screen says so. "Stop" ends the work of the model too, so the next request does not wait for it.
6. The model runs as a third user. It has no device, no data, no file of the user and no right of root. The kernel gives it no way to a network, only the calls from inside the appliance.
7. Our own code gives the same as the known program for such models (llama.cpp): the same parts of words, the same form of a talk, and the same first words of an answer.
8. Of 40 free requests, at least 32 get sensible steps. 20 of them were not used while building.

Edge cases: signs that mean something to the model, in a request or on a page, stay plain text. A text that is too long for the model is cut, and the answer says so. A step that is not on our list is not done. The model crashes: the task says so, and the model starts again. The model's disk ends too early.

The speed is measured inside the virtual machine and written into `PROGRESS.md`. It is not a test, because a test must not depend on the speed of the computer.

Later milestones of Phase 1: Wi-Fi, coding workers in a strong box, and the reference laptop. Ayush decided on 24 December 2026 that these wait.

### Phase 2 — Our Rust OS

Grow into Ayush's own Rust operating system.

- Rust microkernel or similarly small trusted core.
- Capability-based permissions: apps/agents/drivers get only named powers.
- Drivers/services in isolated processes where feasible.
- One reference laptop daily-driver quality before broad hardware support.
- Native agent runtime, wallet policy service, identity, updates, recovery.
- Compatibility layers only where they serve real user tasks; do not chase Windows/macOS app parity first.
- Security review, reproducible builds, signed updates, recovery image.

How we get there (planned on 24 December 2026). Our own small kernel, `crates/os-core`, grows beside the Linux one. The appliance of Phase 1 keeps working the whole time. It changes to our kernel only when our kernel can do the same. Everything runs in QEMU. The kernel is one trusted program: it shares out memory, time and rights, and passes messages. Drivers, files, network, wallet and agent are normal programs outside it.

| Milestone | What works after it | Where it can be finished |
|---|---|---|
| 1. It starts | Our kernel instead of Linux: memory, clock, screen, errors, turning off | Virtual machine |
| 2. Programs apart | Programs that can't touch each other, named rights, messages | Virtual machine |
| 3. Drivers outside | Disk, keyboard, mouse and screen as normal programs that can crash and come back | Virtual machine |
| 4. Our own programs run | The rules, the wallet and the storage, unchanged, on our kernel | Virtual machine |
| 5. It remembers | An encrypted disk that survives a power cut | Virtual machine |
| 6. The mascot | The window and the service of Phase 1 on our kernel, with the same tests | Virtual machine |
| 7. Online | Our own network card driver and internet connection | Virtual machine |
| 8. Safe to change | Signed updates, a recovery image, the same build twice gives the same bytes | Virtual machine |
| 9. The rest of Phase 1 | Voice, planning model, several processors, battery and sleep | Virtual machine |
| 10. Checked | A security review of the whole kernel, and tests with random wrong calls | Virtual machine |
| 11. Every day | One reference laptop: its drivers, Wi-Fi, weeks of real use | **Only a real spare laptop. It waits** (Ayush, 24 December 2026) |

So Phase 2 can't be complete before there is a spare laptop.

#### Phase 2, milestone 1 — It starts

Acceptance tests, with an image that has no Linux in it:

1. Our loader starts our kernel. The kernel says goodbye to the firmware and shows its own picture on the screen. The serial line gives its version and how much memory it found.
2. Every free page of the memory can be given out once, and never twice. After all are given back, all can be given out again.
3. The kernel's own code can't be changed, and its data can't be run. A try ends in an error that we see.
4. Its clock goes on, and while nothing is to do the processor sleeps.
5. A fault in the kernel does not hang: the screen and the serial line say what happened, and the computer starts again.
6. The power button turns it off.

Edge cases: a small and a large memory (128 MB and 3 GB; since milestone 9, the image with the voice needs more than 128 MB, so this test uses one without it). A changed kernel is not started. No screen: the serial line still works.

#### Phase 2, milestone 2 — Programs apart

A program starts with nothing. It can only use what somebody gave it: a "handle", which is a number for one thing and for what may be done with it. The kernel knows memory, programs, threads, channels for messages, and events. It knows no files, no network and no users.

Acceptance tests, in the virtual machine:

1. The kernel starts the first program from our signed files. This program starts others.
2. A program that reads or writes the kernel's memory, changes its own code, runs data, uses a port or a forbidden command is ended. The one who started it learns why. All others go on.
3. Two programs use the same address, and each finds its own data there.
4. Without a handle, nothing works: wrong and old numbers give an error. A handle can be copied with fewer rights, never with more.
5. Messages carry bytes and handles. They come in the right order. Whoever waits for a message sleeps. If the other side is gone, the one who waits learns it. A full channel gives an error and does not take more memory.
6. A program in an endless loop does not stop the others.
7. A program that wants more memory than its limit gets an error or is ended. The others have what they had.
8. After a program has ended, all of its memory is free again, to the last page.

Edge cases: each call with wrong addresses, with huge numbers and with handles of the wrong kind. Registers for decimal numbers stay right when programs take turns.

#### Phase 2, milestone 3 — Drivers outside

The drivers for the disk, the keyboard, the mouse and the screen are normal programs. The first program looks for the devices. It gives each driver only its own device: the ports, the memory and the interrupt of this one, and nothing else. It also starts a driver again that has ended.

Acceptance tests, in the virtual machine:

1. A program reads the system disk, and writes to a second disk and reads it back. Afterwards, the file of this disk outside the virtual machine has the same bytes.
2. Keys that somebody presses, and moves and clicks of the mouse, reach a program in the right order. Also when the program is busy for some seconds: no key gets lost.
3. A program draws the picture. The kernel draws only its first picture and its faults.
4. Each driver ends in the middle of its work, once by a mistake and once because somebody stops it. It comes back by itself. All other programs go on, and what the disk said is written is still there.
5. A driver can't use another device, other ports or the memory of others.
6. While nobody uses a device, its driver sleeps.
7. A driver that ends again and again is not started for ever. The rest goes on without it.

Edge cases: no second disk, no mouse, no screen. A read or a write behind the end of the disk, of nothing, and of too much at once, is an error. A disk that is read-only says so.

One wall is still missing: a device can write to any place of the memory by itself ("DMA"), and so a driver that is evil, and not only broken, can use its device for that. The processor has a part against this (IOMMU). Milestone 10 decides about it.

#### Phase 2, milestone 4 — Our own programs run

The programs of Phase 1 are built for Linux. They run on our kernel as they are. A helper lies in the same program and turns each Linux call into calls of our kernel. It has no more rights than its program. A "files" program keeps files in memory (milestone 5 puts them on the disk). Each program sees only the folders it was given.

Acceptance tests, in the virtual machine:

1. The same test files of the rules, the storage and the wallet that run on Linux run on our kernel, and all their tests pass.
2. A test program with files, folders, links, threads, locks, sleep, time and random numbers passes on real Linux and on our kernel. So our kernel behaves like the real one there.
3. A program can't see or change a folder that it was not given, also not through a link or "..". A folder can be given for reading only.
4. Two programs with the same folder see each other's changes.
5. A program that uses too much stack, uses a wrong address or calls "abort" ends, and only this program. Whoever started it learns why.
6. The date is right.

Edge cases: a Linux call that we don't know gives the usual error, and the log names it. A program that is damaged or not for Linux does not start. When the memory for files is full, writing gives "no space", and the files of before stay.

Not here: programs that start other programs, and connections between programs. Milestone 6 needs them.

#### Phase 2, milestone 5 — It remembers

The "files" program now keeps `/data` and `/home` on the data disk. Everything there is encrypted, and each block has a seal, so a changed block is noticed. Nothing that counts is ever written over: a change goes to a free place, and one small write at the end makes it count. So after a power cut, the disk holds the state of the last save, whole.

The password and the recovery code work as in Phase 1, with the same recipe. The disk has another mark, because the inside is different. So the Linux system never touches a disk of our kernel, and our kernel never touches one of the Linux system. How an old disk moves over is decided when the appliance changes to our kernel.

Acceptance tests:

1. On this computer, with a pretended disk: many random changes, and a power cut at any write, also in the middle of one. After each cut, the disk opens, and everything is there that was saved before the cut. Nothing is half there.
2. In the virtual machine: a new disk gets a password and a recovery code. A Linux program writes files. The power is cut. After the next start, a wrong password is refused, the right one and also the code open the disk, and the files are there.
3. Nothing of it can be read in the file of the disk from outside: no name, no text, no password.
4. A block that somebody changed is noticed: a file gives an error, and a damaged list of files does not open. Nothing is written to such a disk.
5. A disk without our mark, and one of the Linux system, is never changed.
6. The "files" program or the disk driver ends in the middle of the work. It comes back without a new password, and all that was saved is there.
7. When the disk is full, writing gives "no space". What was there stays, and deleting still works and gives the space back.
8. The tests of the storage and the wallet also pass with their files on the disk.

Edge cases: no disk (then all is in memory only), a disk that is read-only, a very small disk. Without the password, `/data` and `/home` are not there. Moving a file between memory and disk gives the usual error, and programs copy it then.

What it can't notice: somebody who has the disk puts back an old copy of the whole disk.

#### Phase 2, milestone 6 — The mascot

The window, the password screen and the service of Phase 1 run on our kernel as they are: the same program file. What they still miss, the helper gives them: the screen, the keys and the mouse as files, pipes, and a way to talk inside the computer. A new small program ("house") does what the first process does in Phase 1: it asks for the password, starts the service and the window, starts each one again after a crash, and ends all of them in the right order.

Acceptance tests, in the virtual machine, with an image without Linux:

1. The same boot tests as in Phase 1 pass, with the same code (only the first picture, the size of an empty disk and the place of the damage are different): the board and its tasks, the new password, the wrong password, the recovery code, the changed password, a power cut, a damaged disk, and a disk that is not ours.
2. The window ends by a mistake: it comes back, and the service goes on. The service ends by a mistake: it comes back, and the window goes on.
3. The window can't see the user's files or the agent's data. The service can't see the screen, the keys or the mouse. Neither can ask for the password or the keys of the disk.
4. A program that was not allowed to talk to others can't call the service. Without the secret word, the service does not listen.
5. A test program with pipes, locks on files, and calls inside the computer passes on real Linux and on our kernel.
6. The power button ends all in order: the log is complete and all files are saved.
7. While nobody does anything, the processor sleeps nearly all the time.

Edge cases: the program that connects the others ends in the middle: new calls work again. The power button on the password screen, and while the disk is being opened. No mouse.

Not yet: updates (they came with milestone 8), voice, battery and sleep (they came with milestone 9), the planning model (it came with milestone 9).

#### Phase 2, milestone 7 — Online

Two new programs. "card" drives the network card of the virtual machine, and knows nothing but packets. "net" speaks with the internet: it gets an address, and gives each call a channel of its own. The helper shows these calls to a Linux program as usual. The encryption stays where it is, in the agent's service, so neither of the two can read or change what goes over a secure connection.

Acceptance tests, in the virtual machine:

1. The same test with the internet as in Phase 1 passes: it connects by itself, reads Wikipedia, and asks before private words go out. Without the cable, it says why, and other work goes on. With the cable, it comes back alone.
2. A test program passes on real Linux and on our kernel: much data in both directions, a slow reader, 80 calls and places for messages at the same time, single messages (UDP), and the usual errors: nobody there, broken off, too late.
3. Only the agent's service can use the internet. The window, the password screen and all others can't.
4. The driver of the card ends in the middle of a call: the call goes on. The other program ends: open calls are broken with an error, and new calls work again.
5. Nobody outside can call this computer.

Edge cases: no network card. A broken call never looks like a good end. A packet that is damaged, too short or too long does no harm.

Not yet: Wi-Fi (a spare laptop), the new address format (IPv6). Looking for a new address after sleep came with milestone 9.

#### Phase 2, milestone 8 — Safe to change

A new small program ("update") finds a newer system on another disk and puts it into the place that is not in use. The rules are the ones of Phase 1, and now both systems use the same code for them. Only "house" may ask it for something, and it changes nothing without a click of the user.

The recovery image is a disk of its own, for the day when the computer does not start any more. It holds the same signed system with a mark. Started from it, the computer does not open the user's data. It shows one page with one button, which puts the system and its loader back onto the system disk.

Acceptance tests:

1. The same tests with updates as in Phase 1 pass, with the same code: a newer version after a yes, one that is too large, one that nobody we trust made, a damaged one, a power cut while it writes, and one that does not start.
2. Only "house" can ask for an update. The window, the password screen and the service can't.
3. Both places of the system disk and its loader are damaged, so the computer does not start. The recovery image shows its page. Nothing changes before the click. After it, the computer starts alone again, and the user's data is there with the old password.
4. The recovery image writes only to our system disk. The data disk and a disk of somebody else stay as they are, to the last byte.
5. Two builds of the same source, in two different folders, with the same version number and the same key, give the same image, to the last byte.

Edge cases: the recovery image finds no system disk of ours, two of them, or one that is read-only: it says so in plain words and writes nothing. The recovery image is damaged itself: it writes nothing. A system disk with the Linux system is not touched, because its data disk is another kind. The program "update" ends by a mistake: the next one is asked again. A system disk whose list of partitions is gone is not found, because then nothing shows that it is ours; it needs a new system disk, and the data stays.

Not here: an update from the internet, because that needs an account.

#### Phase 2, milestone 9 — The rest of Phase 1

Four parts, one after the other. Each part is finished and merged by itself.

**Part 1, voice.** A new small program ("sound") drives the sound card of the virtual machine. The helper shows it to a Linux program as usual.

1. The same test as in Phase 1 passes, with the same code: somebody speaks, the words are in the box, nothing runs before the user sends them, and the answer comes aloud. Our own ears understand the answer.
2. Only the window can listen and speak. The service, the password screen and all others can't.
3. The microphone is on only while the button is held. After that, and also when the window ends by a mistake in the middle, the card stops listening.
4. The driver ends by a mistake while the microphone is on: whoever listens gets an error, and the next try works.

Edge cases: no sound card, a card with only a speaker or only a microphone, a kind of sound that the card does not know.

**Part 2, battery and sleep.** A new small program ("battery") reads the lists of the firmware, runs the code in them that asks the battery, and writes the answer to the place where Linux has it. "house" does the sleeping: it stops the window and the service, and waits for a key.

1. The same tests as in Phase 1 pass, with the same code: how full the battery is, the warning, turning off when it is empty, and sleep that a key or the power button ends and that asks for the password.
2. While it sleeps, the window and the service do not run at all. The model joins them in part 4.
3. The program that reads the battery runs code from the firmware. It gets the firmware's lists to read, and no port, no device and no memory of others.

Edge cases: no battery, lists of the firmware that are damaged or whose code never ends, a battery that says nonsense. Keys that are typed while it sleeps reach nobody else. The sleep key, held for long, does not wake it.

Not yet: the battery of a real laptop. There, most batteries can only be asked through a small chip on the board, and its driver comes with the spare laptop (11). The computer also does not save as much power as a sleeping Windows: the processor rests, but the memory and the devices stay on.

**Part 3, several processors.**

1. With 1, 2, 4 and more processors, all tests of the kernel pass.
2. Two threads give each other a number 100,000 times, without the kernel. That only ends in time if both really run at the same moment.
3. A program loses a part of its memory while another thread of it runs on another processor: after the call, no thread can use this memory any more.
4. A program is stopped while it runs on another processor: it ends, and all its memory is free again, to the last page.

Edge cases: more processors than we use, one that does not start, one whose clock is wrong.

Not yet: only one processor at a time works inside the kernel. The programs run at the same time.

**Part 4, the planning model.**

1. The same tests as in Phase 1 pass, with the same code: free requests, No and Yes, Stop, a damaged model and too little memory.
2. The model has only its own disk, for reading, and one address at which it answers. It can't call anybody, and it can't see files, the screen or the internet.
3. The model ends by a mistake: it comes back, and all others go on.
4. While the computer sleeps, the model does not run either.

Edge cases: no model, a file that begins like a model and is none, a computer with too little memory.

#### Phase 2, milestone 10 — Checked

Somebody reads the whole kernel from the first line to the last, and asks at each call: what if the program that calls is evil? What is found is fixed, or stands below. And the computer itself tries what nobody thought of.

1. Programs make random calls with random numbers, some of them good ones: several programs at once, each with several threads, on several processors. They hold, stop and change each other. The kernel never makes a mistake, it goes on, and at the end all memory is free again.
2. No address can be written and run at the same time, not when a program asks for it at once, and not when it changes the rights later. This makes mistakes harder to use. It does not stop a program that is evil itself: it can put the same memory at two addresses.
3. When a program ends, all programs that it made end too. So nobody lives on without anybody who can stop it.
4. A thread that waits for something and then ends leaves nothing behind in the kernel, also after 20,000 times.
5. If a processor of Intel does not say that it is free of the mistake "Meltdown", the kernel says so at the start.

What the kernel does not protect against:

- A processor with "Meltdown": a program could read all memory. The kernel only says it. The reference laptop must have a processor without it.
- Other mistakes of processors ("Spectre" and later ones): a program could guess a few bytes of others, slowly.
- An evil driver: a device can write into any memory, and a driver commands its device. So whoever has the right to use devices is trusted.
- Somebody who opens the computer while it runs.

### Phase 3 — Product

- Pilot users, pricing, support, legal/tax/payment setup before real money.
- Hardware partnerships or a reference laptop if drivers remain the bottleneck.
- App/tool marketplace only after permissions and payments are trustworthy.

## 3. Agent brain: model strategy

Do **not** train a new foundation model first. That is a separate, extremely expensive company. The brain we own is the system around models:

- **Router:** chooses the cheapest/fastest model that can do the job.
- **Local small model:** instant simple commands, private/offline tasks, wake/routing, summaries. Candidate class: Qwen/Gemma/Granite small tool-calling models, chosen by tests on Ayush's laptop.
- **Cheap cloud model:** everyday planning/tool use. DeepSeek Flash-class API is a candidate because it is built for agents/tool calls and low cost; verify current price, privacy, data region and terms before use.
- **Strong workers:** Claude Code for coding, Codex/ChatGPT for other work, specialist APIs for search, voice, payments, email, calls.
- **Skills:** tested recipes for pizza ordering, research, coding, files, calendar, shopping, etc.
- **Memory:** Ayush's preferences, address rules, projects, people, past receipts. Local-first.
- **Policy engine:** permissions, approvals, wallet limits, kill switch. This is ours and must not depend on any model behaving well.
- **Verifier:** checks result before saying done: file exists, tests pass, order receipt exists, payment amount matches.

Later, after real usage data, fine-tune or distill a small own model for routing/skills. Own foundation model only if revenue/users justify it.

## 4. Architecture

Keep the brain portable across Windows prototype, appliance and final OS.

- `agent-core` (Rust): tasks, planner interface, memory, policy checks, audit.
- `tool-runtime` (Rust): files, processes, browser, coding workers, system info.
- `policy-engine` (Rust): permissions, approvals, spending limits, allowlists, kill switch.
- `wallet-service` (Rust, isolated): test payments first; later payment-provider adapters. Secrets stay here, never in prompts.
- `mascot-ui`: minimal floating UI. Rust preferred; use the smallest reliable Windows UI approach for Phase 0 and document the tradeoff.
- `worker-adapters`: Claude Code, Codex, ChatGPT/API models, local models later.
- `voice`: push-to-talk, speech-to-text, text-to-speech. Local only (decided 24 December 2026).
- `storage`: local encrypted database/files, export/delete, backups.
- `os-shell`: later bootable shell reusing the same core.
- `kernel`: later Rust OS work, separate from Phase 0.

Data rules:
- Local-first. Cloud/model calls show provider, purpose and estimated cost where possible.
- No hidden telemetry.
- Secrets in OS credential store or isolated wallet service, never in logs/prompts/repo.
- Every external action has a receipt.

## 5. Wallet rules

The wallet is a policy machine, not a bag of money handed to a model.

- Prepaid balance only at first.
- Hard limits: per payment, per task, per day, per merchant/domain.
- Approval above Ayush's threshold.
- Allowlist first; new merchants need approval.
- Receipts: who, what, why, amount, task, approval, result.
- Kill switch stops new payments immediately.
- Test mode/sandbox until legal, tax, KYC/payment-provider and fraud controls are ready.
- Consider x402/machine-payment protocols and virtual-card/prepaid-wallet providers later; verify current terms and India availability before choosing.
- Never store card numbers in the agent, prompts, logs or repo.

## 6. Security and trust

- Prompt injection: web/file/email/tool content cannot override user/policy instructions.
- Least privilege by default. New folders/apps/domains need permission.
- Dangerous actions always ask first in Phase 0.
- Sandboxing for code execution where feasible; clear warnings where not.
- Signed updates later; no silent self-modification of policy/wallet code.
- Audit log is append-only from the agent's point of view.
- Privacy page must say exactly what leaves the computer.

## 7. Validation

Do not judge by likes.

Continue bigger only with costly signals:
- People install the prototype.
- They use it again in week 2.
- They trust it with real tasks.
- They fund the wallet or pay/deposit for the agent layer.

Kernel work earns more time after the agent experience is proven, unless Ayush explicitly chooses a long-term research build knowing the cost.

## 8. What not to build yet

- Drivers for all laptops.
- Windows/macOS app compatibility.
- A full traditional desktop.
- Real-money wallet.
- Own AI model.
- Crypto token.
- Marketplace.
- Claims that a Windows/Linux/Redox prototype is already the final OS.

## 9. Builder instructions for Claude Code

Ayush is non-technical. Do not ask him technical questions.

- Inspect the workspace first. Preserve existing work. Do not delete or undo anything.
- Build Phase 0 autonomously until the acceptance tests pass or a true blocker is documented.
- Make sensible technical decisions yourself, document them in `DECISIONS.md`, and keep `PROGRESS.md` updated in very simple words.
- Test everything. Fix errors. Continue other work when blocked.
- Only stop to ask Ayush about money, accounts/passwords, legal/company details, final product name, publishing, or destructive actions.
- **Permanent rule for all phases (24 December 2026):** never erase, replace, repartition, format or dual-boot Ayush's main laptop, and never change its Windows boot setup. Phase 0 runs as a Windows app. Phase 1, 2 and 3 OS work runs only in QEMU/VM, from a non-installing USB/live image, or on a spare/reference laptop. Only Ayush can change this, explicitly, after a verified backup.
- Do not use real money. Wallet is test mode only.
- Do not publish, post, upload, buy or create accounts without Ayush's explicit go-ahead.
- Explain progress simply: what works, what does not, what Ayush should click next.
- Do not stop at a plan or demo. Deliver working code with tests and a demo Ayush can run.
