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
- **Known gap:** that new code can still read Ayush's other files and use the internet. The approval card says so. A stronger box is a later step of Phase 1.
- **Known gap:** Claude Code itself runs as a normal program of Ayush's. We rely on its own `--restricted` mode to keep it in the folder.

## 4. The model adapter

One adapter speaks the common "chat completions" format. The same code works with a local model (Ollama) and with cheap cloud models such as DeepSeek. Tests use a mock model server that speaks this format, so they run the real adapter.

- A model on this computer needs no approval, because nothing leaves.
- A cloud model needs a key. The first use asks. Private data asks every time. Card numbers, passwords and keys are never sent.
- The model on this laptop is `lfm3:1.7b`, approved by Ayush (1.1 GB, by Liquid AI). Tested alone with 15 everyday requests: 14 right, most in 2 to 4 seconds, some up to 15, and the first after a break about 10 seconds longer. The wrong one ("Build me a small snake game") thought too long and gave no answer. With its "thinking" switched off it answered in under 1 second, but added steps that nobody asked for, so thinking stays on. The prompt got four examples, which made it faster and better.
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

**Names that mean a website.** "Open Gmail" opens Gmail in the user's normal Chrome, where they are signed in. The agent only opens it and cannot see or press anything there. "Open Claude" opens the Claude app. If it is not installed, the agent says so and asks whether to open claude.ai in Chrome. Apps from the Microsoft Store are now found too. That was why "open claude" failed.

## 10. Storage is encrypted files

Windows encrypts them for Ayush's Windows account (DPAPI). For the appliance see entry 18. There is no database, because the data is small. The log is a chain: each line carries the fingerprint of the line before it, so a changed or removed line shows up.

## 11. The window is Rust (egui)

It is one small program with no web engine inside, and it can later draw straight to a screen without Windows. The cost is a plainer look and weaker support for complex scripts.

## 12. Voice is offline, with its own small model

**What was wrong.** Ayush spoke 10-word lines and Windows speech recognition got no word right. The same engine also failed on clean sound files with Indian English voices ("Open Gmail" gave nothing). It does better with American voices. So the engine is the main cause: it was not made for Indian English. The sound path had two smaller faults: the microphone needs about 0.7 seconds to wake up, so early words got lost, and nobody checked how loud the sound was.

**The ears are now Moonshine v2 Small Streaming.** They run on the processor of this computer. They only turn sound into text. The planning model (4) is something else and never gets sound.

| Checked before the download | |
|---|---|
| Source | github.com/moonshine-ai/moonshine, version 0.1.6; model files from download.moonshine.ai; Windows library from the official PyPI package |
| Licence | MIT for the code and this model, MIT for ONNX Runtime. Both texts are in `docs/licenses` and in the installer |
| Size | 142 MB model + 24 MB library. The installer grew to 167 MB |
| Memory | About 260 MB while Talk is held, given back right after |
| Checksums | SHA-256 of every file is written in `scripts/get-ears.ps1`. A file that differs is thrown away |
| Link to Rust | A plain C library, loaded only while Talk is held. No Python |

Whisper small.en was the second choice (190 MB). It was not needed.

**How it behaves**

- The words appear while you talk. They stay in the Ask box until you press Send. Before, clear commands ran at once. That is gone, because "cancel" and "Priya" can both be misheard.
- The manager is told that the words were spoken. Then a payment asks even if the user's rules allow small payments without a question.
- The names Claude, Codex, Chrome, Gmail, Lumora, LaneWarden and "Hey Mascot" are given to the model. A longer list made other words worse. A few sound-alikes are repaired, but only where a command has a name: "open plug" becomes "open Claude", "open cloud storage" stays.
- Quiet voices are made up to 8 times louder for the model. More did not help.
- The sound is checked: too short, no sound, only the room, too quiet, too loud, noisy. The user gets one clear tip.
- If the ears are missing or broken, the Windows engine takes over, and the window says so.
- The microphone opens only on the press. Opening it earlier would save the 0.7 seconds, but we could not prove that Windows shows it as "off" then. So the box says "One moment...", then "Talk now".

**Measured** with two Indian English computer voices, 15 sentences each, through the real code: 10 of 260 words wrong, and the text was ready at most 0.31 seconds after letting go. `cargo test -p voice sentences_ravi -- --ignored --nocapture` prints the table. A computer voice is easier than a person, so the real test was Ayush's own voice. It passed on 24 December 2026, so Whisper is not needed.

**Known limits:** place names and foreign food names ("Pune", "margherita"); English only; the library needs the Microsoft C++ runtime, which nearly every Windows computer has.

## 13. Our own installer

One file, `MascotSetup.exe`, is the window, the service, the installer and the uninstaller. The speech model is packed behind the program, so installing needs no internet. A damaged file is refused before anything changes. It installs for one Windows user and needs no admin rights. It is not signed, because signing needs a paid certificate in a legal name. So Windows may show a blue warning the first time.

Removing the Mascot always keeps Ayush's own files. It asks before it deletes the agent's memory, receipts and log.

## 14. What this prototype does not protect against

Another program that already runs in Ayush's own Windows account could press the buttons in our window or use the service, as it could with any other app. Workers are kept from this: they get no shell, and new code runs in the low-integrity box. A full fix needs our own OS (Phase 1 and 2).

## 15. The tests run by themselves

When Claude Code finishes work in this project, a hook runs `cargo test`. If a test fails, Claude is sent back once to fix it. If it still fails, Ayush sees a message. The hook skips the run when the code is the same as when the tests last passed. See `.claude/settings.json` and `scripts/test-hook.sh`.

