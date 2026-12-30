//! Turns typed buttons into simulated input, one step at a time, each confirmed by the game before the next.
//! Pure logic: the caller passes in what the game did and the time.
//!
//! The keypad takes a press at once, as its queue of presses shows, but animates it for a while and plays the sound
//! late. So the way to the next button starts as soon as the press has left the queue again. Without a view of that
//! queue, or if the keypad turns out to take no input during the animation, each press waits for the sound of the one
//! before.

use std::collections::VecDeque;

use crate::grid::{Axis, Button, next_move};
use crate::queue::PressQueue;

const MOVE_LR: u32 = 0xB291_5FE0;
const MOVE_UD: u32 = 0x597C_337F;
const ACTION: u32 = 0xAABD_B7DE;

/// What the self-test tries: every control the keypad asks for except `INPUT_MINIGAME_QUIT`.
const TEST_CONTROLS: [(u32, &str); 8] = [
    (MOVE_LR, "INPUT_MINIGAME_MOVE_LR"),
    (MOVE_UD, "INPUT_MINIGAME_MOVE_UD"),
    (ACTION, "INPUT_MINIGAME_ACTION"),
    (0xA5FB_9DC0, "unnamed"),
    (0x3909_37FC, "unnamed"),
    (0x914F_6EDD, "unnamed"),
    (0x0A1E_5701, "unnamed"),
    (0x5329_6B75, "unnamed"),
];
const TEST_PADS: [u32; 2] = [0, 2];
const TEST_VALUES: [f32; 2] = [1.0, -1.0];
const TRIALS: usize = TEST_PADS.len() * TEST_CONTROLS.len() * TEST_VALUES.len();

const MAX_QUEUED: usize = 12;
/// A longer gap between two ticks is a pause, not a frame hitch.
const PAUSE_MS: u64 = 1000;
const LONG_FRAME_MS: u64 = 100;

const OPEN: Span = Span(5, 200);
const MOVE_HOLD: Span = Span(0, 100);
/// More frames than input takes to arrive, or after hitches the next step would start with this one still on its way.
const MOVE_WAIT: Span = Span(10, 400);
const PRESS_HOLD: Span = Span(2, 50);
/// Enough frames for the press sound to come after a hitch that took up the time.
const PRESS_WAIT: Span = Span(60, 900);
const PRESS_GAP: Span = Span(0, 250);
const TEST_HOLD: Span = Span(1, 100);
const TEST_WAIT: Span = Span(20, 600);
/// How long the player's own input can still move the cursor.
const MANUAL_WAIT: Span = Span(5, 400);

