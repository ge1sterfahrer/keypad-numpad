# keypad-numpad

A plugin for GTA VI single-player, loaded by [ViceHook](https://github.com/0x000NULL/vicehook). It lets you type the digits on the keypads of safes and locked doors instead of picking each one with the arrow keys.

You still have to know the code. The plugin doesn't look for it, show it or write to the game's memory. It moves the cursor and presses the buttons with simulated input, one step at a time, and waits for the game to confirm each step.

**It hasn't been tried in the game yet.** It isn't proven that keypads accept simulated input; the self-test below finds out. The plugin works with game build 1794606036 only and stays idle on any other.

## Install

1. Copy `KeypadNumpad.asi` into the mods folder, next to `ViceHook.dll` (0.10.0 or newer).
2. Start the game. If it's already running, type `reload` in ViceHook's console. Do that too each time you replace the file.

`KeypadNumpad.log` in the mods folder then ends with `ready`. If the plugin can't work, a message in the game and the log say why.

## Keys

| Key | With a keypad open |
|---|---|
| `0` to `9`, top row or numpad with Num Lock on | Enters the digit |
| Backspace | Drops the digits still waiting and presses `#`, which resets the entry |
| Arrow keys, Enter, pad | Work as always, and drop the digits still waiting |
| F8 | Starts or stops the self-test |

You can type ahead: up to 12 digits wait in order. The game doesn't get the digit keys and Backspace while a keypad is open.

If something unexpected happens, such as a move the plugin didn't make, it drops the waiting digits instead of guessing. Type them again, or press Backspace first to start over.

## Self-test

It tries 8 of the keypad's 9 controls (not the one that leaves), with +1 and -1, on pads 0 and 2. That is 32 trials in about 20 seconds, more if a control closes the keypad.

**It presses buttons on the keypad**, so use one where a wrong entry doesn't matter. Open it, keep your hands off the controls and press F8. F8 does nothing without an open keypad.

- F8 again or any other key from the table stops it. The next F8 continues with the interrupted trial.
- If a control closes the keypad, open it again and press F8. The test continues with the trial after that one. Leaving the keypad yourself looks the same in the log, so stop the test first.
- After the last trial it starts over at 1.

Each trial gives a line in `KeypadNumpad.log`. The number in front is milliseconds since the plugin loaded.

```text
[81234] self-test 1/32: pad 0, 0xB2915FE0 INPUT_MINIGAME_MOVE_LR, +1: 1 -> 2
[83640] self-test 5/32: pad 0, 0xAABDB7DE INPUT_MINIGAME_ACTION, +1: pressed
[84245] self-test 6/32: pad 0, 0xAABDB7DE INPUT_MINIGAME_ACTION, -1: nothing
[87910] self-test 9/32: pad 0, 0x390937FC unnamed, +1: keypad closed
```

- `1 -> 2` is the highlighted button before and after, `pressed` means a button was pressed, `keypad closed` that it closed during the trial, and `nothing` that the keypad didn't react.
- Typing digits needs three things on pad 0: a move for `MOVE_LR` and for `MOVE_UD`, and `pressed` for `ACTION` with +1. Which sign moves which way doesn't matter, as the plugin finds that out.
- If all 32 lines say `nothing`, the keypad doesn't take simulated input this way. If `the game refused the simulated input` stands before them, the game's function turned it down before the keypad could see it.

## Other lines in the log

- `pressed 412 ms after typing`: a digit arrived. The log doesn't say which, as that would give away the code.
- `dropped the waiting digits: ...` and `stopped: ...`: why the plugin gave up on what was typed.
- `the game refused the simulated input`: the game's function for it reported a failure. Noted once per move, press or trial.
- `the keypad doesn't react` and `the keypad didn't confirm a press`: also shown in the game.

## Limits

- After a plugin reload with a keypad open, digits do nothing until you move the cursor once.
- Don't move the cursor while digits are being entered. The arrow keys, Enter, the d-pad, A and B are kept from the game while the plugin sends a press, but the analog stick isn't. If it moves the cursor in that moment, the button next to the right one can be pressed. The same can happen with any of them if the keypad takes more than one frame to react to simulated input.
- Only the keypad model of the script `08D17348` is known.

## Build

```powershell
pwsh -File build.ps1
```

This needs Rust with the `x86_64-pc-windows-msvc` target and gives `dist\KeypadNumpad.asi`.

## Credits

The script VM layout and the way to simulate input come from [BetterMoneyTransfer](https://github.com/neocromicon/BetterMoneyTransfer) by neocromicon (MIT, see `licenses/BetterMoneyTransfer.txt`).