## 16. Decided by Ayush on 24 December 2026

- **The GitHub project stays public for now**, so that Muse can check it.
- **No license yet.** So nobody may reuse the code. People can only read it.
- **The final name comes later.** "Mascot OS" is a placeholder.

## 17. Phase 1 starts on Linux, as scaffolding only

**This is not "completely ours".** Everything that Ayush sees and uses in the appliance is our Rust program. The kernel below it is Linux, which other people wrote. It is a scaffold: we stand on it while we build, and it goes away when our own core can carry the weight (Phase 2).

What we compared on 24 December 2026:

| Base | Good | Bad for this step |
|---|---|---|
| **Redox** (Rust OS) | A real microkernel in Rust, active, with its own programs and screen | Last numbered release: 0.9, from 2024. Building it needs a Linux container on this laptop. Our program would need its special tools and libraries. Graphics and hardware support are early |
| **Asterinas** (Rust kernel that understands Linux programs) | Rust, active, runs normal Linux programs | Young, and made for servers in virtual machines. It comes as a 1.4 GB test system or a Docker build |
| **Motor OS, Theseus, Hermit and others** (Rust) | Interesting ideas | Made for cloud machines or research. No screen and keyboard for a person |
| **Nothing below us** (Rust straight on UEFI) | Completely ours from the first day | Months of work on drivers, memory and network before the mascot can even ask a question |
| **A small Linux kernel** | Works today, in QEMU and on real laptops. Drivers for Wi-Fi, sound and sleep exist for later steps | Not ours, and not Rust |

**Chosen: a ready-made Linux kernel, and nothing else from Linux.** There is no Linux distribution in the image: no login, no command line, no desktop, no package manager and no other program.

| Part of the image | Whose |
|---|---|
| The loader that the firmware starts (`crates/os-boot`) | Ours, Rust |
| The kernel and its few drivers for screen, keyboard, mouse, power button, network and the data disk | Linux, taken unchanged from Alpine Linux 3.25 |
| The first process, the drawing on the screen, the window, the manager, the wallet, the rules (`crates/os-shell` and the shared core) | Ours, Rust, one program |

**Why the way out stays open.** Our program asks the kernel for simple things only: files, processes, the screen's memory and key presses. It is one file with no outside libraries. Asterinas understands the same calls, and our own kernel only has to offer this short list. So the kernel can be changed later without a new agent.

**One core, two systems.** The Windows app and the appliance use the same code for the manager, rules, wallet, storage, tools and window. Only the parts that talk to the system exist twice, in small files named `windows.rs` and `linux.rs`.

**The kernel's license** is the GPL version 2. If we ever give the image to other people, we must also offer the kernel's source code. We do not give it to anybody now.

What the appliance does not protect yet:

- ~~The window and the service run as the same normal user.~~ Since entry 27 there is a wall between them.
- The image is not signed. Somebody who can change the image file could make it steal the password.

## 18. The appliance remembers on an encrypted disk

**Ayush decided on 24 December 2026: a password at each start.** Without the password nobody can read the disk. If it is forgotten and there is no recovery code, the data is gone. Entry 20 adds a recovery code and a way to change the password.

**The disk is a normal file for the virtual machine.** The appliance writes only to a disk that carries our mark, and only our script puts the mark on a new file. Every other disk is left alone, also when it is empty. That is a second lock behind the permanent rule in entry 1.

| Question | Decision | Why |
|---|---|---|
| Who encrypts? | The kernel, the whole disk (dm-crypt, AES-XTS with 512 bits of key) | The user's own files are safe too, not only the agent's data. File names and sizes cannot be seen |
| How does the password become a key? | Argon2id, 64 MB and 3 rounds for each guess. It opens a small box with two random keys (XChaCha20-Poly1305) | Guessing is slow and expensive. The keys stay the same when the password changes |
| Who sees the password? | The password screen runs as the window's user and passes it on. Only the first process opens the disk | The agent never sees the password or the key of the disk. It only gets the key for its own files |
| Which file system? | ext4, the usual one of Linux | It has a journal, so a power cut does no harm. Each write goes to the disk at once |
| Who prepares a new disk? | Our own code, about 200 lines (`crates/os-shell/src/ext4.rs`) | The usual tool is a Linux program, and the image holds only ours. Linux' own checking tool tests the result on GitHub |

What it does not protect:

- It cannot tell when somebody changes the encrypted bytes, or puts back an older copy of the file. The agent's own files and the log do show changed bytes.
- While the appliance runs, the keys are in its memory. Windows, or a program on this laptop, could read them there.
- A short password can be guessed. The screen asks for at least 8 letters and recommends three or four words.

## 19. The appliance goes online by cable

| Question | Decision | Why |
|---|---|---|
| How does the virtual machine reach the internet? | Through QEMU's own small router | QEMU passes on what goes out, like any program in Windows. No setting of Windows changes and no administrator is needed. Nobody can call in from outside |
| Who asks for the address (DHCP)? | Our own code, about 150 lines (`crates/os-shell/src/dhcp.rs`) | The image holds no Linux programs. The question tells the network nothing except the number of the network card |
| Who reads the answers? | A process with no rights. It gives one short line to the first process, which checks it again and sets the address | What comes from a network is from strangers, and root must not read it |
| Who encrypts the connections? | `rustls`, with the encryption of `graviola`. Both are Rust libraries by the same people. `graviola` contains machine code from Amazon's `s2n-bignum` that is mathematically proven | The usual choices need a C compiler for Linux, which this laptop does not have. **Weak point:** `graviola` is young. We change it when a better-tested one builds here |
| Whom do we trust? | Mozilla's list of certificate offices, inside our program. A certificate that is old, foreign or for another name is refused | The same list as Firefox. Windows has its own, so the Windows app keeps using that |
| Who can call this computer? | Nobody. Only our own service waits for calls, and only from inside. A test checks this. It does not answer a "ping" and does not use IPv6 | What is not open cannot be attacked |

