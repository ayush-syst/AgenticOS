# Try it yourself

This takes about 10 minutes. All money is test money.

1. Open `dist\MascotSetup.exe`. Say Yes to install. The blue mascot appears at the bottom right.
2. Click the mascot. Its panel opens.
3. Type each line below, or hold **Talk**, say it, check the words in the box, and press **Send**.

| Say or type this | What should happen |
|---|---|
| `Run Claude and make a tiny tip calculator in this folder` | It asks first, because your words go to Anthropic. After your yes, files appear and the tests run. |
| `Research solar eclipses and make a summary file` | It saves the sources and a summary. Click **Open the summary**. |
| `Pay for this test item` | Pick the notebook. It asks, then pays with test money and gives a receipt. |
| `Pay for this test item` | Pick the headphones. It refuses, because ₹4,999 is over the limit. |
| `Delete old notes.txt` | It asks first. Say No, and the file stays. (Make a file with that name in your `Mascot` folder first.) |
| `Send this message to asha@example.org: lunch at one?` | It asks first. After a yes it makes a draft. It cannot send yet. |
| `Publish this post on my blog: Hello world` | It asks first. After a yes it makes a draft. It cannot publish yet. |
| `Run Claude and make a chess game in this folder`, then press **Stop** | The work ends in about a second. |
| `Open Chrome, go to example.com and tell me what it says` | A Chrome window opens and the answer appears. |
| `Order a pizza for me` | It asks for the pizza, the address and a yes. Then it shows a pretend order and a receipt. |

This is how it looks when it asks, and after a payment above the limit:

![It asks before it pays](pictures/pay-asks.png) ![It refuses above the limit](pictures/pay-blocked.png)

Then look at the other tabs:

- **Wallet:** the balance, the limits, all receipts, and the red Freeze button.
- **Memory:** what it remembers. You can forget one thing, save a copy or delete everything.
- **Rules:** what it may use without asking. You can take each one back.
- **Log:** everything it did.

To stop the Mascot: Rules tab, **Quit the mascot**. To remove it: Windows Settings > Apps > Mascot > Uninstall.

## The same tests, run by the computer

`scripts\demo.ps1` does all of this in the real window and saves pictures in `target\demo\pictures`. It uses Claude Code for two short jobs.