const NO_INPUT: &str = "the keypad took no input during a press";
const NOT_FOLLOWING: &str = "the game's queue doesn't follow the presses";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Signal {
    /// With the keypad's queue of presses, if it could be read.
    Alive(Option<PressQueue>),
    Cursor(Button),
    Pressed,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Typed {
    Button(Button),
    Reset,
    /// An arrow key, Enter or the like, which the game gets too.
    Manual,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pulse {
    pub pad: u32,
    pub control: u32,
    pub value: f32,
    /// Presses the button under the cursor for the player, so no key of theirs may move it in the same frame.
    pub press: bool,
}

pub struct Note {
    pub text: String,
    /// Whether the player should see it, not only the log.
    pub show: bool,
}

/// Frames and milliseconds. Both have to pass, as a frame hitch only moves the clock.
#[derive(Clone, Copy, Default)]
struct Span(u64, u64);

#[derive(Clone, Copy, Default)]
struct Moment {
    frame: u64,
    ms: u64,
}

impl Moment {
    fn after(self, Span(frames, ms): Span) -> Self {
        Self {
            frame: self.frame + frames,
            ms: self.ms + ms,
        }
    }

    fn reached(self, now: Self) -> bool {
        now.frame >= self.frame && now.ms >= self.ms
    }

    fn max(self, other: Self) -> Self {
        Self {
            frame: self.frame.max(other.frame),
            ms: self.ms.max(other.ms),
        }
    }
}

#[derive(Clone, Copy, Default)]
enum State {
    #[default]
    Idle,
    Move(Move),
    Press(Press),
    Test(Trial),
}

#[derive(Clone, Copy)]
struct Press {
    button: Button,
    typed: u64,
    started: Moment,
    /// As in `Move`: the keypad may not take it.
    overlaps: bool,
    /// The queue has been in view since the start, so it shows whether the press was taken.
    watched: bool,
}

#[derive(Clone, Copy)]
struct Move {
    from: Button,
    axis: Axis,
    dir: i8,
    started: Moment,
    /// An earlier press may still be animated, and the keypad not react for that reason.
    overlaps: bool,
    retried: bool,
}

#[derive(Clone, Copy)]
struct Trial {
    number: usize,
    before: Option<Button>,
    moved: bool,
    pressed: bool,
}

/// Which value moves right or down on an axis: +1, unless `reversed`.
#[derive(Clone, Copy, Default)]
struct Sign {
    reversed: bool,
    known: bool,
}

#[derive(Default)]
pub struct Driver {
    now: Moment,
    last_tick: u64,
    open: bool,
    last_alive: Moment,
    cursor: Option<Button>,
    /// The waiting buttons and when they were typed.
    queue: VecDeque<(Button, u64)>,
    state: State,
    /// Until when the current state sends its pulse, and when it is over.
    hold_until: Moment,
    ends: Moment,
    /// No new action before this: input sent earlier, or the player's own, may still have an effect.
    quiet_until: Moment,
    next_press: Moment,
    /// Each press waits for the sound of the one before, until the keypad opens again.
    slow: bool,
    game_queue: Option<PressQueue>,
    /// How many presses were seen in the game's queue whose sounds are still to come.
    sounds: u32,
    /// Until when the last press can still be animated or make its sound.
    press_over: Moment,
    /// Until when an unexpected signal can be the effect of the player's last key.
    manual_until: Moment,
    next_trial: usize,
    /// Whether the refusal of the current action's input has been noted.
    refused: bool,
    signs: [Sign; 2],
    notes: Vec<Note>,
}

impl Driver {
    pub fn signal(&mut self, signal: Signal, now: u64) {
        self.now.ms = now;
        match signal {
            Signal::Alive(queue) => {
                if !std::mem::replace(&mut self.open, true) {
                    self.slow = false;
                    self.game_queue = None;
                    self.sounds = 0;
                }
                self.last_alive = self.now;
                self.watch(queue);
            }
            Signal::Cursor(button) => {
                if self.cursor.replace(button) != Some(button) {
                    self.moved(button);
                }
            }
            Signal::Pressed => self.sounded(),
        }
    }

    pub fn typed(&mut self, typed: Typed, now: u64) {
        self.now.ms = now;
        if let State::Test(_) = self.state {
            self.cancel("self-test stopped", true);
        }
        let button = match typed {
            Typed::Manual => {
                self.cancel("dropped the waiting digits: the player took over", false);
                self.keep_quiet(MANUAL_WAIT);
                self.manual_until = self.now.after(MANUAL_WAIT);
                return;
            }
            _ if !self.ready() => return,
            Typed::Reset => {
                self.queue.clear();
                Button::HASH
            }
            Typed::Button(button) => button,
        };
        if self.queue.len() < MAX_QUEUED {
            self.queue.push_back((button, now));
        }
    }

    /// Ignored without an open keypad, as the key may be meant for another mod.
    pub fn toggle_test(&mut self, now: u64) {
        self.now.ms = now;
        if let State::Test(_) = self.state {
            self.cancel("self-test stopped", true);
        } else if self.open {
            let sounds_due = self.sounds > 0 && !self.press_over.reached(self.now);
            if self.busy() || !self.quiet_until.reached(self.now) || sounds_due {
                self.note("the self-test needs a keypad that isn't in use", true);
            } else {
                self.start_trial();
            }
        }
    }

    /// Call once per frame, after the frame's signals and keys. Returns the input to simulate for the next frame.
    pub fn tick(&mut self, now: u64) -> Option<Pulse> {
        self.now.ms = now;
        let since = now.saturating_sub(self.last_tick);
        let paused = since >= PAUSE_MS;
        self.last_tick = now;
        // A hitch holds up the game, too, so it doesn't count as time to wait for it.
        let held_up = since.saturating_sub(LONG_FRAME_MS);
        self.ends.ms += held_up;
        self.press_over.ms += held_up;

        if self.open && (paused || self.last_alive.after(OPEN).reached(self.now)) {
            self.open = false;
            if let State::Test(trial) = self.state
                && !paused
            {
                self.finish_trial(trial, true);
            }
            self.cancel("stopped: the keypad closed or the game paused", false);
        }
        let pulse = if self.open { self.advance() } else { None };
        self.now.frame += 1;
        pulse
    }

    /// Whether a keypad is open and its cursor known.
    pub fn ready(&self) -> bool {
        self.open && self.cursor.is_some()
    }

    /// The game didn't take the last pulse.
    pub fn refused(&mut self) {
        if !std::mem::replace(&mut self.refused, true) {
            self.note("the game refused the simulated input", false);
        }
    }

    pub fn take_notes(&mut self) -> Vec<Note> {
        std::mem::take(&mut self.notes)
    }

    fn advance(&mut self) -> Option<Pulse> {
        if self.ends.reached(self.now) {
            self.time_out();
        }
        if let State::Idle = self.state {
            self.start_next();
        }
        if self.hold_until.reached(self.now) {
            return None;
        }
        let (pad, control, value) = match self.state {
            State::Idle => return None,
            State::Move(Move { axis, dir, .. }) => {
                let control = match axis {
                    Axis::Horizontal => MOVE_LR,
                    Axis::Vertical => MOVE_UD,
                };
                let reversed = self.signs[axis as usize].reversed;
                (0, control, f32::from(if reversed { -dir } else { dir }))
            }
            State::Press(_) => (0, ACTION, 1.0),
            State::Test(trial) => {
                let (pad, (control, _), value) = trial.input();
                (pad, control, value)
            }
        };
        Some(Pulse {
            pad,
            control,
            value,
            press: matches!(self.state, State::Press(_)),
        })
    }

    fn start_next(&mut self) {
        if self.sounds > 0 && self.needs_sound() {
            // One that still waits may get its turn yet, which only matters to other digits.
            if self.press_over.reached(self.now) && (self.busy() || self.waiting() == 0) {
                self.unconfirmed();
            }
            return;
        }
        let (Some(cursor), Some(&(button, typed))) = (self.cursor, self.queue.front()) else {
            return;
        };
        if !self.quiet_until.reached(self.now) {
            return;
        }
        let fast = self.fast();
        let overlaps = !self.press_over.reached(self.now);
        if fast && self.waiting() > 0 {
            // All sounds came, so nothing can be waiting any more.
            if !overlaps {
                self.slow_down(NOT_FOLLOWING);
            }
            return;
        }
        if let Some((axis, dir)) = next_move(cursor, button) {
            let step = Move {
                from: cursor,
                axis,
                dir,
                started: self.now,
                overlaps: overlaps && self.game_queue.is_some(),
                retried: false,
            };
            self.start(State::Move(step), MOVE_HOLD, MOVE_WAIT);
        } else if fast || self.next_press.reached(self.now) {
            self.queue.pop_front();
            let press = Press {
                button,
                typed,
                started: self.now,
                overlaps: overlaps && fast,
                watched: fast,
            };
            // Even an overlapping press gets the time for its sound, as the queue may stop showing presses.
            self.start(State::Press(press), PRESS_HOLD, PRESS_WAIT);
        }
    }

    /// Whether nothing may be sent before the sound of the last press.
    ///
    /// While that waits in the game's queue the cursor stays, as the game may look at it only when the press has its
    /// turn. And with the tail at 0 only the sound tells a press that was entered from one that was thrown away: the
    /// game clears the queue after a wrong code, but every fourth press or so leaves it like that, too.
    fn needs_sound(&self) -> bool {
        self.game_queue.is_none_or(|q| q.size > 0 || q.tail == 0)
    }

    /// How many presses wait in the game's queue.
    fn waiting(&self) -> u32 {
        self.game_queue.map_or(0, |q| q.size)
    }

    fn unconfirmed(&mut self) {
        // No other sound will come.
        self.sounds = self.waiting();
        const WHY: &str = "the keypad didn't confirm a press";
        if self.busy() {
            self.cancel(WHY, true);
        } else {
            self.note(WHY, true);
        }
    }

    fn start(&mut self, state: State, hold: Span, wait: Span) {
        self.state = state;
        self.hold_until = self.now.after(hold);
        self.ends = self.now.after(wait);
        self.refused = false;
    }

    fn start_trial(&mut self) {
        let trial = Trial {
            number: self.next_trial,
            before: self.cursor,
            moved: false,
            pressed: false,
        };
        self.start(State::Test(trial), TEST_HOLD, TEST_WAIT);
    }

    /// The current state's time is over without the signal it waited for.
    fn time_out(&mut self) {
        match self.state {
            State::Idle => {}
            State::Move(Move { overlaps: true, .. }) => {
                self.state = State::Idle;
                self.slow_down(NO_INPUT);
            }
            State::Move(step) => {
                let sign = &mut self.signs[step.axis as usize];
                if step.retried {
                    sign.known = false;
                    self.cancel("the keypad doesn't react", true);
                    return;
                }
                sign.reversed ^= !sign.known;
                let retry = Move {
                    retried: true,
                    ..step
                };
                self.start(State::Move(retry), MOVE_HOLD, MOVE_WAIT);
            }
            // The queue shows that it wasn't taken.
            State::Press(press) if press.overlaps && press.watched => {
                self.state = State::Idle;
                // A "#" is only there after Backspace, which is meant to drop this button too.
                if self.queue.iter().all(|&(b, _)| b != Button::HASH) {
                    self.queue.push_front((press.button, press.typed));
                }
                self.slow_down(NO_INPUT);
            }
            State::Press(_) => self.unconfirmed(),
            State::Test(trial) => {
                // Without a fresh sign of life the keypad may be closing, which is this trial's result.
                if self.now.frame <= self.last_alive.frame + 1 {
                    self.finish_trial(trial, false);
                }
            }
        }
    }

    fn finish_trial(&mut self, trial: Trial, closed: bool) {
        self.note(trial.result(self.cursor, closed), false);
        self.next_trial = (trial.number + 1) % TRIALS;
        if self.next_trial == 0 {
            self.state = State::Idle;
            self.note("self-test finished, see KeypadNumpad.log", true);
        } else if closed {
            self.cancel(
                "self-test interrupted, open the keypad and press F8 to go on",
                true,
            );
        } else {
            self.start_trial();
        }
    }

    fn moved(&mut self, to: Button) {
        match &mut self.state {
            State::Test(trial) => trial.moved = true,
            &mut State::Move(step) => {
                let sign = &mut self.signs[step.axis as usize];
                if to == step.from.step(step.axis, step.dir) {
                    sign.known = true;
                } else if !sign.known && to == step.from.step(step.axis, -step.dir) {
                    sign.reversed = !sign.reversed;
                    sign.known = true;
                } else {
                    // Maybe the sign was learned from a move of the player's.
                    sign.known = false;
                    return self.surprise();
                }
                self.state = State::Idle;
                self.run_out(step.started);
            }
            State::Idle | State::Press(_) => self.surprise(),
        }
    }

    fn surprise(&mut self) {
        if self.manual_until.reached(self.now) {
            self.cancel("dropped the waiting digits: unexpected cursor", false);
        }
        self.keep_quiet(MANUAL_WAIT);
    }

    /// Pulses sent until now take as long to arrive as the first one did.
    fn run_out(&mut self, started: Moment) {
        let frames = self.now.frame - started.frame;
        self.keep_quiet(Span(frames.max(2), self.now.ms - started.ms));
    }

    fn watch(&mut self, queue: Option<PressQueue>) {
        let earlier = std::mem::replace(&mut self.game_queue, queue);
        if self.slow {
            return;
        }
        if let (Some(earlier), Some(queue)) = (earlier, queue) {
            for _ in 0..queue.pressed_since(earlier) {
                self.taken();
            }
        } else if let State::Press(press) = &mut self.state {
            press.watched = false;
        }
    }

    /// A press went into the game's queue.
    fn taken(&mut self) {
        self.sounds += 1;
        self.press_over = self.now.after(PRESS_WAIT);
        if let State::Press(press) = self.state {
            self.run_out(press.started);
        }
        self.pressed();
    }

    fn sounded(&mut self) {
        self.next_press = self.now.after(PRESS_GAP);
        if self.sounds > 0 {
            self.sounds -= 1;
            return;
        }
        self.press_over = self.now.after(PRESS_WAIT);
        if let State::Press(Press { watched: true, .. }) = self.state {
            self.slow_down(NOT_FOLLOWING);
        }
        self.pressed();
    }

    fn pressed(&mut self) {
        match &mut self.state {
            State::Test(trial) => trial.pressed = true,
            &mut State::Press(Press { typed, .. }) => {
                self.state = State::Idle;
                let ms = self.now.ms - typed;
                // Not which button: together the lines would give away the code.
                self.note(format!("pressed {ms} ms after typing"), false);
            }
            _ if !self.manual_until.reached(self.now) => {}
            _ => self.cancel("dropped the waiting digits: unexpected press", false),
        }
    }

    fn fast(&self) -> bool {
        !self.slow && self.game_queue.is_some()
    }

    fn slow_down(&mut self, why: &str) {
        if !std::mem::replace(&mut self.slow, true) {
            self.note(format!("{why}, going on slowly"), false);
        }
    }

    fn busy(&self) -> bool {
        !matches!(self.state, State::Idle) || !self.queue.is_empty()
    }

    /// Drops everything that is waiting or under way, and says so if there was anything.
    fn cancel(&mut self, why: &str, show: bool) {
        if !self.busy() {
            return;
        }
        if !matches!(self.state, State::Idle) {
            self.quiet_until = self.quiet_until.max(self.ends);
        }
        self.state = State::Idle;
        self.queue.clear();
        self.note(why, show);
    }

    fn keep_quiet(&mut self, span: Span) {
        self.quiet_until = self.quiet_until.max(self.now.after(span));
    }

    fn note(&mut self, text: impl Into<String>, show: bool) {
        let text = text.into();
        self.notes.push(Note { text, show });
    }
}

impl Trial {
    fn input(self) -> (u32, (u32, &'static str), f32) {
        let values = TEST_VALUES.len();
        let controls = TEST_CONTROLS.len();
        (
            TEST_PADS[self.number / values / controls],
            TEST_CONTROLS[self.number / values % controls],
            TEST_VALUES[self.number % values],
        )
    }

    fn result(self, after: Option<Button>, closed: bool) -> String {
        let (pad, (control, name), value) = self.input();
        let label = |b: Option<Button>| b.map_or("?".into(), |b| b.to_string());
        let mut seen = Vec::new();
        if self.moved {
            seen.push(format!("{} -> {}", label(self.before), label(after)));
        }
        if self.pressed {
            seen.push("pressed".into());
        }
        if closed {
            seen.push("keypad closed".into());
        }
        if seen.is_empty() {
            seen.push("nothing".into());
        }
        format!(
            "self-test {}/{TRIALS}: pad {pad}, 0x{control:08X} {name}, {value:+}: {}",
            self.number + 1,
            seen.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{queue, watch};

    const FRAME: u64 = 16;
    const SOUND_AFTER: u64 = 200;
    /// Longer than in the recordings, to be on the safe side.
    const ANIMATION: u64 = 400;
    const CLEAR_AFTER: u64 = 700;

    /// What can be read of the keypad's queue.
    #[derive(Clone, Copy, Debug)]
    enum View {
        Missing,
        Live,
        Frozen(PressQueue),
    }

    /// What isn't known about the game, or may change.
    #[derive(Clone, Copy, Debug)]
    struct Kind {
        view: View,
        /// Whether it takes moves and presses while a press is animated.
        moves: bool,
        presses: bool,
        /// Whether a press enters the button under the cursor when its turn comes, not the one it was made on.
        late_cursor: bool,
    }

    const FAST: Kind = Kind {
        view: View::Live,
        moves: true,
        presses: true,
        late_cursor: false,
    };
    const LATE_CURSOR: Kind = Kind {
        late_cursor: true,
        ..FAST
    };
    const UNREADABLE: Kind = Kind {
        view: View::Missing,
        moves: true,
        presses: false,
        late_cursor: false,
    };
    const LIVE: [Kind; 6] = [
        FAST,
        LATE_CURSOR,
        Kind {
            moves: false,
            ..LATE_CURSOR
        },
        Kind {
            presses: false,
            ..FAST
        },
        Kind {
            moves: false,
            ..FAST
        },
        Kind {
            moves: false,
            presses: false,
            ..FAST
        },
    ];
    const KINDS: [Kind; 9] = [
        UNREADABLE,
        LIVE[0],
        LIVE[1],
        LIVE[2],
        LIVE[3],
        LIVE[4],
        LIVE[5],
        Kind {
            view: View::Frozen(EMPTY),
            ..FAST
        },
        Kind {
            view: View::Frozen(EMPTY),
            ..UNREADABLE
        },
    ];
    const EMPTY: PressQueue = PressQueue {
        head: 0,
        tail: 0,
        size: 0,
        version: 0,
    };

    /// The game's side: a keypad that takes input when it changes and answers with signals.
    struct Keypad {
        kind: Kind,
        cursor: Button,
        /// Whether a positive value moves right and down.
        positive: [bool; 2],
        wraps: bool,
        /// Moves again every so many frames while the input is held.
        repeat: Option<u64>,
        deaf: bool,
        silent: bool,
        held: Option<(u32, bool)>,
        held_for: u64,
        queue: queue::tests::Fake,
        animation: u64,
        /// When the next press can be animated.
        free_at: u64,
        sound_at: VecDeque<u64>,
        /// Which sound doesn't come, and how many were due.
        missing: Option<u32>,
        sounds: u32,
        /// The length of a code, each of which is wrong, the digits of the current one, and when that is cleared.
        code: Option<u32>,
        /// Whether "#" clears the queue, too, not only the digits.
        hash_clears: bool,
        digits: u32,
        clear_at: Option<u64>,
        /// The buttons whose presses were taken and not cleared before their turn.
        pressed: String,
    }

    impl Keypad {
        fn frame(&mut self, input: Option<Pulse>, now: u64) -> Vec<Signal> {
            let mut signals = Vec::new();
            let input = input
                .filter(|p| p.pad == 0 && !self.deaf)
                .map(|p| (p.control, p.value > 0.0));
            self.held_for = if input == self.held {
                self.held_for + 1
            } else {
                0
            };
            self.held = input;
            let first = self.held_for == 0;
            let moves = (first || self.repeat.is_some_and(|n| self.held_for.is_multiple_of(n)))
                && (self.kind.moves || now >= self.free_at);

            match input {
                Some((MOVE_LR, value)) if moves => {
                    signals.extend(self.shift(Axis::Horizontal, value == self.positive[0]));
                }
                Some((MOVE_UD, value)) if moves => {
                    signals.extend(self.shift(Axis::Vertical, value == self.positive[1]));
                }
                Some((ACTION, true)) if first => self.press(now),
                _ => {}
            }
            self.handle(now);
            if self.sound_at.front().is_some_and(|&at| now >= at) {
                self.sound_at.pop_front();
                signals.push(Signal::Pressed);
            }
            signals
        }

        fn press(&mut self, now: u64) {
            if self.kind.presses || now >= self.free_at {
                self.pressed += &self.cursor.to_string();
                self.queue.enqueue();
            }
        }

        fn handle(&mut self, now: u64) {
            if self.clear_at.is_some_and(|at| now >= at) {
                self.clear();
            }
            if self.queue.now.size > 0 && now >= self.free_at && self.clear_at.is_none() {
                if self.kind.late_cursor {
                    let turn = self.pressed.len() - self.queue.now.size as usize;
                    let button = self.cursor.to_string();
                    self.pressed.replace_range(turn..=turn, &button);
                }
                self.queue.dequeue();
                self.free_at = now + self.animation;
                let silent = self.silent || self.missing == Some(self.sounds);
                self.sound_at.extend((!silent).then_some(now + SOUND_AFTER));
                self.sounds += 1;
                self.digits += 1;
                let turn = self.pressed.len() - self.queue.now.size as usize;
                if self.pressed[..turn].ends_with('#') {
                    self.digits = 0;
                    if self.hash_clears {
                        self.clear();
                    }
                }
                if self.code == Some(self.digits) {
                    self.clear_at = Some(now + CLEAR_AFTER);
                }
            }
        }

        fn clear(&mut self) {
            let kept = self.pressed.len() - self.queue.now.size as usize;
            self.pressed.truncate(kept);
            self.queue.clear();
            self.clear_at = None;
            self.digits = 0;
        }

        fn alive(&self) -> Signal {
            Signal::Alive(match self.kind.view {
                View::Missing => None,
                View::Live => Some(self.queue.now),
                View::Frozen(queue) => Some(queue),
            })
        }

        fn shift(&mut self, axis: Axis, forward: bool) -> Option<Signal> {
            let dir = if forward { 1 } else { -1 };
            let to = self.cursor.step(axis, dir);
            if !self.wraps && next_move(self.cursor, to) != Some((axis, dir)) {
                return None;
            }
            self.cursor = to;
            Some(Signal::Cursor(to))
        }
    }

    struct Rig {
        driver: Driver,
        keypad: Keypad,
        open: bool,
        /// The tick runs before the watchers: the frame's signals wait for the next one.
        late: bool,
        /// The sign of life comes before the keypad's other calls of a frame, so it doesn't show their effects.
        alive_first: bool,
        inbox: Vec<Signal>,
        now: u64,
        /// The time of a frame.
        step: u64,
        /// Pulses on their way to the keypad, one place a frame.
        pipe: VecDeque<Option<Pulse>>,
        /// The player's own move: frames until the keypad gets it. As in ViceHook, a key that was kept from the game
        /// counts as pressed once it no longer is.
        arrow: Option<(u32, Axis, bool)>,
        blocked: bool,
        sent: Vec<Pulse>,
        notes: Vec<Note>,
    }

    impl Rig {
        /// An open keypad with the cursor on 1. A pulse takes effect `delay` frames after its tick.
        fn new(delay: usize) -> Self {
            Self::of(UNREADABLE, delay)
        }

        fn of(kind: Kind, delay: usize) -> Self {
            let mut rig = Self::unopened(delay);
            rig.keypad.kind = kind;
            // The cursor comes before the first sign of life.
            rig.driver.signal(Signal::Cursor(rig.keypad.cursor), 0);
            rig.run(2 * FRAME);
            rig.open = true;
            rig.run(500);
            assert!(rig.driver.ready());
            rig
        }

        fn unopened(delay: usize) -> Self {
            Self {
                driver: Driver::default(),
                keypad: Keypad {
                    kind: UNREADABLE,
                    cursor: button('1'),
                    positive: [true; 2],
                    wraps: true,
                    repeat: None,
                    deaf: false,
                    silent: false,
                    held: None,
                    held_for: 0,
                    queue: queue::tests::Fake::default(),
                    animation: ANIMATION,
                    free_at: 0,
                    sound_at: VecDeque::new(),
                    missing: None,
                    sounds: 0,
                    code: None,
                    hash_clears: false,
                    digits: 0,
                    clear_at: None,
                    pressed: String::new(),
                },
                open: false,
                late: false,
                alive_first: delay.is_multiple_of(2),
                inbox: Vec::new(),
                now: 0,
                step: FRAME,
                pipe: vec![None; delay - 1].into(),
                arrow: None,
                blocked: false,
                sent: Vec::new(),
                notes: Vec::new(),
            }
        }

        fn frame(&mut self, ms: u64) {
            self.now += ms;
            let input = self.pipe.pop_front().flatten();
            if self.open {
                let before = self.keypad.alive();
                if self.alive_first {
                    watch::push(&mut self.inbox, before);
                }
                match &mut self.arrow {
                    Some((0, ..)) if self.blocked => {}
                    Some((0, axis, forward)) => {
                        self.inbox.extend(self.keypad.shift(*axis, *forward));
                        self.arrow = None;
                    }
                    Some((frames, ..)) => *frames -= 1,
                    None => {}
                }
                self.inbox.extend(self.keypad.frame(input, self.now));
                if !self.alive_first {
                    watch::push(&mut self.inbox, self.keypad.alive());
                }
            }
            if !self.late {
                for signal in self.inbox.drain(..) {
                    self.driver.signal(signal, self.now);
                }
            }
            let pulse = self.driver.tick(self.now);
            self.blocked = pulse.is_some_and(|p| p.press);
            self.sent.extend(pulse);
            self.pipe.push_back(pulse);
            self.notes.extend(self.driver.take_notes());
        }

        fn run(&mut self, ms: u64) {
            for _ in 0..ms / self.step {
                self.frame(self.step);
            }
        }

        fn keys(&mut self, digits: &str) {
            for digit in digits.chars() {
                self.driver.typed(Typed::Button(button(digit)), self.now);
            }
        }

        /// The self-test's lines since the last call.
        fn results(&mut self) -> Vec<String> {
            let notes = std::mem::take(&mut self.notes).into_iter();
            notes
                .map(|n| n.text)
                .filter(|text| text.contains("/32"))
                .collect()
        }

        fn shown(&self) -> usize {
            self.notes.iter().filter(|n| n.show).count()
        }
    }

    fn button(digit: char) -> Button {
        Button::digit(digit.to_digit(10).unwrap() as u8).unwrap()
    }

    /// Moments to interfere at, up to about when 7700 has been entered.
    fn moments() -> impl Iterator<Item = u64> {
        (0..180).map(|n| n * FRAME)
    }

    fn kinds_at_moments() -> impl Iterator<Item = (Kind, u64)> {
        KINDS
            .into_iter()
            .flat_map(|k| moments().map(move |m| (k, m)))
    }

    /// Every kind and moment with the frames until an arrow key acts and the frames until a pulse does. A pulse that
    /// takes longer than the key can't be protected.
    fn arrows() -> impl Iterator<Item = (Kind, u64, u32, usize)> {
        kinds_at_moments()
            .flat_map(|(k, m)| [(0, 1), (1, 1), (2, 1), (2, 2)].map(|(a, d)| (k, m, a, d)))
    }

    /// Every combination of kinds, signs, edges and delays, the longest beyond the time a move is held.
    fn keypads() -> impl Iterator<Item = Rig> {
        let all = KINDS
            .into_iter()
            .flat_map(|k| (0..8 * 8).map(move |i| (k, i)));
        all.map(|(kind, i)| {
            let mut rig = Rig::of(kind, 1 + i / 8);
            rig.keypad.positive = [i & 1 == 0, i & 2 == 0];
            rig.keypad.wraps = i & 4 == 0;
            rig
        })
    }

    #[test]
    fn enters_a_code_whatever_the_signs_edges_and_delay() {
        for mut rig in keypads() {
            rig.keys("7700");
            rig.run(8000);
            assert_eq!(rig.keypad.pressed, "7700", "{:?}", rig.keypad.kind);
            assert_eq!(rig.shown(), 0);
            if let View::Missing = rig.keypad.kind.view {
                assert!(rig.notes.iter().all(|n| n.text.contains("pressed ")));
            }
        }
    }

    /// How long the keypad takes for twelve digits.
    fn time_for_twelve(kind: Kind) -> u64 {
        let mut rig = Rig::of(kind, 2);
        rig.keypad.animation = 300;
        let start = rig.now;
        rig.keys("918273645055");
        while rig.keypad.pressed.len() < 12 {
            rig.frame(FRAME);
            assert!(rig.now < start + 20_000, "{kind:?}");
        }
        assert_eq!(rig.keypad.pressed, "918273645055");
        rig.now - start
    }

    #[test]
    fn a_keypad_that_queues_presses_is_as_fast_as_its_animation() {
        let (fast, slow) = (time_for_twelve(FAST), time_for_twelve(UNREADABLE));
        assert!(fast * 3 < slow * 2, "{fast} ms, {slow} ms");
        assert!(fast < 12 * 350, "{fast} ms");
    }

    #[test]
    fn at_most_one_press_waits_in_the_game() {
        let mut rig = Rig::of(FAST, 1);
        rig.keys("111111");
        for _ in 0..300 {
            rig.frame(FRAME);
            assert!(rig.keypad.queue.now.size <= 1);
        }
        assert_eq!(rig.keypad.pressed, "111111");
    }

    /// The driver goes on slowly only where it has to, and says so once.
    #[test]
    fn notes_a_keypad_that_needs_the_slow_way() {
        for (i, kind) in KINDS.into_iter().enumerate() {
            let mut rig = Rig::of(kind, 1);
            rig.keys("7700");
            rig.run(8000);
            assert_eq!(rig.keypad.pressed, "7700");
            let slowly = rig.notes.iter().filter(|n| n.text.contains("slowly"));
            assert_eq!(slowly.count(), usize::from(i > 2), "{kind:?}");
        }
    }

    #[test]
    fn a_keypad_that_opens_again_gets_a_new_chance() {
        let mut rig = Rig::of(LIVE[3], 1);
        rig.keys("11");
        rig.run(3000);
        rig.open = false;
        rig.run(1000);
        rig.keypad.kind = FAST;
        rig.open = true;
        rig.run(FRAME);
        rig.notes.clear();
        rig.keys("111");
        rig.run(700);
        assert_eq!(rig.keypad.pressed, "11111", "the slow way takes longer");
    }

    /// The last digit of a right code opens the door.
    #[test]
    fn a_keypad_that_closes_before_the_sound_leaves_no_message() {
        let mut rig = Rig::of(FAST, 1);
        rig.keys("1");
        rig.run(100);
        assert_eq!(rig.keypad.pressed, "1");
        rig.open = false;
        rig.run(2000);
        rig.keypad.queue = queue::tests::Fake::default();
        rig.keypad.sound_at.clear();
        rig.open = true;
        rig.run(2000);
        assert_eq!(rig.shown(), 0);
    }

    #[test]
    fn presses_before_the_keypad_opened_do_not_count() {
        let mut rig = Rig::of(FAST, 1);
        rig.open = false;
        rig.run(1000);
        rig.keypad.press(rig.now);
        rig.keypad.handle(rig.now);
        rig.keypad.sound_at.clear();
        rig.open = true;
        rig.run(300);
        rig.driver.toggle_test(rig.now);
        rig.run(100);
        assert!(!rig.sent.is_empty(), "still waits for a sound");
    }

    /// What was typed was entered, or as much of it as the player was told about, and nothing else.
    fn check(rig: &Rig, typed: &str, case: &str) {
        let pressed = &rig.keypad.pressed;
        let mut rest = typed.chars();
        let clean = pressed.chars().all(|p| rest.any(|t| t == p));
        let told = pressed == typed || rig.shown() > 0;
        assert!(clean && told, "typed {typed}, entered {pressed}, {case}");
    }

    #[test]
    fn the_player_sees_when_a_waiting_press_is_cleared() {
        let codes = [(4, "11111111"), (5, "9856366499"), (6, "159184711111")];
        for (kind, (length, code)) in LIVE.into_iter().flat_map(|k| codes.map(|c| (k, c))) {
            // All at once and at the pace of a human.
            for pace in [0, 250, 300, 350, 400, 450] {
                let mut rig = Rig::of(kind, 1);
                rig.keypad.code = Some(length);
                for digit in code.chars() {
                    rig.keys(&digit.to_string());
                    rig.run(pace);
                }
                rig.run(6000);
                check(&rig, code, &format!("{kind:?}, {pace} ms"));

                // It goes on after that.
                rig.keypad.code = None;
                rig.keypad.pressed.clear();
                rig.keys("2580");
                rig.run(6000);
                assert_eq!(rig.keypad.pressed, "2580", "{kind:?}, {pace} ms");
            }
        }
    }

    /// The last digit is the one that waits, so there is nothing else to drop.
    #[test]
    fn the_player_sees_when_the_last_press_is_cleared() {
        for before in ["", "1", "11", "111"] {
            let mut rig = Rig::of(FAST, 1);
            rig.keys(before);
            rig.run(3000);
            rig.keypad.digits = 0;
            rig.keypad.code = Some(4);
            rig.keys("11111");
            rig.run(5000);
            assert_eq!(rig.keypad.pressed, before.to_string() + "1111");
            assert_eq!(rig.shown(), 1, "{before}");
        }
    }

    #[test]
    fn a_clear_after_a_reset_is_noticed_as_well() {
        for (kind, clears) in LIVE.into_iter().flat_map(|k| [(k, false), (k, true)]) {
            for before in ["0", "02", "021", "0213"] {
                let mut rig = Rig::of(kind, 1);
                rig.keypad.hash_clears = clears;
                rig.keys(before);
                rig.run(4000);
                rig.driver.typed(Typed::Reset, rig.now);
                rig.run(1000);
                rig.keypad.code = Some(4);
                rig.keys("68765681");
                rig.run(8000);
                let typed = format!("{before}#68765681");
                check(&rig, &typed, &format!("{kind:?}, {clears}"));
            }
        }
    }

    #[test]
    fn a_reset_that_clears_the_queue_loses_nothing() {
        for (kind, moment) in LIVE
            .into_iter()
            .flat_map(|k| moments().map(move |m| (k, m)))
        {
            let mut rig = Rig::of(kind, 1);
            rig.keypad.hash_clears = true;
            rig.keys("770");
            rig.run(moment);
            rig.driver.typed(Typed::Reset, rig.now);
            rig.keys("1593");
            rig.run(9000);
            let case = format!("{} {kind:?}, {moment} ms", rig.keypad.pressed);
            assert!(rig.keypad.pressed.ends_with("#1593"), "{case}");
            assert_eq!(rig.shown(), 0, "{case}");
        }
    }

    /// The step's input is still under way when its time is over.
    #[test]
    fn a_hitch_does_not_send_a_step_twice() {
        for (kind, moment) in LIVE
            .into_iter()
            .flat_map(|k| moments().map(move |m| (k, m)))
        {
            for delay in 5..8 {
                // One hitch, or a stretch of slow frames.
                for (hitches, ms) in [(1, 500), (6, 110)] {
                    let mut rig = Rig::of(kind, delay);
                    rig.keys("158");
                    rig.run(moment);
                    for _ in 0..hitches {
                        rig.frame(ms);
                    }
                    rig.run(8000);
                    let case = format!("{kind:?}, {moment} ms, {delay}, {hitches}");
                    check(&rig, "158", &case);
                }
            }
        }
    }

    /// At a high frame rate a hitch takes the sound past the time in which it is expected.
    #[test]
    fn a_very_late_sound_does_not_confirm_a_later_press() {
        for (kind, frames) in LIVE.into_iter().flat_map(|k| (0..300).map(move |f| (k, f))) {
            for hitch in [300, 500, 800] {
                let mut rig = Rig::of(kind, 1);
                rig.step = 7;
                rig.keys("586606");
                rig.run(frames * 7);
                rig.late = true;
                rig.frame(hitch);
                rig.late = false;
                rig.run(8000);
                let case = format!("{kind:?}, {hitch} ms after {frames}");
                check(&rig, "586606", &case);
            }
        }
    }

    #[test]
    fn a_missing_sound_and_a_lost_view_never_double_a_digit() {
        for (missing, moment) in (0..4).flat_map(|n| moments().map(move |m| (n, m))) {
            for kind in LIVE {
                let mut rig = Rig::of(kind, 1);
                rig.keypad.missing = Some(missing);
                rig.keys("1199");
                rig.run(moment);
                rig.keypad.kind.view = View::Missing;
                rig.run(6000);
                check(&rig, "1199", &format!("{kind:?}, {missing}, {moment} ms"));
            }
        }
    }

    /// The hitch holds up the game, so that the sound of a press that waited comes later.
    #[test]
    fn a_hitch_and_a_frozen_view_do_not_double_a_digit() {
        for (frames, freeze) in (1..100).flat_map(|h| (4..20).map(move |f| (h, f))) {
            let mut rig = Rig::of(FAST, 1);
            rig.step = 7;
            rig.keypad.animation = 600;
            rig.keys("44");
            rig.run(freeze * 7);
            rig.keypad.kind.view = View::Frozen(rig.keypad.queue.now);
            rig.run(frames * 7);
            rig.frame(800);
            rig.run(6000);
            check(&rig, "44", &format!("{frames}, {freeze}"));
        }
    }

    /// Many combinations of all that can happen, but for input of the player's own.
    #[test]
    fn a_random_session_enters_what_was_typed_or_tells_the_player() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut random = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) % n
        };
        for session in 0..1500 {
            let kind = KINDS[random(KINDS.len() as u64) as usize];
            let mut rig = Rig::of(kind, 1 + random(6) as usize);
            rig.step = [7, 16, 33][random(3) as usize];
            rig.alive_first = random(2) == 0;
            rig.keypad.animation = [300, 400, 600][random(3) as usize];
            rig.keypad.positive = [random(4) > 0, random(4) > 0];
            rig.keypad.wraps = random(2) == 0;
            rig.keypad.code = [None, Some(3 + random(5) as u32)][random(2) as usize];
            rig.keypad.hash_clears = random(2) == 0;
            // A frozen view and a missing sound together can't be told from a press that wasn't taken.
            let freezes = random(2) == 0;
            if !freezes && random(3) == 0 {
                rig.keypad.missing = Some(random(6) as u32);
            }
            let pace = [0, 100, 400][random(3) as usize];
            let mut typed = String::new();
            let mut last = 1;
            for _ in 0..2 + random(8) {
                last = if random(3) == 0 { last } else { random(10) };
                typed += &last.to_string();
                rig.keys(&last.to_string());
                let until = rig.now + random(pace + 1);
                while rig.now < until {
                    rig.frame(rig.step);
                }
            }
            let view = kind.view;
            for _ in 0..25_000 / rig.step {
                if random(100) == 0 {
                    rig.keypad.kind.view = match random(3) {
                        0 if freezes => View::Frozen(rig.keypad.queue.now),
                        1 => View::Missing,
                        _ => view,
                    };
                }
                let hitch = random(60) == 0;
                rig.late = hitch && random(2) == 0;
                rig.frame(if hitch { 100 + random(800) } else { rig.step });
            }
            check(&rig, &typed, &format!("session {session}, {kind:?}"));
        }
    }

    #[test]
    fn a_cleared_press_does_not_double_a_later_one() {
        for moment in moments() {
            let mut rig = Rig::of(FAST, 1);
            rig.keypad.code = Some(5);
            rig.keys("222222");
            while rig.keypad.pressed.len() < 6 {
                rig.frame(FRAME);
            }
            while rig.keypad.pressed.len() == 6 {
                rig.frame(FRAME);
            }
            rig.run(2 * FRAME);
            rig.keypad.code = None;
            rig.keypad.pressed.clear();
            rig.notes.clear();
            rig.keys("1199");
            rig.run(moment);
            rig.keypad.kind.view = View::Missing;
            rig.run(6000);
            check(&rig, "1199", &format!("{moment} ms"));
        }
    }

    /// The view of the queue changes at any moment, for good or for some frames.
    #[test]
    fn losing_sight_of_the_queue_doubles_nothing_and_loses_nothing_silently() {
        let cases = LIVE
            .into_iter()
            .flat_map(|k| moments().map(move |m| (k, m)));
        for (kind, moment) in cases {
            for (delay, frames) in [(1, 1), (2, 5), (3, 30), (1, 1000), (2, 1000), (8, 1000)] {
                for freeze in [false, true] {
                    let mut rig = Rig::of(kind, delay);
                    rig.keys("7700");
                    rig.run(moment);
                    rig.keypad.kind.view = if freeze {
                        View::Frozen(rig.keypad.queue.now)
                    } else {
                        View::Missing
                    };
                    rig.run(frames * FRAME);
                    rig.keypad.kind.view = View::Live;
                    rig.run(9000);
                    let case = format!("{kind:?}, {moment} ms, {delay}, {frames}, {freeze}");
                    check(&rig, "7700", &case);
                    if kind.moves && kind.presses {
                        assert_eq!(rig.shown(), 0, "{case}");
                        let slowly = rig.notes.iter().any(|n| n.text.contains("slowly"));
                        assert!(!slowly || freeze, "{case}");
                    }
                }
            }
        }
    }

    /// The second press starts when the first is about over.
    #[test]
    fn losing_sight_of_a_later_press_does_not_double_it() {
        for (wait, moment) in (50..62).flat_map(|w| (0..16).map(move |m| (w, m))) {
            for freeze in [false, true] {
                let mut rig = Rig::of(FAST, 1);
                rig.keys("1");
                rig.run(wait * FRAME);
                rig.keys("1");
                let before = rig.keypad.queue.now;
                rig.run(moment * FRAME);
                rig.keypad.kind.view = if freeze {
                    View::Frozen(before)
                } else {
                    View::Missing
                };
                rig.run(4000);
                let case = format!("{wait}, {moment}, {freeze}");
                assert_eq!(rig.keypad.pressed, "11", "{case}");
            }
        }
    }

    /// Without the sound nothing tells whether the press was taken.
    #[test]
    fn losing_sight_of_the_queue_of_a_silent_keypad_never_doubles_a_digit() {
        for (moment, delay) in moments().flat_map(|m| [(m, 1), (m, 2), (m, 3)]) {
            let mut rig = Rig::of(FAST, delay);
            rig.keypad.silent = true;
            rig.keys("1230");
            rig.run(moment);
            rig.keypad.kind.view = View::Missing;
            rig.run(5000);
            let pressed = &rig.keypad.pressed;
            assert!("1230".starts_with(pressed.as_str()), "{pressed}");
        }
    }

    #[test]
    fn a_queue_that_is_never_emptied_ends_in_a_message() {
        // The next digit is under the cursor or needs a move.
        for code in ["111", "159"] {
            let mut rig = Rig::of(LATE_CURSOR, 1);
            rig.keypad.free_at = u64::MAX;
            rig.keys(code);
            rig.run(5000);
            assert_eq!(rig.keypad.pressed, "1");
            assert_eq!(rig.keypad.cursor, button('1'), "{code}");
            assert_eq!(rig.shown(), 1, "{code}");
            // It still waits, so another digit fares no better.
            rig.keys("5");
            rig.run(5000);
            assert_eq!(rig.keypad.pressed, "1");
            assert_eq!(rig.keypad.cursor, button('1'), "{code}");
            assert_eq!(rig.shown(), 2, "{code}");
        }
    }

    /// All sounds came, so it isn't the game that is stuck but the view of its queue.
    #[test]
    fn a_view_that_stays_on_a_waiting_press_ends_in_the_slow_way() {
        for code in ["1111", "1159"] {
            let mut rig = Rig::of(LATE_CURSOR, 1);
            rig.keys(code);
            while rig.keypad.queue.now.size == 0 || rig.keypad.free_at <= rig.now {
                rig.frame(FRAME);
            }
            rig.keypad.kind.view = View::Frozen(rig.keypad.queue.now);
            rig.run(8000);
            assert_eq!(rig.keypad.pressed, code);
            assert_eq!(rig.shown(), 0, "{code}");
        }
    }

    #[test]
    fn enters_different_digits_whenever_the_game_looks_at_the_cursor() {
        for mut rig in keypads() {
            for code in ["15937", "80264"] {
                rig.keypad.pressed.clear();
                rig.keys(code);
                rig.run(9000);
                assert_eq!(rig.keypad.pressed, code, "{:?}", rig.keypad.kind);
                assert_eq!(rig.shown(), 0);
            }
        }
    }

    /// Also during a move, and when it has to wait its turn. A step that was sent already can still move the cursor away
    /// from under the player's press, but none of ours goes wrong.
    #[test]
    fn a_press_by_the_pad_at_any_moment_leaves_at_most_the_step_under_way() {
        for (moment, delay) in moments().flat_map(|m| (1..4).map(move |d| (m, d))) {
            for kind in [FAST, LATE_CURSOR] {
                let mut rig = Rig::of(kind, delay);
                rig.keys("1593");
                rig.run(moment);
                let before = rig.keypad.pressed.clone();
                let cursor = rig.keypad.cursor;
                rig.keypad.press(rig.now);
                rig.run(5000);
                let case = format!("{kind:?}, {moment} ms, {delay}: {}", rig.keypad.pressed);
                let (ours, rest) = rig.keypad.pressed.split_at(before.len());
                assert_eq!(ours, before, "{case}");
                let end = rig.keypad.cursor;
                let steps = [Axis::Horizontal, Axis::Vertical]
                    .into_iter()
                    .flat_map(|axis| [cursor.step(axis, 1), cursor.step(axis, -1)]);
                assert!(
                    end == cursor || steps.into_iter().any(|b| b == end),
                    "{case}"
                );
                // Twice if ours on the same button was under way.
                let entered = if kind.late_cursor { end } else { cursor }.to_string();
                assert!(rest == entered || rest == entered.repeat(2), "{case}");
            }
        }
    }

    /// Late sounds of fast presses, after the queue got out of sight.
    #[test]
    fn a_late_sound_does_not_confirm_a_later_press() {
        for wait in 0..40 {
            let mut rig = Rig::of(FAST, 1);
            rig.keys("11");
            rig.run(wait * FRAME);
            let before = rig.keypad.pressed.len();
            rig.keypad.kind = UNREADABLE;
            rig.keypad.deaf = true;
            rig.run(5000);
            let confirmed = rig.notes.iter().filter(|n| n.text.contains("pressed "));
            assert_eq!(confirmed.count(), before, "{wait} frames");
        }
    }

    #[test]
    fn keeps_twelve_digits_in_order() {
        for kind in KINDS {
            let mut rig = Rig::of(kind, 1);
            rig.keys("9182736450555");
            rig.run(20_000);
            assert_eq!(rig.keypad.pressed, "918273645055", "{kind:?}");
        }
    }

    #[test]
    fn a_keypad_that_moves_again_while_held_never_gets_a_wrong_button() {
        for repeat in 1..8 {
            for mut rig in keypads() {
                rig.keypad.repeat = Some(repeat);
                for _ in 0..3 {
                    rig.keypad.pressed.clear();
                    rig.keys("7059");
                    rig.run(8000);
                    let pressed = &rig.keypad.pressed;
                    assert!("7059".starts_with(pressed.as_str()), "{pressed}");
                }
            }
        }
    }

    #[test]
    fn a_keypad_that_ignores_input_gives_one_message() {
        for (code, kind) in KINDS.into_iter().flat_map(|k| [("7700", k), ("1100", k)]) {
            let mut rig = Rig::of(kind, 1);
            rig.keypad.deaf = true;
            rig.keys(code);
            rig.run(5000);
            assert_eq!(rig.keypad.pressed, "");
            assert_eq!(rig.shown(), 1);
        }
    }

    #[test]
    fn waiting_ends_at_a_very_low_frame_rate_as_well() {
        let mut rig = Rig::of(FAST, 1);
        rig.step = 150;
        rig.keypad.deaf = true;
        rig.keys("11");
        rig.run(20_000);
        assert_eq!(rig.shown(), 1);
    }

    #[test]
    fn nothing_waits_for_the_next_keypad() {
        for (kind, moment) in kinds_at_moments() {
            let mut rig = Rig::of(kind, 2);
            rig.keys("7700");
            rig.run(moment);
            rig.open = false;
            rig.run(1000);
            let sent = rig.sent.len();
            rig.open = true;
            rig.driver
                .signal(Signal::Cursor(rig.keypad.cursor), rig.now);
            rig.run(4000);
            assert_eq!(rig.sent.len(), sent, "closed after {moment} ms");
        }
    }

    #[test]
    fn a_frame_hitch_loses_nothing() {
        let cases = kinds_at_moments()
            .flat_map(|(k, m)| (1..4).flat_map(move |d| [(k, m, d, 500), (k, m, d, 950)]));
        for (kind, moment, delay, hitch) in cases {
            let mut rig = Rig::of(kind, delay);
            rig.keypad.positive = [false, true];
            rig.keypad.wraps = false;
            rig.keys("7700");
            rig.run(moment);
            rig.late = true;
            // The sound can come before the sign of life that shows the press.
            rig.alive_first ^= hitch == 500;
            rig.frame(hitch);
            rig.late = false;
            rig.run(8000);
            let case = format!("{kind:?}, {hitch} ms after {moment} ms, {delay}");
            assert_eq!(rig.keypad.pressed, "7700", "{case}");
            assert_eq!(rig.shown(), 0);
        }
    }

    /// The script may tick on without the keypad or not run at all while the game is paused.
    #[test]
    fn a_pause_drops_the_digits_and_keeps_the_cursor() {
        for (kind, ticking) in KINDS.into_iter().flat_map(|k| [(k, true), (k, false)]) {
            let mut rig = Rig::of(kind, 1);
            rig.keys("5700");
            rig.run(FRAME);
            if ticking {
                rig.open = false;
                rig.run(3000);
                assert!(!rig.driver.ready());
                rig.open = true;
            } else {
                rig.frame(3000);
            }
            rig.run(2000);
            assert_eq!(rig.keypad.pressed, "");

            assert!(rig.driver.ready());
            rig.keys("8");
            rig.run(3000);
            assert_eq!(rig.keypad.pressed, "8");
        }
    }

    /// The presses that an arrow key can't change any more. It can still move the cursor away from under one that waits
    /// its turn, if the game looks at the cursor only then.
    fn settled(kind: Kind, pressed: &str) -> &str {
        let open = usize::from(kind.late_cursor && !pressed.is_empty());
        &pressed[..pressed.len() - open]
    }

    #[test]
    fn an_arrow_key_drops_the_waiting_digits() {
        for (kind, moment, frames, delay) in arrows() {
            let mut rig = Rig::of(kind, delay);
            rig.keys("7700");
            rig.run(moment);
            rig.arrow = Some((frames, Axis::Horizontal, true));
            rig.driver.typed(Typed::Manual, rig.now);
            let sent = rig.sent.len();
            rig.run(4000);
            let pressed = &rig.keypad.pressed;
            assert!("7700".starts_with(settled(kind, pressed)), "{pressed}");
            assert_eq!(rig.sent.len(), sent, "arrow after {moment} ms");
        }
    }

    /// The arrow's move is still on its way when the digit under the old cursor is typed.
    #[test]
    fn a_digit_right_after_an_arrow_key_is_entered() {
        for (kind, moment, frames, delay) in arrows() {
            for digit in ["1", "4", "7"] {
                let mut rig = Rig::of(kind, delay);
                rig.keys("7700");
                rig.run(moment);
                rig.arrow = Some((frames, Axis::Horizontal, true));
                rig.driver.typed(Typed::Manual, rig.now);
                rig.keys(digit);
                // One press can be under way already.
                rig.run(3 * FRAME);
                let before = rig.keypad.pressed.clone();
                let ours = settled(kind, &before);
                assert!("7700".starts_with(ours), "{before} after {moment} ms");
                rig.run(4000);
                let after = &rig.keypad.pressed[before.len()..];
                assert_eq!(after, digit, "{kind:?}, {moment} ms, {frames}, {delay}");
            }
        }
    }

    #[test]
    fn a_digit_right_after_the_players_enter_is_entered() {
        for (kind, wait) in KINDS.into_iter().flat_map(|k| (0..20).map(move |w| (k, w))) {
            let mut rig = Rig::of(kind, 1);
            rig.driver.typed(Typed::Manual, rig.now);
            rig.keypad.press(rig.now);
            rig.run(wait * FRAME);
            rig.keys("5");
            rig.run(4000);
            assert_eq!(rig.keypad.pressed, "15", "{kind:?}, {wait} frames later");
        }
    }

    #[test]
    fn a_move_by_the_pad_drops_the_waiting_digits() {
        for (kind, frames) in KINDS.into_iter().flat_map(|k| (0..8).map(move |f| (k, f))) {
            let mut rig = Rig::of(kind, 1);
            rig.keys("9");
            rig.arrow = Some((frames, Axis::Vertical, true));
            rig.run(4000);
            assert_eq!(rig.keypad.pressed, "");
            rig.keys("9");
            rig.run(4000);
            assert_eq!(rig.keypad.pressed, "9");
        }
    }

    #[test]
    fn a_press_by_the_pad_drops_the_waiting_digits() {
        for kind in KINDS {
            let mut rig = Rig::of(kind, 1);
            rig.keys("99");
            rig.run(2 * FRAME);
            rig.keypad.press(rig.now);
            rig.driver.signal(Signal::Pressed, rig.now);
            rig.run(4000);
            assert_eq!(rig.keypad.pressed.len(), 1, "{kind:?}");
        }
    }

    #[test]
    fn reset_finishes_one_press_at_most_and_then_presses_hash() {
        for (kind, moment) in kinds_at_moments() {
            let mut rig = Rig::of(kind, 2);
            rig.keys("7700");
            rig.run(moment);
            let before = rig.keypad.pressed.len();
            rig.driver.typed(Typed::Reset, rig.now);
            rig.run(5000);
            let digits = rig.keypad.pressed.strip_suffix('#').expect("no # pressed");
            assert!("7700".starts_with(digits), "{digits}");
            assert!(digits.len() <= before + 1, "reset after {moment} ms");
        }
    }

    #[test]
    fn reset_drops_a_press_that_was_not_taken() {
        let mut rig = Rig::of(LIVE[3], 1);
        rig.keys("11");
        rig.run(200);
        rig.driver.typed(Typed::Reset, rig.now);
        rig.run(5000);
        assert_eq!(rig.keypad.pressed, "1#");
    }

    #[test]
    fn an_unconfirmed_press_is_not_repeated() {
        for kind in KINDS {
            let mut rig = Rig::of(kind, 1);
            rig.keypad.silent = true;
            rig.keys("11");
            rig.run(5000);
            // The queue confirms them without a sound, but the slow way needs that.
            let live = matches!(kind.view, View::Live);
            assert_eq!(rig.keypad.pressed, if live { "11" } else { "1" });
            assert_eq!(rig.shown(), usize::from(!live || !kind.presses));
        }
    }

    #[test]
    fn does_nothing_until_the_cursor_is_known() {
        let mut rig = Rig::unopened(1);
        rig.open = true;
        rig.run(500);
        assert!(!rig.driver.ready());
        rig.keys("1");
        rig.driver.typed(Typed::Reset, rig.now);
        rig.run(1000);
        rig.arrow = Some((0, Axis::Horizontal, true));
        rig.run(1000);
        assert!(rig.driver.ready());
        assert!(rig.sent.is_empty());
    }

    #[test]
    fn the_self_test_tries_everything_but_quit() {
        const QUIT: u32 = 0xE909_4BA0;
        for kind in KINDS {
            let mut rig = Rig::of(kind, 1);
            rig.driver.toggle_test(rig.now);
            rig.run(32 * 700);

            rig.sent.dedup();
            assert_eq!(rig.sent.len(), 32);
            assert!(rig.sent.iter().all(|p| p.control != QUIT && !p.press));
            let results = rig.results();
            assert_eq!(results.len(), 32);
            let ends = |i: usize, end: &str| assert!(results[i].ends_with(end), "{i}: {end}");
            ends(0, "+1: 1 -> 2");
            ends(1, "-1: 2 -> 1");
            ends(4, "+1: pressed");
            ends(5, "-1: nothing");
            ends(16, "+1: nothing");

            rig.keypad.pressed.clear();
            rig.keys("5");
            rig.run(2000);
            assert_eq!(rig.keypad.pressed, "5");
        }
    }

    /// The sound of the last press would look like the effect of the first trial.
    #[test]
    fn the_self_test_waits_for_the_last_sound() {
        let mut rig = Rig::of(FAST, 1);
        rig.keys("1");
        for _ in 0..SOUND_AFTER / FRAME {
            rig.frame(FRAME);
            rig.driver.toggle_test(rig.now);
            assert!(rig.sent.iter().all(|p| p.press));
        }
        rig.run(1000);
        rig.driver.toggle_test(rig.now);
        rig.run(700);
        assert!(rig.results()[0].ends_with("+1: 1 -> 2"));
    }

    #[test]
    fn the_self_test_can_be_stopped() {
        let stops: [fn(&mut Rig); 3] = [
            |rig| rig.driver.toggle_test(rig.now),
            |rig| rig.driver.typed(Typed::Manual, rig.now),
            |rig| rig.open = false,
        ];
        for stop in stops {
            let mut rig = Rig::new(1);
            rig.driver.toggle_test(rig.now);
            rig.run(1000);
            stop(&mut rig);
            rig.run(300);
            let sent = rig.sent.len();
            assert!(sent > 0);
            rig.run(3000);
            assert_eq!(rig.sent.len(), sent);
        }
    }

    #[test]
    fn a_digit_that_stops_the_self_test_is_never_a_wrong_one() {
        for (frames, delay) in (0..12).flat_map(|n| [(n, 1), (n, 4)]) {
            let mut rig = Rig::new(delay);
            rig.driver.toggle_test(rig.now);
            rig.run(frames * FRAME);
            rig.keys("1");
            rig.run(4000);
            assert!(["", "1"].contains(&rig.keypad.pressed.as_str()));
        }
    }

    #[test]
    fn the_self_test_needs_an_idle_keypad() {
        let mut rig = Rig::new(1);
        rig.keys("77");
        rig.driver.toggle_test(rig.now);
        rig.run(5000);
        assert_eq!(rig.keypad.pressed, "77");

        assert_eq!(rig.shown(), 1);

        // Another mod may use the same key.
        let mut closed = Rig::unopened(1);
        closed.driver.toggle_test(0);
        closed.run(1000);
        assert!(closed.sent.is_empty() && closed.notes.is_empty());
    }

    #[test]
    fn the_self_test_goes_on_after_a_control_that_closes_the_keypad() {
        for frames in [1, 10, 30, 36] {
            let mut rig = Rig::new(1);
            rig.driver.toggle_test(rig.now);
            while rig.sent.last().is_none_or(|p| p.control != 0xA5FB_9DC0) {
                rig.frame(FRAME);
            }
            rig.run(frames * FRAME);
            rig.open = false;
            rig.run(2000);
            let results = rig.results();
            assert_eq!(results.len(), 7);
            assert!(results[6].contains(" 7/32") && results[6].ends_with("keypad closed"));

            rig.open = true;
            rig.run(500);
            rig.driver.toggle_test(rig.now);
            rig.run(700);
            assert!(rig.results()[0].contains(" 8/32"));
        }
    }

    #[test]
    fn a_stopped_self_test_goes_on_with_the_interrupted_trial() {
        let mut rig = Rig::new(1);
        let stops: [fn(&mut Rig); 3] = [
            |rig| rig.driver.toggle_test(rig.now),
            |rig| rig.driver.typed(Typed::Manual, rig.now),
            // A pause says nothing about the control.
            |rig| rig.frame(3000),
        ];
        rig.driver.toggle_test(rig.now);
        rig.run(1000);
        for stop in stops {
            stop(&mut rig);
            rig.run(1000);
            rig.results();
            rig.driver.toggle_test(rig.now);
            rig.run(300);
            assert!(rig.results().is_empty());
        }
        rig.run(31 * 700);
        let results = rig.results();
        assert!(results[0].contains(" 2/32") && results[30].contains("32/32"));

        rig.run(1000);
        rig.driver.toggle_test(rig.now);
        rig.run(700);
        assert!(rig.results()[0].contains(" 1/32"));
    }

    #[test]
    fn a_hitch_does_not_move_a_result_to_the_next_trial() {
        let mut rig = Rig::new(1);
        rig.driver.toggle_test(rig.now);
        while rig.sent.last().is_none_or(|p| p.control != ACTION) {
            rig.frame(FRAME);
        }
        rig.frame(900);
        rig.run(2000);
        assert!(rig.results()[4].ends_with("+1: pressed"));
    }

    #[test]
    fn a_refusal_is_noted_once_per_action() {
        let mut rig = Rig::new(1);
        rig.keypad.deaf = true;
        rig.keys("2");
        let mut sent = 0;
        for _ in 0..100 {
            rig.frame(FRAME);
            if rig.sent.len() > sent {
                sent = rig.sent.len();
                rig.driver.refused();
            }
        }
        let refusals = rig.notes.iter().filter(|n| n.text.contains("refused"));
        // The move and its retry.
        assert_eq!(refusals.count(), 2);
        assert!(sent > 2);
    }
}