**Know this about the virtual machine:** QEMU's router also leads to programs on this laptop that wait for calls from the laptop only. Our program never calls them. Before the appliance shows web pages, those addresses must be blocked.

The encryption needs a processor with AVX2, from about 2014 or later. An older one gets a clear text, and everything without the internet still works.

## 20. A recovery code on paper

| Question | Decision | Why |
|---|---|---|
| What helps when the password is forgotten? | A code with 25 signs that the computer makes by chance. It opens the same small box with the keys as the password | Nobody can guess it, and it needs no account and no internet. The disk is not written again |
| When does the user see it? | Once, after each new password. The board comes only after a click on "I wrote it down" | Nothing on the computer can show it later, so nobody else can look it up. An Enter key from before does not skip the page |
| What happens when the code is used? | The user must choose a new password and gets a new code | A code that was typed somewhere is not secret any more |
| Where can the password be changed? | Only on the password screen, before the disk opens | Then the agent needs no way to ask the first process for it. A program that takes over the agent cannot lock the user out |

The first sector of the disk now holds two sealed copies of the keys. It is written in one piece, so a power cut leaves the old one or the new one. A disk from before still opens. It gets its code with the next new password.

## 21. Battery and sleep

| Question | Decision | Why |
|---|---|---|
| Which kind of sleep? | The light one ("freeze"). All programs stop, and the memory and the screen keep what they hold | The deep one loses our screen, because we have no driver of our own for it. Many new laptops have only the light one. **Weak point:** it uses more power than the deep one, and on a real laptop the screen may stay lit. We measure this on the reference laptop |
| What happens after sleep? | The password screen comes, as after a start. It is on the screen before the sleep begins | Somebody who takes a sleeping laptop sees no data |
| What about work that is not done? | The service stays while the window is closed, and goes on after the sleep | No task is lost |
| What wakes it? | A key, the power button or the lid. Not the mouse | A closed laptop in a bag must not wake up |
| When does it turn off by itself? | At 3% on battery, seen two times in a row, 5 seconds apart | Better a clean end than a sudden one. One wrong number does nothing |

**Know this about sleep:** the key of the disk stays in the memory, as in most laptops. Somebody with special tools can read the memory of a stolen laptop that sleeps. When it is turned off, the key is gone.

A virtual machine has no battery. The tests give it a make-believe one. The lid and a real battery are not tested before the reference laptop.

## 22. Signed updates

| Question | Decision | Why |
|---|---|---|
| Where does a new version go? | The system's disk has two places. The new version goes to the one that is not in use | The old one stays until the new one works. A power cut in the middle does no harm |
| How does the computer know that it is ours? | We sign each version (Ed25519). The loader checks the signature and every byte at each start, and so does the first process before it offers one | A damaged or a foreign system never starts |
| What if the new one does not work? | The loader counts. After three starts without the board, it takes the other place, and this version is not offered again | The user can't repair it, so the computer must |
| How does a new version come? | On a disk that somebody connects. The board asks, and nothing happens without a click | A server needs an account. Entry 1 says: not without Ayush |
| Can somebody bring back an old version with a known mistake? | Not in this way. Only a newer one is offered | |
| Who checks the signature? | `ed25519-dalek`, a Rust library that many programs use | No C compiler is needed, and it also works in the loader |

**The secret key** is in the folder `keys`, only on this laptop, and never in Git. The first build makes it. Who has it can make a system that the appliance trusts. Without it, there are no more updates for a computer that is already set up.

What it does not protect yet:

- Somebody who can write on the disk from outside can change the loader itself. "Secure Boot" in the firmware can stop that. It needs a key in the firmware of the reference laptop, so we decide it there.
- An update does not replace the loader.
- Three starts that end at the password screen also count as "it does not work". Then the old version comes back. No data is lost.

**The size of the places.** Until step 7, a new system disk had two places of 128 MB. Now they have 256 MB, because the ears and the voice need the room. A disk never changes its places by itself.

| Situation | What happens |
|---|---|
| A new version fits into the place on this disk | It comes in as usual, also on an old disk with 128 MB |
| It is too large | It is refused before one byte is written. The board says so in plain words |
| Way out for an old system disk | Make a new one: run `scripts\appliance.ps1`. It writes `target\appliance\mascot-os.img` again. The user's data is on another disk, `disk\mascot.img`. It stays, with the same password |

We do not make the places larger on an old disk. For that, the second place would have to move while the system runs from this disk, and a power cut in that moment could destroy both. A new system disk takes some minutes and has no such risk.

What was wrong until step 9: the limit was a fixed number in the program, not the size on the real disk.

- The version with 128 MB refused everything above its own fixed number. So it did not write past its place, but only because its number and the size on its disk were the same. It also gave a wrong reason: "nobody we trust made it".
- The version with 256 MB did not know a disk with 128 MB at all. A small new version on such a disk could start, but nothing marked it as good. After three starts the old one would have come back.

Now one function, `Place::holds`, compares the version with the place on the real disk. The loader, the update and the image builder's test use it. `install()` asks again itself, directly before it writes.

## 23. The appliance hears with our own code

