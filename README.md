# KeypadNumpad

![A wall keypad with keyboard keycaps as its buttons, next to the words Keypad Numpad: type the code on your keyboard](https://raw.githubusercontent.com/ge1sterfahrer/keypad-numpad/main/art/cover.png)

A single-player mod for GTA VI that lets you type the code on the keypads of safes and locked doors. Without it you pick each digit with the arrow keys.

You still have to know the code. The mod doesn't look for it, show it or change the game's memory. It moves the cursor and presses the buttons with simulated input, one step at a time, and waits for the game to confirm each step. That takes up to about half a second per digit, and you can type ahead.

## What you need

- GTA VI build **1794606036**. On any other build the mod says so and does nothing.
- [ViceHook](https://github.com/0x000NULL/vicehook) 0.10.0 or newer, already working with your launcher. Its [install guide](https://github.com/0x000NULL/vicehook#install) has the steps.

It was tested with ViceHook 0.36.0 on a door and a safe, both with 4 digits. Longer codes should work the same way, as the game counts the digits, but nobody has tried one yet.

## Install

1. Download `KeypadNumpad-<version>.zip` from the [latest release](https://github.com/ge1sterfahrer/keypad-numpad/releases/latest) and unzip it.
2. Copy `KeypadNumpad.asi` into your launcher's mods folder, the one with `ViceHook.dll` in it. ViceHook lists [the folder for each launcher](https://github.com/0x000NULL/vicehook/blob/main/docs/wiki/launchers.md). ViceHook's `install.bat` doesn't take this zip, so copy the file yourself.
3. Start the game. If it's already running, open ViceHook's console and type `reload`.

To check that it worked, open `KeypadNumpad.log` in the mods folder. The last line should end with `ready`. If the mod can't work, a message in the game and the log say why.

**Update:** replace `KeypadNumpad.asi` with the new one, then restart the game or type `reload`.

**Uninstall:** delete `KeypadNumpad.asi` and `KeypadNumpad.log` from the mods folder.

## Use

Open a keypad and type the code.

| Key | With a keypad open |
|---|---|
| `0` to `9`, top row or numpad with Num Lock on | Enters the digit |
| Backspace | Drops the digits still waiting and presses `#`, which resets the entry. On a safe, `*` only deletes the last digit; the mod has no key for it |
| Arrow keys, Enter, pad | Work as always, and drop the digits still waiting |
| F8 | Starts or stops the [self-test](#self-test) |

Up to 12 digits wait in order. The game doesn't get the digit keys and Backspace while a keypad is open.

If something unexpected happens, such as a move the mod didn't make, it drops the waiting digits instead of guessing. Type them again, or press Backspace first to start over.

## If it doesn't work

| What you see | What to do |
|---|---|
| No `KeypadNumpad.log` in the mods folder | The mod wasn't loaded. Check that `KeypadNumpad.asi` is next to `ViceHook.dll`, and look at `ViceHook.log`. |
| `game build ... isn't supported` | The mod only works with the build above. |
| `needs ViceHook 0.10.0 or newer` | Update ViceHook. |
| The numpad does nothing, the top row works | Turn Num Lock on. |
| Nothing happens after a `reload` with the keypad open | Close the keypad and open it again. |
| `the keypad doesn't react` | Run the [self-test](#self-test). |

## Self-test

You only need this if digits do nothing on a keypad. It shows which of the keypad's controls react to simulated input.

It tries 8 of the keypad's 9 controls (not the one that leaves), with +1 and -1, on pads 0 and 2. That is 32 trials in about 20 seconds, more if a control closes the keypad.

**It presses buttons on the keypad**, so use one where a wrong entry doesn't matter. Open it, keep your hands off the controls and press F8. F8 does nothing without an open keypad.

- F8 again or any other key from the table stops it. The next F8 continues with the interrupted trial.
- If a control closes the keypad, open it again and press F8. The test continues with the trial after that one. Leaving the keypad yourself looks the same in the log, so stop the test first.
- After the last trial it starts over at 1.

Each trial gives a line in `KeypadNumpad.log`. The number in front is milliseconds since the mod loaded.

```text
[81234] self-test 1/32: pad 0, 0xB2915FE0 INPUT_MINIGAME_MOVE_LR, +1: 1 -> 2
[83640] self-test 5/32: pad 0, 0xAABDB7DE INPUT_MINIGAME_ACTION, +1: pressed
[84245] self-test 6/32: pad 0, 0xAABDB7DE INPUT_MINIGAME_ACTION, -1: nothing
[87910] self-test 9/32: pad 0, 0x390937FC unnamed, +1: keypad closed
```

- `1 -> 2` is the highlighted button before and after, `pressed` means a button was pressed, `keypad closed` that it closed during the trial, and `nothing` that the keypad didn't react.
- Typing digits needs three things on pad 0: a move for `MOVE_LR` and for `MOVE_UD`, and `pressed` for `ACTION` with +1. Which sign moves which way doesn't matter, as the mod finds that out.
- If all 32 lines say `nothing`, the keypad doesn't take simulated input this way. If `the game refused the simulated input` stands before them, the game's function turned it down before the keypad could see it.

## Other lines in the log

- `pressed 412 ms after typing`: a digit arrived. The log doesn't say which, as that would give away the code.
- `dropped the waiting digits: ...` and `stopped: ...`: why the mod gave up on what was typed.
- `... going on slowly`: from here until the keypad opens again, each digit waits for the sound of the one before. Either the keypad took no input while a button was still moving, or the mod couldn't follow the game's own list of presses. The digits are still entered.
- `the game refused the simulated input`: the game's function for it reported a failure. Noted once per move, press or trial.
- `the keypad doesn't react` and `the keypad didn't confirm a press`: also shown in the game. The second one can also come up if you type more digits than the code has.

## Limits

- After a reload with a keypad open, digits do nothing until you close it and open it again.
- Don't move the cursor while digits are being entered. The arrow keys, Enter, the d-pad, A and B are kept from the game while the mod sends a press, but the analog stick isn't. If it moves the cursor in that moment, the button next to the right one can be pressed. The same can happen with any of them if the keypad takes more than one frame to react to simulated input.
- If you use the arrow keys, the d-pad or the stick while the game is still busy with an earlier digit, the one digit already waiting in the game may land on the button you moved to. Whether the game does this isn't known.
- Only keypads of the script `08D17348` with the usual layout (`123`, `456`, `789`, `*0#`) that open with the cursor on `1` work.

## Build

This needs Rust with the `x86_64-pc-windows-msvc` target. The [repository](https://github.com/ge1sterfahrer/keypad-numpad) has the source.

```powershell
pwsh -File build.ps1
```

That gives `dist\KeypadNumpad.asi`. `pwsh -File package.ps1` builds the release zip too.

To release, set the version in `Cargo.toml`, commit it with the updated `Cargo.lock`, and push a tag such as `v0.0.1`. The release workflow runs the checks, builds the zip and publishes it.

## Credits

The script VM layout and the way to simulate input come from [BetterMoneyTransfer](https://github.com/neocromicon/BetterMoneyTransfer) by neocromicon (MIT, see `licenses/BetterMoneyTransfer.txt`).
