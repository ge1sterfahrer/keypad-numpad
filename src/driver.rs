//! Turns typed buttons into simulated input, one step at a time, each confirmed by the game before the next.
//! Pure logic: the caller passes in what the game did and the time.

use std::collections::VecDeque;

use crate::grid::{Axis, Button, next_move};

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

const OPEN: Span = Span(5, 200);
const MOVE_HOLD: Span = Span(0, 100);
const MOVE_WAIT: Span = Span(5, 400);
const PRESS_HOLD: Span = Span(2, 50);
/// Enough frames for the press sound to come after a hitch that took up the time.
const PRESS_WAIT: Span = Span(60, 900);
const PRESS_GAP: Span = Span(0, 250);
const TEST_HOLD: Span = Span(1, 100);
const TEST_WAIT: Span = Span(20, 600);
/// How long the player's own input can still move the cursor.
const MANUAL_WAIT: Span = Span(5, 400);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Signal {
    Alive,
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
    /// Since when the button had been waiting.
    Press {
        typed: u64,
    },
    Test(Trial),
}

#[derive(Clone, Copy)]
struct Move {
    from: Button,
    axis: Axis,
    dir: i8,
    started: Moment,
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
            Signal::Alive => {
                self.open = true;
                self.last_alive = self.now;
            }
            Signal::Cursor(button) => {
                if self.cursor.replace(button) != Some(button) {
                    self.moved(button);
                }
            }
            Signal::Pressed => self.pressed(),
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
            if self.busy() || !self.quiet_until.reached(self.now) {
                self.note("the self-test needs a keypad that isn't in use", true);
            } else {
                self.start_trial();
            }
        }
    }

    /// Call once per frame, after the frame's signals and keys. Returns the input to simulate for the next frame.
    pub fn tick(&mut self, now: u64) -> Option<Pulse> {
        self.now.ms = now;
        let paused = now.saturating_sub(self.last_tick) >= PAUSE_MS;
        self.last_tick = now;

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
            State::Press { .. } => (0, ACTION, 1.0),
            State::Test(trial) => {
                let (pad, (control, _), value) = trial.input();
                (pad, control, value)
            }
        };
        Some(Pulse {
            pad,
            control,
            value,
            press: matches!(self.state, State::Press { .. }),
        })
    }

    fn start_next(&mut self) {
        let (Some(cursor), Some(&(button, typed))) = (self.cursor, self.queue.front()) else {
            return;
        };
        if !self.quiet_until.reached(self.now) {
            return;
        }
        if let Some((axis, dir)) = next_move(cursor, button) {
            let step = Move {
                from: cursor,
                axis,
                dir,
                started: self.now,
                retried: false,
            };
            self.start(State::Move(step), MOVE_HOLD, MOVE_WAIT);
        } else if self.next_press.reached(self.now) {
            self.queue.pop_front();
            self.start(State::Press { typed }, PRESS_HOLD, PRESS_WAIT);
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
            State::Press { .. } => self.cancel("the keypad didn't confirm a press", true),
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
                // Pulses sent until now take as long to arrive as the first one did.
                let frames = self.now.frame - step.started.frame;
                self.keep_quiet(Span(frames.max(2), self.now.ms - step.started.ms));
            }
            State::Idle | State::Press { .. } => self.surprise(),
        }
    }

    fn surprise(&mut self) {
        if self.manual_until.reached(self.now) {
            self.cancel("dropped the waiting digits: unexpected cursor", false);
        }
        self.keep_quiet(MANUAL_WAIT);
    }

    fn pressed(&mut self) {
        self.next_press = self.now.after(PRESS_GAP);
        match &mut self.state {
            State::Test(trial) => trial.pressed = true,
            &mut State::Press { typed } => {
                self.state = State::Idle;
                let ms = self.now.ms - typed;
                // Not which button: together the lines would give away the code.
                self.note(format!("pressed {ms} ms after typing"), false);
            }
            _ if !self.manual_until.reached(self.now) => {}
            _ => self.cancel("dropped the waiting digits: unexpected press", false),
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

    const FRAME: u64 = 16;
    const SOUND_AFTER: u64 = 200;
    const PRESS_EVERY: u64 = 400;

    /// The game's side: a keypad that takes input when it changes and answers with signals.
    struct Keypad {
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
        accepts_press_at: u64,
        sound_at: Option<u64>,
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
            let moves = first || self.repeat.is_some_and(|n| self.held_for.is_multiple_of(n));

            match input {
                Some((MOVE_LR, value)) if moves => {
                    signals.extend(self.shift(Axis::Horizontal, value == self.positive[0]));
                }
                Some((MOVE_UD, value)) if moves => {
                    signals.extend(self.shift(Axis::Vertical, value == self.positive[1]));
                }
                Some((ACTION, true)) if first && now >= self.accepts_press_at => {
                    self.pressed += &self.cursor.to_string();
                    self.accepts_press_at = now + PRESS_EVERY;
                    self.sound_at = (!self.silent).then_some(now + SOUND_AFTER);
                }
                _ => {}
            }
            if self.sound_at.is_some_and(|at| now >= at) {
                self.sound_at = None;
                signals.push(Signal::Pressed);
            }
            signals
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
        inbox: Vec<Signal>,
        now: u64,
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
            let mut rig = Self::unopened(delay);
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
                    cursor: button('1'),
                    positive: [true; 2],
                    wraps: true,
                    repeat: None,
                    deaf: false,
                    silent: false,
                    held: None,
                    held_for: 0,
                    accepts_press_at: 0,
                    sound_at: None,
                    pressed: String::new(),
                },
                open: false,
                late: false,
                inbox: Vec::new(),
                now: 0,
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
                self.inbox.push(Signal::Alive);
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
            for _ in 0..ms / FRAME {
                self.frame(FRAME);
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

    /// Every moment with the frames until an arrow key acts and the frames until a pulse does. A pulse that takes longer
    /// than the key can't be protected.
    fn arrows() -> impl Iterator<Item = (u64, u32, usize)> {
        moments().flat_map(|m| [(0, 1), (1, 1), (2, 1), (2, 2)].map(|(a, d)| (m, a, d)))
    }

    /// Every combination of signs, edges and delays, the longest beyond the time a move is held.
    fn keypads() -> impl Iterator<Item = Rig> {
        (0..8 * 8).map(|i| {
            let mut rig = Rig::new(1 + i / 8);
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
            assert_eq!(rig.keypad.pressed, "7700");
            assert_eq!(rig.shown(), 0);
        }
    }

    #[test]
    fn keeps_twelve_digits_in_order() {
        let mut rig = Rig::new(1);
        rig.keys("9182736450555");
        rig.run(20_000);
        assert_eq!(rig.keypad.pressed, "918273645055");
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
        for code in ["7700", "1100"] {
            let mut rig = Rig::new(1);
            rig.keypad.deaf = true;
            rig.keys(code);
            rig.run(5000);
            assert_eq!(rig.keypad.pressed, "");
            assert_eq!(rig.shown(), 1);
        }
    }

    #[test]
    fn nothing_waits_for_the_next_keypad() {
        for moment in moments() {
            let mut rig = Rig::new(2);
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
        let cases = moments().flat_map(|m| (1..4).flat_map(move |d| [(m, d, 500), (m, d, 950)]));
        for (moment, delay, hitch) in cases {
            let mut rig = Rig::new(delay);
            rig.keypad.positive = [false, true];
            rig.keypad.wraps = false;
            rig.keys("7700");
            rig.run(moment);
            rig.late = true;
            rig.frame(hitch);
            rig.late = false;
            rig.run(8000);
            assert_eq!(rig.keypad.pressed, "7700", "{hitch} ms after {moment} ms");
            assert_eq!(rig.shown(), 0);
        }
    }

    /// The script may tick on without the keypad or not run at all while the game is paused.
    #[test]
    fn a_pause_drops_the_digits_and_keeps_the_cursor() {
        for ticking in [true, false] {
            let mut rig = Rig::new(1);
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

    #[test]
    fn an_arrow_key_drops_the_waiting_digits() {
        for (moment, frames, delay) in arrows() {
            let mut rig = Rig::new(delay);
            rig.keys("7700");
            rig.run(moment);
            rig.arrow = Some((frames, Axis::Horizontal, true));
            rig.driver.typed(Typed::Manual, rig.now);
            let sent = rig.sent.len();
            rig.run(4000);
            let pressed = &rig.keypad.pressed;
            assert!("7700".starts_with(pressed.as_str()), "{pressed}");
            assert_eq!(rig.sent.len(), sent, "arrow after {moment} ms");
        }
    }

    /// The arrow's move is still on its way when the digit under the old cursor is typed.
    #[test]
    fn a_digit_right_after_an_arrow_key_is_entered() {
        for (moment, frames, delay) in arrows() {
            for digit in ["1", "4", "7"] {
                let mut rig = Rig::new(delay);
                rig.keys("7700");
                rig.run(moment);
                rig.arrow = Some((frames, Axis::Horizontal, true));
                rig.driver.typed(Typed::Manual, rig.now);
                rig.keys(digit);
                // One press can be under way already.
                rig.run(3 * FRAME);
                let before = rig.keypad.pressed.clone();
                assert!("7700".starts_with(&before), "{before} after {moment} ms");
                rig.run(4000);
                assert_eq!(rig.keypad.pressed[before.len()..], *digit);
            }
        }
    }

    #[test]
    fn a_digit_right_after_the_players_enter_is_entered() {
        for wait in 0..20 {
            let mut rig = Rig::new(1);
            rig.driver.typed(Typed::Manual, rig.now);
            rig.keypad.sound_at = Some(rig.now + SOUND_AFTER);
            rig.run(wait * FRAME);
            rig.keys("5");
            rig.run(4000);
            assert_eq!(rig.keypad.pressed, "5", "typed {wait} frames later");
        }
    }

    #[test]
    fn a_move_by_the_pad_drops_the_waiting_digits() {
        for frames in 0..8 {
            let mut rig = Rig::new(1);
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
        let mut rig = Rig::new(1);
        rig.keys("99");
        rig.run(2 * FRAME);
        rig.driver.signal(Signal::Pressed, rig.now);
        rig.run(4000);
        assert_eq!(rig.keypad.pressed, "");
    }

    #[test]
    fn reset_finishes_one_press_at_most_and_then_presses_hash() {
        for moment in moments() {
            let mut rig = Rig::new(2);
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
    fn an_unconfirmed_press_is_not_repeated() {
        let mut rig = Rig::new(1);
        rig.keypad.silent = true;
        rig.keys("11");
        rig.run(5000);
        assert_eq!(rig.keypad.pressed, "1");
        assert_eq!(rig.shown(), 1);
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
        let mut rig = Rig::new(1);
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