| Question | Decision | Why |
|---|---|---|
| Which speech model? | The same as in the Windows app: Moonshine v2 Small Streaming (entry 12). Its files are in the image, 142 MB | It is good, free (MIT licence), and already here |
| What runs it? | Our own Rust code (`crates/voice/src/model.rs` and `own.rs`, about 900 lines). It reads the model files and does their 45 kinds of steps | The maker's library is made for other systems and brings 24 MB of code by others. Ours needs nothing. A test compares both on the same recording |
| Is it fast enough? | Yes. In the virtual machine with two processor cores, the words come about 2 seconds after letting go | |
| Who reads the microphone? | The window, straight from the kernel, and only while the user holds **Talk** | No sound server is needed. The service can't open it, see entry 27 |
| Where does the sound come from in the virtual machine? | From the microphone of Windows, through QEMU | Windows opens it only while the appliance listens |

A real laptop needs more: other drivers, and the volume of its microphone. That comes with the reference laptop.

## 24. The appliance reads websites, but it has no browser

| Question | Decision | Why |
|---|---|---|
| How does it show a website? | Our own small reader (`crates/tool-runtime/src/reader.rs`). It shows the words and the links | A real browser engine is hundreds of megabytes of code by others, and most attacks come through the code of pages. Reading needs none of that |
| What can a page do? | Nothing. Its code does not run, cookies are not kept, and nothing is typed or sent | Then a bad page can only show wrong words. The planning model treats them as information, and the rules check each step |
| Can a website reach the laptop or the home network? | No. The appliance checks each address after it looked up the name, also when a website sends it on. A page there opens only after the user saw its address and said yes | In the virtual machine, 10.0.2.2 is the laptop itself |
| What does not work? | Pages that need a login, a robot check or their own code. Searching the whole web | "Research" and a topic still looks in Wikipedia. A full browser is a later milestone, as SPEC.md says |

## 25. The appliance speaks with a free voice, and our own code runs it

**Ayush said yes to the download on 24 December 2026.** `scripts/get-voice.ps1` gets the files and checks every byte.

| Question | Decision | Why |
|---|---|---|
| Which voice? | Kitten TTS 2 Nano, with the voice "Danny". It adds 29 MB to the image | It is free (Apache 2.0) and small. Of five voices, our ears understood this one best: 2 of 128 words were wrong. The voice of Windows does not exist here |
| What runs it? | The same engine as the ears (`crates/voice/src/model.rs`). It learned about 30 more kinds of steps and a second file format | Nothing by others is needed. A comparison with the official ONNX Runtime shows the same sound |
| Who turns a text into sounds? | Our own code (`read.rs`): numbers and short forms become words, a list of 125,000 words says how they sound, and a very small model spells the rest | The maker's program needs more than 20 other programs for this |
| When does it speak? | Only answers to requests that came with **Talk**, and at most 300 letters, as in the Windows app | Nobody wants a computer that talks all the time |
| Is it fast enough? | In the virtual machine it starts to speak 3 to 5 seconds after the answer is on the screen. It makes sound faster than it says it | Later parts are made while it speaks |
| Does the Windows app change? | No. It keeps the voice of Windows | It works, and nobody asked for another one |

The faster core also helps the ears: they need about a third less time than before.

What it can't do yet: other languages, and the volume. Turn the volume in Windows, or on the speaker.

## 26. Why the tests on GitHub failed once (run 18), and the rule from it

**What failed:** `ext4::tests::the_checking_tool_of_linux_finds_no_fault`, in the Linux job after the merge of pull request 7 (commit 31672a4). It said "the test machine must have e2fsck". That was not true. The tool was there.

**The cause:** two tests in one process.

1. All tests of `os-shell` ran as threads of one process.
2. One of them tested `keep_running`, a part of our first process. The first process gets every program that lost its parent. So it waits for *every* child of its process (`waitpid(-1)`).
3. At the same moment, the other test started `e2fsck` and waited for it. When `keep_running` was faster, it took the end of `e2fsck` away. Linux then told the other test "No child process".
4. The test took every error for "the tool is missing", so its message was wrong.

The change in pull request 7 had nothing to do with it. The fault was there since step 2, and each run could hit it.

**The proof:** on six machines of GitHub, each test ran in many new processes, with the real error printed.

| What ran | Failed |
|---|---|
| The `e2fsck` test alone | 0 of 2,400 |
| Together with the test of `keep_running` | 72 of 2,400, each time "No child process" at the same line as in run 18 |
| After the repair: all quick tests of `os-shell`, and the test of `keep_running` in its own process beside them | 0 of 2,400 |

The failed run was also the only one of 18 on a machine at Amazon. That was chance: the 64 machines that we asked all had the tool, 10 of them at Amazon, and the 72 failures came on machines at Microsoft.

**The repair:** the test of `keep_running` has its own file, `crates/os-shell/tests/restart.rs`, so it has its own process. The `e2fsck` test says "missing" only when Linux says that the file is not there. Every other error is shown as it is.

**The appliance itself** was not hit. There, only `net.rs` waits for a child beside `keep_running`, and it takes the answer from the child's output, not from its end.

## 27. A wall between the screen and the service

**The danger.** The service reads websites and files from other people. A clever text or a fault could trick it one day. Before, it ran as the same user as the window. So it could have opened the microphone, read the keyboard with the password, or taken over the window.

**The wall is the kernel's own rule about users.** It is old, simple and well tested. There are two users now, and the first process starts both programs:

| | The window (user 1001) | The service (user 1000) |
|---|---|---|
| Screen, keyboard, mouse | Yes | No |
| Microphone and speaker | Yes | No |
| Password screen | Yes | No |
| The agent's data, the user's files, their key | No | Yes |
| Memory and open files of the other one | No | No |
| Rights of root | None | None |

