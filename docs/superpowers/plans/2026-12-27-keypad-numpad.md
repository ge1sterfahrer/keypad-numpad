# KeypadNumpad Implementation Plan

> **For agentic workers:** implement task by task, test first. Steps use checkbox syntax for tracking.

**Goal:** a ViceHook plugin that lets the player type digits on an open in-game keypad.

**Architecture:** native watchers turn game calls into `Signal`s. A pure state machine (`Driver`) turns signals and typed
buttons into simulated control values. The plugin fiber connects the two each frame and calls the game.

**Tech Stack:** Rust 2024, no dependencies, `cdylib` renamed to `.asi`, ViceHook SDK exports.

**Spec:** `docs/superpowers/specs/2026-12-27-keypad-numpad-design.md`

## Global Constraints
- Game build 1794606036 only; ViceHook 0.10.0 or newer; `nativeWatch` through `GetProcAddress`.
- Never write game memory. Never read or log a keypad's correct code.
- `cargo test`, `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` must be clean.
- Reuse from `../keypad-probe/src`: `mem.rs`, `vm.rs`, `ffi.rs`, `log.rs`, `build.ps1`, `Cargo.toml`. Copy, then drop what isn't
  used. Keep the MIT attribution to BetterMoneyTransfer in `vm.rs`, and add its license text under `licenses/`.

## Review Focus
- Typing faster than the keypad accepts: digits wait in order, none is lost or doubled.
- The keypad closes or the game pauses with digits waiting: the queue is dropped, nothing is pressed on the next keypad.
- A frame hitch of 500 ms: not mistaken for a closed keypad.
- The player uses arrows, Enter or the pad mid-queue: waiting digits are dropped, no wrong button is pressed.
- The plugin is reloaded with a keypad already open: the cursor is unknown until the first move, so digits do nothing and
  aren't kept from the game.

### Task 1: Grid and driver (pure logic)
**Files:** create `src/grid.rs`, `src/driver.rs`, `Cargo.toml`, `src/lib.rs`; tests inline.

**Produces:**
```rust
// grid.rs
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Button(u8);                        // 0-11 in reading order: 1..9, *, 0, #
impl Button {
    pub const HASH: Button;
    pub fn digit(d: u8) -> Option<Button>;    // 0-9
    pub fn from_bone(bone: u32) -> Option<Button>;
    pub fn step(self, axis: Axis, dir: i8) -> Button;  // wraps; dir is +1 (right/down) or -1
}
pub enum Axis { Horizontal, Vertical }
pub fn next_move(from: Button, to: Button) -> Option<(Axis, i8)>;  // never leaves the grid; horizontal first
// driver.rs
pub enum Signal { Alive, Cursor(Button), Pressed }
pub enum Typed { Button(Button), Reset, Manual }   // Manual: arrows, Enter
pub struct Pulse { pub pad: u32, pub control: u32, pub value: f32 }
impl Driver {
    pub fn signal(&mut self, signal: Signal, now: u64);
    pub fn typed(&mut self, typed: Typed, now: u64);
    pub fn toggle_test(&mut self, now: u64);
    pub fn tick(&mut self, now: u64) -> Option<Pulse>;  // once per frame, after signals and keys
    pub fn ready(&self) -> bool;                        // keypad open and cursor known
    pub fn take_notes(&mut self) -> Vec<Note>;          // Note { text: String, show: bool }
}
```
**Rules**
- Open: an `Alive` came less than 5 ticks **or** less than 200 ms ago. Closing drops the queue and the action in progress, not the
  cursor: a pause resumes without a new cursor signal.
- Queue: at most 12 buttons, more are ignored. `Reset` empties it, then adds `HASH`. An action in progress finishes first.
- Move: send the axis control at `dir * sign` each tick until the cursor changes, at most 100 ms, then nothing. After a
  confirmed move, 2 ticks without a pulse. Expected button: the sign is known, go on. Sign unknown and the opposite neighbour
  (`step(axis, -dir)`): flip it, now known, and route again. Any other button: cancel.
