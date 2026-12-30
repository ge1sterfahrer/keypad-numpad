# KeypadNumpad: type codes on in-game keypads

Approved in chat on 2026-12-27. Points marked (call) were settled while writing this down.

## Why
Keypads on safes and locked doors in GTA VI only take arrow keys and Enter. The player wants to type the digits.

## Goals
- Digit keys (top row and numpad with Num Lock on) enter that digit on an open keypad.
- Backspace presses `#`, which resets the entry. `*` does the same on a door, but on a safe only deletes the last digit. Digits still waiting are dropped first (call).
- Arrow keys, Enter and the pad keep working. Using one while digits are waiting drops the waiting digits (call).
- 4-, 5- and 6-digit keypads need no special handling: the game counts the digits.
- No wrong button is pressed as far as the plugin can tell: every move is confirmed by the game, any surprise clears the
  queue, and arrows, Enter, d-pad, A and B are kept from the game while a press is sent. The analog stick, and a keypad
  that takes more than a frame to react to simulated input, leave a gap of a frame or two.

## Non-goals
- Reading, showing or filling in the correct code. Writing game memory. Keypads with another layout. Other game builds.

## Approaches
1. **Simulate cursor moves and presses (picked).** Only uses calls the game makes anyway. Slower than a direct write.
2. Write digits into the keypad's script object. Instant, but the fields aren't decoded and a mistake corrupts state.
3. Call the script's press handler directly. No cursor travel, but it needs a delegate call nobody has tested.

## Facts from the KeypadProbe recordings (build 1794606036)
Script `08D17348`. The pcs are the current script frame's unless said otherwise.

| Signal | Native | How to recognise it |
|---|---|---|
| keypad open, once per frame | `0x89ED4E3CEB6ADDBD` | frame 0 is `08D17348:0x631B13` |
| highlighted button | `VI_SNAP_OBJECT_JOINT_TO_RATIO` `0xE0D1FF3D2AB4AA5C` | frame 0 is `08D17348:0x631AA1` (opening) or `08D17348:0xD6C98` (move), low half of arg 3 is `0x3F800000`; low half of arg 2 is the joint |
| button pressed | `VI_CREATE_SOUND_HANDLE` `0xEA8BDD2E7DA931BA` | low half of arg 1 is `0x45021B6F` and frame 1 is `08D17348:0xD66B4` |

- Joints are numbered in the order `0`, `1`-`9`, `*`, `#`, but the first one depends on the model: a door keypad uses
  4-15, a safe keypad 8-19. Seen in one recorded opening each, at the same call sites; all twelve safe buttons were seen,
  on the door all but `*` (14, inferred).
- Both highlight `1` on opening, so the joint of `0` is the opening joint minus 1, kept until the next opening. A move
  before any opening is ignored.
- Grid: `123 / 456 / 789 / *0#`. Moving right off the edge seems to wrap (inferred from recording 1); up and down off the
  edge was never seen. Routes therefore stay inside the grid.
- A move shows within 1-30 ms. The press sound comes 165-225 ms after Enter. The quickest accepted repeat was 774 ms after
  the previous Enter; whether faster ones work is unknown.
- Controls: `INPUT_MINIGAME_MOVE_LR` `0xB2915FE0`, `INPUT_MINIGAME_MOVE_UD` `0x597C337F`, `INPUT_MINIGAME_ACTION`
  `0xAABDB7DE`, `INPUT_MINIGAME_QUIT` `0xE9094BA0`, and five without names: `0xA5FB9DC0`, `0x390937FC`, `0x914F6EDD`,
  `0x0A1E5701`, `0x53296B75`.

- The keypad has its own queue of presses. At the once-per-frame call, argument 0 of the current script frame is the keypad
  (type 4433 of `08D17348`); its field +0xD0 is the queue (type 7211 of `B6CB0CEB`) with head +0x10, tail +0x14, size +0x18
  and version +0x1C. It behaves like .NET's `Queue<T>`: all 22 recorded presses were put in and taken out again long before
  the sound, and a wrong code cleared it about half a second after the last sound.

## Faster entry (approved in chat on 2026-12-30)
- A press is confirmed by the queue instead of the sound, and the 250 ms pause after the sound is gone. The mod only reads
  the queue.
- While a press waits in the queue the cursor stays where it is and no other press is sent. So the digit is right whether the
  game remembers the button or looks at the cursor when it takes the press out, and at most one digit can't be taken back.
- If a move or press during the animation gets no reaction, or the queue doesn't follow the presses, the mod goes back to
  waiting for each sound until the keypad opens again, and logs it. Without a readable queue it does the same.
- The game clears its queue after a wrong code, and a press lost that way never makes its sound. A clear leaves the tail at
  0, so whenever the tail is 0 (about every fourth press) the mod waits for the sound before it sends anything else. If the
  sound doesn't come, the remaining digits are dropped and the player sees a message.
- Tried in the game on 2026-12-30: the keypad takes presses during the animation. Four came about 100 ms apart, and a
  4-digit code typed fast was accepted while the animation still caught up. Typing more digits than the code has led to a
  press without a sound and to one that got no reaction, and the mod said so and went on slowly.
- Accepted: the player's own arrow keys can shift the one digit waiting in the game, if the game looks at the cursor late.
  Blocking the arrows for that long would be worse.

## Unproven, and how the mod deals with it
Settled on 2026-12-27: in the game the keypad took the simulated input, and all 20 logged presses were confirmed,
repeated digits and digits typed ahead included.

- **Whether the keypad accepts simulated input at all.** `SET_CONTROL_VALUE_NEXT_FRAME` `0x045C4FA1175DA798`
  (pad, control hash, float) works for the ATM in BetterMoneyTransfer. F8 with a keypad open runs a self-test: each control
  except QUIT, with +1 and -1, on pads 0 and 2, and logs what the keypad did. One game session then answers it (call).
- **Which sign means right and down.** The mod starts with + for both and corrects itself from the confirmed cursor (call).

## Constraints
- ViceHook 0.10.0 or newer (`nativeWatch`, looked up by name). Other game builds: say so and stay idle.
- Watchers run on game threads: no natives, no waiting, locks only for a copy, panics caught.
- Digit keys and Backspace are kept from the game with `blockGameKey` only while a keypad is open.

## Left to the builder
File layout inside the plan's interfaces, log wording, exact timing constants after in-game tests.