| Question | Decision | Why |
|---|---|---|
| Who opens the microphone? | Only the window, only while the user holds **Talk**, and at most for one minute | As before. Now nobody else can |
| Who decides to speak? | Only the window. It keeps its own list of the requests that came with **Talk** | The service can't make the computer speak by itself. It only writes the text of the answer |
| How do they talk to each other? | As before, over 127.0.0.1 with a secret word. The service leaves its address and the word in `/run/meeting`, a folder in memory. The window can read there, and nobody else | The window can't read the agent's data any more, where the word was before |
| Who starts the service? | The first process. Before, it was the window | A normal user can't start a program as another user, and that is good |
| Does the user's disk change? | No. The service keeps the number that has always owned the data | An older system can still open the disk |
| Does Windows change? | No. There, both programs belong to the user's account, and Windows asks for the microphone in its own way | |

What it does not protect:

- The service writes the text of an answer, so a tricked service can write a wrong answer. If the user asked with **Talk**, the window says it.
- A fault in the kernel could break the wall.
- The service can use the network. It needs that for research.

## 28. Why the tests on GitHub failed again (run 29)

**What failed:** `a_page_from_the_home_network_is_never_shown_to_a_cloud_model`, in the Windows job after the merge of pull request 12 (commit 997a6b1). The test could not connect to the agent's service: "Only one usage of each socket address is normally permitted" (error 10048). The wall in that pull request had nothing to do with it. The fault was there since Phase 0.

**The cause:** each connection needs a port number on its own side, and Windows chooses it. After the end, this port stays blocked for the same partner for about two minutes. The tests ask the service 40 times a second, each time with a new connection. When Windows reaches the end of its ports, it starts again at the first one, 49152. If exactly that port is still blocked for the same service, Windows does not take the next one. It refuses.

**The proof:** the acceptance tests ran many times on machines of GitHub. At each refusal, the program asked which port Windows had chosen, and listed everything on it.

| What ran | Result |
|---|---|
| Before | 14 of 288 runs failed |
| The 10 refusals that were looked at closely | Each time the port was 49152, 49153 or 49154, and each time it was still blocked for the same service |
| With the repair | 12 refusals in 192 runs, and no run failed because of them |

Three other ideas were wrong, and the measurements showed it: all ports used up (only about 10,000 of 16,184 were), any port that is still blocked (Windows avoids those, except at the start of its range), and a port that belongs to another waiting server.

**The repair:** at this error, and only at this one, `client.rs` asks for another port, at most ten times. The connection was never made and nothing was sent, so nothing can happen twice. The window uses the same code, so a click can't fail because of this either.

## 29. The test of "Stop" measured the disk

**What failed:** `t5_stop_ends_running_work_quickly`, once in 192 runs, while we measured the ports of entry 28. It allowed 2 seconds from "Stop" to the answer "Stopped".

**The cause:** the work ends at once. But the service answers only after its log is saved, and the disk of a busy test machine sometimes needs seconds for that.

**The proof:** 950 times "Stop" on ten machines of GitHub.

| | Quiet machine | Machine with two other test runs |
|---|---|---|
| Answer after 2 seconds or more | 0 of 652 | 10 of 298, the slowest after 3.9 seconds |
| The slowest answer without the waits for the disk | 0.06 seconds | 2.0 seconds |
| Last sign of life of the work after "Stop" | at once | at most 0.09 seconds |

Two other ideas were wrong: the machine did not stand still, and a file of its own would not have helped, because even alone 2 of 1,573 answers were late.

**The repair:** the limit stays 2 seconds, but the test now looks at the work itself. The worker writes to a file 20 times a second, and the time of its last write counts. The service still saves the log before it answers, because a complete log is worth more than a quick answer.

## 30. The tests with the real image are not slowed down by Windows

**What failed:** on 24 December 2026, 2 and then 12 of the 13 boot tests on the laptop. "I waited too long", always while the loader reads the system. Earlier that evening, the same program had passed three times.

**The cause:** the laptop was on battery. Then Windows saves energy and may slow down programs in the background. When it does that, Windows decides by itself: one of the three good runs was on battery, too. That is good for the user, but each test allows only 40 seconds for a step.

**The proof,** measured in turns, minutes apart:

| | As Windows likes | Not slowed down |
|---|---|---|
| A plain calculation without any virtual machine | 86 and 177 MB/s | 469 and 454 MB/s |
| One virtual machine, until the board is on the screen | 23 and 40 seconds | 5.1 and 5.1 seconds |

Other ideas were wrong: another program that uses the processor (the first tests failed before one was busy), and a machine that hangs (it only took longer).

**The repair:** the test asks Windows for full speed for its own virtual machines. No setting of the laptop changes, and nothing stays after the test. The script that starts MascotOS for the user does not do that: its window is in front when somebody uses it, and Windows slows down what is in the background. We did not measure that case.

## 31. The appliance plans with a small model, and our own code runs it

Until now the appliance understood only clear commands. Now a free request goes to a small model inside it. The model only suggests steps, as on Windows (entry 1).