- Unconfirmed after 400 ms: retry once, with the other sign when it isn't known. Then cancel with a shown note.
- Press: only while the cursor is on the target and at least 250 ms after the last `Pressed`. Send ACTION 1.0 for at least 2 ticks
  and 50 ms, then wait for `Pressed`. Never retry a press. Unconfirmed after 900 ms: cancel with a shown note.
- An unexpected `Cursor` or `Pressed`, or `Typed::Manual`, while anything is waiting: cancel.
- Self-test: only when open and idle. For pads 0 and 2, the 8 controls other than QUIT, values 1.0 and -1.0: pulse 100 ms, watch
  500 ms, one note per trial with control, pad, value, and the cursor before and after or `pressed` or `nothing`. Toggling
  again, closing the keypad or typing ends it. Learns nothing for the driver.

- [ ] **Step 1: tests for `grid`**: `from_bone` for 4, 5, 13, 14, 15 and out of range; walking `next_move` between all 144 pairs arrives
  in at most 5 steps and never wraps.
- [ ] **Step 2: run them, see them fail, implement `grid.rs`, see them pass.**
- [ ] **Step 3: tests for `driver`** with a fake keypad that applies pulses after a delay, has selectable signs, wrapping on or
  off, and a pressed list. Assert on the pressed list and the notes:
  7-7-0-0 from `1`; the same with both signs reversed, with and without wrapping; 12 digits typed in one tick keep their order;
  a keypad that ignores input presses nothing and gives one shown note; closing mid-queue then reopening presses nothing;
  a 500 ms gap between ticks keeps the queue; pause and resume keeps the cursor; Manual mid-queue; an unexpected cursor
  mid-move; Reset with digits waiting presses the one in progress at most, then `#`; a press that isn't confirmed isn't sent twice;
  unknown cursor means not `ready` and no pulse; the self-test sends 32 trials, never QUIT, and stops on toggle and on close.
- [ ] **Step 4: run them, see them fail, implement `driver.rs`, see them pass.**
- [ ] **Step 5: commit.**

### Task 2: Watchers and plugin
**Files:** create `src/{ffi,mem,vm,log,watch,plugin}.rs`, `build.ps1`, `README.md`, `licenses/BetterMoneyTransfer.txt`; modify `src/lib.rs`.

**Consumes:** Task 1. **Produces:**
```rust
// watch.rs
pub const NATIVES: [u64; 3];
pub fn classify(id: u64, args: &[u64], stack: &Stack) -> Option<Signal>;  // the spec's table, exactly
pub extern "C" fn watcher(id: u64, args: *const u64, argc: i32, ret: *const u64);
pub fn take() -> Vec<Signal>;       // in the order they came
// plugin.rs
pub fn attach(module: Handle); pub fn detach(module: Handle);
fn typed(vk: u32) -> Option<Typed>; // '0'-'9', VK_NUMPAD0-9, VK_BACK, arrows, VK_RETURN
```
- `watcher` checks the cheap argument conditions before it walks the script stack.
- Fiber: every frame take signals, then keys, then `tick`. While `ready`, call `blockGameKey` for the 21 keys. A pulse goes out through
  `nativeInit`, `nativePush64` ×3 (float as its bits) and `nativeCall`. `scriptWait(0)`, with no lock held.
- The keyboard handler only stores first presses of the keys it uses, and digits and Backspace only while `ready`.
- Setup refuses, with a notification and a log line, another build, no `nativeWatch`, any of the three watches failing, or
  `nativeExists(0x045C4FA1175DA798)` being false.
- Log to `KeypadNumpad.log` beside the plugin: start line, notes, and per digit the time from typing to `Pressed`.

- [ ] **Step 1: tests** for `classify` (each row matching; wrong pc, wrong program, ratio 0, other sound, too few arguments and an
  empty stack don't) and `typed`.
- [ ] **Step 2: run, fail, implement, pass.**
- [ ] **Step 3: README**: what it does, install, keys, F8 self-test and how to read its lines, limits, build.
- [ ] **Step 4: verify**: tests, clippy, fmt, `build.ps1`; `dist\KeypadNumpad.asi` exports only `DllMain` and imports ViceHook.dll.
- [ ] **Step 5: commit.**
