# What stays and what leaves

This page is about the Windows app. **The appliance** (the system that starts by itself in a virtual machine) has no Chrome and no coding workers yet. It hears you only while you hold **Talk**, and the sound never leaves it. Only the window can use the microphone. The part that reads websites and files can't. It makes its voice itself, so the words that it says go to no speech service. Somebody near the computer can hear them. It reads a website when you ask for one, and that website sees your internet address. It keeps no cookies. Its planning model runs inside it, too. It can call nobody, so what you write to it stays there. In the table below, only the lines "Research" and "An online planning model" count for it. Its network also sees the names of the websites it asks for, as with every computer. It keeps everything on its own disk, which is the file `disk\mascot.img` on this computer. The whole disk is encrypted with your password. Without the password nobody can read it, and only the recovery code on your paper helps if you forget it. The computer does not keep that code. From outside one can only see that it is a Mascot disk, how large it is and which parts were used. To delete everything, delete that file.

**Stays on this computer:** your memory notes, rules, wallet, receipts, log and your voice. The planning model from Ollama also runs here, so free talk with it stays here too. The saved files are encrypted for your Windows account.

**Your voice:**

- The microphone is on only while you hold **Talk**, and at most 60 seconds. Letting go or leaving the window turns it off.
- A small speech model on this computer turns the sound into text. No sound and no text goes to a speech service. The speech library cannot use the internet. Microsoft's part of it (ONNX Runtime) can write usage events for Windows, without sound or words. The Mascot switches that off.
- The sound stays in memory for a moment and is then thrown away. It is never saved.
- The text goes only into the Ask box. After you press Send it is treated like typed text, so the table below counts.

**Leaves this computer only when you ask for it:**

| When | What goes out | Where | Does it ask? |
|---|---|---|---|
| A coding job | Your words, and files in the chosen folder | Anthropic (Claude Code) or OpenAI (Codex) | Yes. You can allow normal jobs for always. Jobs with private data ask every time. |
| Research | Your topic | Wikipedia | Only if the topic holds private data, such as a phone number |
| Chrome | The pages you ask for | Those websites | Before it presses a button that can change something |
| An online planning model, if you connect one | Your request, a file you ask it to work on, and the text of web pages and sources it works on. Secrets and your private notes in page text are blanked out. Pages of your home network are never sent. | The company you chose | Yes, the first time. Private data in your words or files asks every time. |

Card numbers, passwords and keys are never sent.

There is no usage tracking. Nobody gets reports about you, and that includes the makers of the Mascot.

**Your data is yours.** In the Memory tab you can save a readable copy of everything, or delete everything.