| Question | Decision | Why |
|---|---|---|
| Which model? | The same as on Windows: LFM3 1.7B by Liquid AI, the file that Ollama already has (1.1 GB). The script copies it into the folder `brain` and checks its checksum. Nothing is downloaded | Ayush approved it for Windows (entry 4) |
| Its licence? | LFM Open License 1.0. Free for companies that earn less than 10 million US dollars a year. Its text must go along with every copy, so the script copies it too | Before we ever give the model to others, this needs a look by a lawyer |
| What runs it? | Our own Rust code, `crates/thinker`. It needs no program by others | A test compares it with the known program for such models (llama.cpp): the same parts of words, the same form, the same first words. Where two words are almost equally likely, small rounding differences can pick the other one. There the test compares the probabilities |
| Where does the model lie? | On a disk of its own that nobody can write to. Our program knows its size and checksum | The image stays small, and an update does not carry 1.1 GB. The checksum is part of the program that we sign, so a changed model is not used |
| What can it reach? | Nothing. It is a third user, `1002`, with no device, no data, no file and no right of root. It is alone in a network without any connection. It has two things that were opened for it before: its disk, and the place where it takes calls | The model reads words of strangers from websites. If somebody finds a fault in our code with such words, they are locked in |
| How does it suggest a step? | It calls functions from a fixed list. Before, it wrote a text in a set form | It was trained for that. It adds fewer steps that nobody asked for |
| Does it think out loud first? | No, and now also not on Windows | That took 5 to 40 seconds and did not make it better at our requests |
| What if somebody asks a question? | It answers, and the text below says that an AI model wrote it and can be wrong | A small model knows little |
| What about websites? | It picks one step at a time. As soon as the task has a page, it can only click there and read. Before that it may open an address, and an address of its own choice needs a yes | A small model opened the same page again and again. It is also safer |

**What changes on Windows:** a model in Ollama must be able to call functions. `lfm3:1.7b` is. A model that can't gives a clear error now.

**What did not work:** a list of steps with a "say" step. The model only repeated the question. And the helper threads of our code wait busily, because that is much faster. So they exist only while the model works. If not, an idle system would use whole processors.

## 32. Our own kernel grows beside Linux

Phase 2 replaces Linux by a small kernel of our own, `crates/os-core`. The kernel is the lowest program. It shares out the memory, the time and the rights. The plan with its milestones is in `SPEC.md`.

| Question | Decision | Why |
|---|---|---|
| Our own, or one that exists (Redox, seL4)? | Our own | Ayush wants a system that is ours. Redox would again be a large system by others, and seL4 is written in C. The price: we have to build everything step by step, and for a long time it can do less |
| Is all of it ours then? | The kernel is. It still uses a few small Rust packages by others: one for the talk with the firmware, and one with the shapes of the letters | We say so, as with all other parts |
| When does it replace Linux? | Only when it can do the same. Until then, both images exist | The appliance keeps working the whole time |
| How does it start? | Like Linux does: our loader checks the signature and starts it as a program of the firmware (UEFI) | The loader and the signed updates stay as they are. Rust's parts for this kind of program are here already, so nothing is downloaded |
| What if it makes a mistake? | It says what happened, on the screen and on the serial line, and starts again after 10 seconds | A kernel can't go on after a fault. But it must not stand still without a word |
| How do we test this? | A second image, only for the tests, breaks the rules on purpose: it changes its own code, runs data, uses up its stack | A wall counts only when somebody has run against it |

## 33. How programs live on our own kernel

| Question | Decision | Why |
|---|---|---|
| What may a program do? | Only what it has a handle for. A handle is a number for one thing, with rights such as "read" or "give away". A new program gets one handle from its starter, and nothing else | There is no list of users and files that a program could search for a hole. What it was not given does not exist for it |
| How do programs talk? | Through channels. A message carries bytes and handles, and does not wait for the other side | One program can serve many others and never has to trust that they answer |
| Can rights grow? | No. A copy has the same rights or fewer. This also counts for memory that is already in use | Otherwise "read only" would mean nothing |
| Who pays for memory? | The program that made something, and also the program that made this program. Channels, messages, threads, handles and tables cost a little, too | Else a program could fill the whole computer with things that the kernel keeps for it |
| Which file format do our own programs have? | The same as our loader and our kernel (PE, from Rust's target for UEFI) | It is here already, so nothing is downloaded. These programs can be moved to any address |
| How do our big programs run later, unchanged? | They are Linux programs. A small helper will lie in the same program and turn each Linux call into calls of our kernel (milestone 4) | The kernel stays small. The helper has no more rights than its program, so nobody has to trust it |
| One processor or several? | One for now. Milestone 9 brings the others | Much simpler, and so fewer mistakes |

**What we know is still open** (milestone 10): programs always lie at the same addresses, which helps an attacker. There is no protection yet against reading the kernel's memory through faults of the processor itself (Meltdown and its relatives).

## 34. Drivers are normal programs

| Question | Decision | Why |
|---|---|---|
| What does the kernel know about devices? | Four things: ports, memory of a device, memory that a device may read, and interrupts. Each is a handle | The kernel stays small, and a driver gets only its own device |
| Who gives them out? | The first program. It finds the devices, starts the drivers and starts them again | One place decides, and it is not in the kernel |
| What happens when a driver ends? | Its device is made quiet. Then the driver starts again, each time after a longer wait. After six quick ends in a row it stays off | A mistake at the start would else use the processor for ever |
| What do programs notice of that? | Their channel closes. They ask for the new driver and repeat their last order. The same order twice does no harm | The driver has nothing in its memory that somebody could lose |
| Which devices? | Those of our virtual machine: "virtio" disk and mouse, the PC keyboard, and the picture that the firmware set up | The tests need them now. A real laptop needs others (milestone 11) |
| Where are the drivers? | All in one file with the first program. Each start gives it a name | One small file. What a driver may do comes from its handles, not from its file |

**Still open** (milestone 10): a device can write to any place of the memory, so an evil driver could use its device for that. SPEC.md says more.

## 35. Programs for Linux run on our own kernel

| Question | Decision | Why |
|---|---|---|
| Where do the calls to Linux go? | The kernel sends them to a helper in the same program. The helper does what Linux would do, with calls of our kernel | Our programs stay as they are. The kernel knows nothing about Linux, only that some calls go somewhere else |
| How do we know that the helper is right? | The same test file runs on real Linux and on our kernel | So the tests can't be wrong in the same way as the helper |
| Who has the files? | One "files" program. It gives each program only the folders on its list, for reading or also for changing | A program can't leave its folders, also not through a link or ".." |
| Users and rights of files? | Kept and shown, but they decide nothing. The list of folders decides | One wall that is always there is better than two that nobody understands |
| What does a wrong address do? | It ends the program, also inside of a Linux call. Real Linux would give an error | None of our programs needs that error |
| New code while a program runs? | Not allowed | None of our programs needs it, and attackers do |
| Which calls are there? | About 90 that our programs use. All others give "not known", and the log names them once | We add what we need, and no more |

## 36. Our own encrypted disk

| Question | Decision | Why |
|---|---|---|
| Whose way to keep files? | Our own, small one, made for this. Not ext4 | ext4 is large, and it needs a second layer for the encryption. Ours does both at once |
| What does a power cut do? | Nothing. We never write over something that counts. One small write at the end makes all new things count | A test on this computer cuts the power 300 times at any write, also in the middle, and with the writes in the wrong order |
| Who notices a changed block? | The program that keeps the files. Each block has a seal, and the seal lies in the block that leads to it | Linux in Phase 1 only hides the text. Here a changed or an old block is an error |
| What is not noticed? | Somebody puts back an old copy of the whole disk | For that, a chip in the computer must remember a number. That comes with a real laptop |
| Which cipher? | XChaCha20-Poly1305, the same as for the agent's files | One recipe, and it needs no special commands of the processor |
| When is something saved? | When a program says so, when it closes or renames a file, and in any case after one second | Phase 1 saved each write at once. This is faster, and a finished file is just as safe |
| After a mistake in the program with the files? | It starts again and gets the key from the one who started it | The user does not type the password again. The first program is trusted anyway |
| The disks of Phase 1? | Our kernel does not touch them, and Linux does not touch ours | How they move over is decided when the appliance changes to our kernel |

## 37. The Mascot on our own kernel

| Question | Decision | Why |
|---|---|---|
| Another window for our kernel? | No. The same file runs on Linux and on our kernel | Only one Mascot to test and to repair. The same boot tests check both |
| Pipes, and calls inside the computer? | Each is a channel of our kernel, between the two programs | A small program ("talk") only brings them together. It never sees what they say |
| Who may call whom? | The service may be called. The window may only call. All others can do neither | A strange program can't reach the service, and can't pretend to be it |
| The screen, the keys and the mouse? | The helper shows them as the files that Linux would show | The window stays as it is |
| Who asks for the password and starts the others again? | A program of its own ("house"). It has the key, and no device but the screen test and the power button | The first program stays small. If the house ends, so does all that it started |
| What if the files start again? | They get the key from the first program. The house makes the folders in memory anew and starts the service again | Else the service would work with files that are gone |
| Sleep? | For now it only locks the screen | Real sleep comes with milestone 9 |

## 38. The internet on our own kernel

| Question | Decision | Why |
|---|---|---|
| Write the language of the internet ourselves? | No. `smoltcp`, a Rust library made for small systems. Our part is the driver, and who may talk with whom | Mistakes there are easy to make and hard to see. Its licence (0BSD) allows everything |
| One program for the card and the internet? | Two. "card" knows the device, "net" knows the network | "net" reads what strangers send, so it gets no device. If "card" ends, the calls go on |
| Who may go outside? | Only the agent's service, as a right with a name ("net0") | On Linux, the window could do it, too |
| Who encrypts? | The service itself, as before | "net" and "card" see only what everybody on the way sees |
| A call breaks off? | The program gets an error, and never a normal end | Else half a page could look like a whole one |
| Calls from outside? | There is no way to ask for them | Nothing of ours needs them |

## 39. Safe to change

| Question | Decision | Why |
|---|---|---|
| Other rules for updates on our kernel? | No. The rules moved into `os-update`, and both systems use the same lines | A rule that is there twice is wrong in one place some day |
| Who may write a new system? | A program of its own ("update"). Only the house may ask it | The window only says that the user clicked |
| What is the recovery image? | The usual image with a mark in its first bytes. The mark is not signed. It only decides which page comes first | No second system to build and to test. A false mark can do nothing without a click |
| What does it repair? | The loader and the first place. It empties the second one | Else a broken but newer system there would start again |
| Which disk does it write to? | Only one with our list of partitions and the mark of our own kernel. If it finds none or two, it writes nothing | A wrong disk would be lost for ever. One with the Linux system has another kind of data disk |
| And if the list of partitions is gone? | Then the user needs a new system disk. The data is on another one | Nothing on such a disk says that it is ours |
| Can it bring back an old system? | Yes, the one from the day when it was made | Whoever holds the disks in their hands could do that anyway |
| Why the same bytes twice? | So everybody can check that an image comes from this source, and from nothing else | The linker wrote the time into the programs, and the compiler the names of folders on this laptop. Both are gone |

The image is the same for the same source, version, key and version of Rust. The tests build it a second time in another folder and compare.

## 40. The voice on our own kernel

| Question | Decision | Why |
|---|---|---|
| Who drives the sound card? | A small program of its own ("sound"). It gives only the window a line to it | The service and the password screen can't listen, whatever they do |
| When is the microphone on? | From the moment when a program opens it until it closes it or ends. The driver says "on" and "off" in the log | So a mistake in the window can't leave an open ear |
| How do the ears and the voice get their files? | The window can read the files of our signed system in memory. Nobody copies them | 180 MB would be there twice |
| Does the driver wait for the card? | Only a moment, for orders. For sound it answers at once, and the helper asks again | One slow reader can't block the other end |
| What if the window is late, on a busy computer? | The driver keeps the last 40 seconds. When the user lets go, the window still takes what waits there | It kept 2 seconds before. In a test on a busy computer, the start of a sentence was lost |
| How much memory does the window get? | At most 768 MB, before 384 MB | The ears need it while they listen |

The image with the voice needs more than 128 MB of memory to start. The test of small computers uses one without these files.

## 41. Battery and sleep on our own kernel

| Question | Decision | Why |
|---|---|---|
| Who understands the code of the firmware? | A small reader of our own (`aml.rs`) | The ready ones need a test version of Rust. Ours does only what a battery question needs |
| What can this code do? | Count, and read the lists. It gets no port, no device and no memory. It also has a limit of steps, of depth and of size | It is the code of others, and it can be wrong or never end |
| What if it wants to ask a device? | Then there is no answer, and we show no battery | An invented number would be worse |
| How does the agent hear of the battery? | The program writes the same small files as Linux. Only it can write there, and the service, the window and the password screen can only read | The agent stays the same |
| What does "sleep" mean? | "house" saves all files and holds the window and the service. The kernel does not let them run at all | They can't miss a step, because nothing goes on without them |
| Who hears the keys then? | Only "house". Any key or the power button wakes it, and then it asks for the password. The mouse does not | Nobody types into a window that is not there |
| Does it save power like Windows? | Not yet. The processor rests, and the rest stays on | Deep sleep depends on each laptop. It comes with the spare one |

The reader was also tried with a copy of the lists of a real laptop. It read all 25 lists. But that battery can only be asked through a chip that has no driver yet.

## 42. Several processors on our own kernel

| Question | Decision | Why |
|---|---|---|
| Can two processors work in the kernel at the same time? | No. There is one lock for the whole kernel | It is simple, so it is easier to check. The kernel does only short things. Programs still run at the same time |
| Who runs where? | There is one list of all that want to run. Each processor takes the next one | Nobody waits while a processor has nothing to do |
| What if a program loses memory, is stopped or has to stand still? | First all other processors leave this program. Only then the kernel changes anything | Else another thread could still use memory that belongs to somebody else by now |
| Does the start wait for the other processors? | No. Each one joins when it comes | One that never comes does no harm |
| What if the clock of a processor says something else? | It has to stay away. The clock of the firmware shows this. Smaller differences never let the time go back | All programs trust the time |
| How many do we use? | At most 64 | That is enough for laptops |

## 43. The planning model on our own kernel

| Question | Decision | Why |
|---|---|---|
| What runs there? | The same file as on Linux, as a third program beside the window and the service | One model, one set of tests |
| What may it do? | Read its own disk, and answer at one address. The disk's driver refuses everything but reading, and the program that connects others refuses every other call | The model reads what others wrote. If somebody tricks it, it has nothing to steal and nobody to tell |
| Who finds its disk? | "house" reads the first bytes of each disk, once | The model never sees another disk |
| How much memory? | At most 2 GB. It looks first how much is free | A computer with little memory goes on without it |
| Is it the same speed? | It answers about as fast, but it needs longer to get ready | Our disk driver does one thing after the other |

## 44. The security check of our own kernel

The whole kernel was read again, line by line. And in each test run, programs make about five million random calls, on one to twelve processors.

| Found | What we did |
|---|---|
| A program could start another one, let it stand still, and end. Nobody could reach the other one any more, and it kept its memory for ever. The random calls found this | When a program ends, all that it made end too |
| The kernel remembered each thread that ever waited for a thing, also after the thread ended. This list grew slowly | It forgets those that ended before the list grows |
| A program could ask for an address that it can write and run at the same time | The kernel refuses this. So a mistake in a program is harder to use. An evil program can still put the same memory at two addresses |

| Question | Decision | Why |
|---|---|---|
| Do we protect against processors with "Meltdown"? | No. The kernel says at the start if a processor can have it | It needs two sets of tables for each program. New processors don't have the mistake |
| Can an evil driver take over the computer? | Yes, through its device. Only our own drivers get this right | A wall against this needs a driver for each kind of computer. It comes with the spare laptop, if at all |
| Did somebody from outside check it? | No | Before others use it, somebody who did not write it should read it |

## Needs Ayush

Ayush decided on 24 December 2026 that both of these wait. Nothing here is downloaded.

| What | Why it needs Ayush | File, source, size, SHA-256 |
|---|---|---|
| A real laptop, with Wi-Fi | A spare laptop, never the main one (entry 1). Then new drivers, 378 MB | `alpine-standard-3.25.1-x86_64.iso` from `dl-cdn.alpinelinux.org`, `13057c3b790989a1a37a7543818545152a78d6eb7e90c8cbe7b48e98fc19fbc9` |
| Coding workers in a strong box | New download, 317 MB, and a sign-in that only Ayush can do. The box comes with it, because it must fit what the worker needs | Claude Code 2.1.358 for `linux-x64-musl` from `downloads.claude.ai`, `ef4c574a90b1cfe128cd39f4a607567fad10312e130db64057e9a60ed3c4c3ac` |
