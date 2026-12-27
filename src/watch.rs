//! Recognises the keypad script's calls among those of all scripts.

use std::panic::catch_unwind;
use std::sync::{Mutex, OnceLock};

use crate::driver::Signal;
use crate::grid::Button;
use crate::lock;
use crate::mem::Image;
use crate::vm::{self, Stack};

const KEYPAD_SCRIPT: u32 = 0x08D1_7348;

/// Called once per frame while a keypad is open; its name isn't known.
const ALIVE: u64 = 0x89ED_4E3C_EB6A_DDBD;
const SNAP_JOINT_TO_RATIO: u64 = 0xE0D1_FF3D_2AB4_AA5C;
const CREATE_SOUND_HANDLE: u64 = 0xEA8B_DD2E_7DA9_31BA;
pub const NATIVES: [u64; 3] = [ALIVE, SNAP_JOINT_TO_RATIO, CREATE_SOUND_HANDLE];

/// Where the script highlights a button when the keypad opens, which is always "1", and when the cursor moves.
const OPENING: u32 = 0x631AA1;
const MOVE: u32 = 0xD6C98;

const HIGHLIGHTED: u32 = 1f32.to_bits();
const PRESS_SOUND: u32 = 0x4502_1B6F;

static IMAGE: OnceLock<Image> = OnceLock::new();
static SIGNALS: Mutex<Vec<Signal>> = Mutex::new(Vec::new());
/// The joint of "0" on the keypad that opened last.
static ZERO: Mutex<Option<u32>> = Mutex::new(None);

/// The watchers ignore every call before this.
pub fn start(image: Image) {
    let _ = IMAGE.set(image);
}

/// The signals since the last call, in the order they came.
pub fn take() -> Vec<Signal> {
    std::mem::take(&mut *lock(&SIGNALS))
}

pub extern "C" fn watcher(id: u64, args: *const u64, argc: i32, _: *const u64) {
    // The panic hook keeps the message for the log.
    let _ = catch_unwind(|| {
        let args = match usize::try_from(argc) {
            // SAFETY: ViceHook passes its own copy of the arguments, ARGC cells long.
            Ok(argc) if !args.is_null() => unsafe { std::slice::from_raw_parts(args, argc) },
            _ => &[],
        };
        observe(id, args);
    });
}

fn observe(id: u64, args: &[u64]) -> Option<()> {
    let &image = IMAGE.get()?;
    // Walking the stack is the expensive part, and most calls aren't the keypad's.
    candidate(id, args)?;
    let stack = vm::current(image)?;
    let signal = classify(id, args, &stack, &mut lock(&ZERO))?;
    let mut signals = lock(&SIGNALS);
    // One sign of life says as much as many, so the list stays short while the fiber doesn't run.
    if signal != Signal::Alive || signals.last() != Some(&Signal::Alive) {
        signals.push(signal);
    }
    Some(())
}

pub fn classify(id: u64, args: &[u64], stack: &Stack, zero: &mut Option<u32>) -> Option<Signal> {
    let from = |depth: usize, places: &[u32]| {
        let frame = stack.frames().get(depth)?;
        (frame.program == KEYPAD_SCRIPT && places.contains(&frame.pc)).then_some(frame.pc)
    };
    match candidate(id, args)? {
        Call::Alive => from(0, &[0x631B13]).map(|_| Signal::Alive),
        Call::Highlight(joint) => {
            if from(0, &[OPENING, MOVE])? == OPENING {
                // "0" is the joint before "1".
                *zero = Some(joint.checked_sub(1)?);
            }
            Button::from_joint(joint, (*zero)?).map(Signal::Cursor)
        }
        // The sound comes from a helper script.
        Call::Pressed => from(1, &[0xD66B4]).map(|_| Signal::Pressed),
    }
}

/// What the call means if the keypad made it.
enum Call {
    Alive,
    /// The highlighted joint.
    Highlight(u32),
    Pressed,
}

/// Only the low half of a 32-bit argument is defined.
fn candidate(id: u64, args: &[u64]) -> Option<Call> {
    let arg = |i: usize| args.get(i).map(|&cell| cell as u32);
    match id {
        ALIVE => Some(Call::Alive),
        SNAP_JOINT_TO_RATIO if arg(3)? == HIGHLIGHTED => Some(Call::Highlight(arg(2)?)),
        CREATE_SOUND_HANDLE if arg(1)? == PRESS_SOUND => Some(Call::Pressed),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIGH: u64 = 0x2_0000_0000;
    const RATIO: u64 = HIGH | 0x3F80_0000;
    const SOUND: u64 = HIGH | 0x4502_1B6F;

    const OPENED: [(u32, u32); 1] = [(KEYPAD_SCRIPT, 0x631AA1)];
    const MOVED: [(u32, u32); 1] = [(KEYPAD_SCRIPT, 0xD6C98)];

    fn at(id: u64, args: &[u64], places: &[(u32, u32)]) -> Option<Signal> {
        // A door keypad that is already open.
        classify(id, args, &Stack::of(places), &mut Some(4))
    }

    fn highlight(joint: u64, places: &[(u32, u32)], zero: &mut Option<u32>) -> Option<String> {
        let args = [7, 7, HIGH | joint, RATIO];
        match classify(SNAP_JOINT_TO_RATIO, &args, &Stack::of(places), zero)? {
            Signal::Cursor(button) => Some(button.to_string()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn recognises_the_calls_of_the_keypad() {
        let one = Signal::Cursor(Button::digit(1).unwrap());
        assert_eq!(
            at(ALIVE, &[], &[(KEYPAD_SCRIPT, 0x631B13)]),
            Some(Signal::Alive)
        );
        for place in [OPENED, MOVED] {
            assert_eq!(
                at(SNAP_JOINT_TO_RATIO, &[7, 7, HIGH | 5, RATIO], &place),
                Some(one)
            );
        }
        assert_eq!(
            at(
                CREATE_SOUND_HANDLE,
                &[7, SOUND, 7],
                &[(0x4839_1B87, 0x1A57D), (KEYPAD_SCRIPT, 0xD66B4)]
            ),
            Some(Signal::Pressed)
        );
    }

    #[test]
    fn ignores_every_other_call() {
        let alive = [(KEYPAD_SCRIPT, 0x631B13)];
        assert_eq!(at(ALIVE, &[], &[]), None);
        assert_eq!(at(ALIVE, &[], &[(KEYPAD_SCRIPT, 0x631B14)]), None);
        assert_eq!(at(ALIVE, &[], &[(0x4839_1B87, 0x631B13)]), None);
        assert_eq!(at(0x1234, &[], &alive), None);

        let moved = MOVED;
        let snap = |args: &[u64], places: &[_]| at(SNAP_JOINT_TO_RATIO, args, places);
        assert_eq!(snap(&[7, 7, 5, 0], &moved), None, "ratio 0");
        assert_eq!(snap(&[7, 7, 3, RATIO], &moved), None, "not a button");
        assert_eq!(snap(&[7, 7, 5], &moved), None, "too few arguments");
        assert_eq!(snap(&[7, 7, 5, RATIO], &alive), None, "wrong place");
        assert_eq!(snap(&[7, 7, 5, RATIO], &[]), None, "no stack");

        let caller = (KEYPAD_SCRIPT, 0xD66B4);
        let sound = |args: &[u64], places: &[_]| at(CREATE_SOUND_HANDLE, args, places);
        let helper = (0x4839_1B87, 0x1A57D);
        assert_eq!(sound(&[7, 0xED8C_B141], &[helper, caller]), None);
        assert_eq!(sound(&[7], &[helper, caller]), None);
        assert_eq!(sound(&[7, SOUND], &[caller]), None, "caller on top");
        assert_eq!(sound(&[7, SOUND], &[helper, alive[0]]), None);
    }

    #[test]
    fn follows_the_numbering_of_the_keypad_that_opened() {
        let mut zero = None;
        let mut see = |joint, places: &[_]| highlight(joint, places, &mut zero);

        // A recording of a safe keypad.
        assert_eq!(see(9, &OPENED).as_deref(), Some("1"));
        let joints = [
            0xA, 0xB, 0x9, 0xC, 0xD, 0xE, 0xC, 0xF, 0x10, 0x11, 0x13, 0x8, 0x12,
        ];
        let labels = [
            "2", "3", "1", "4", "5", "6", "4", "7", "8", "9", "#", "0", "*",
        ];
        for (joint, label) in joints.into_iter().zip(labels) {
            assert_eq!(see(joint, &MOVED).as_deref(), Some(label), "joint {joint}");
        }

        // Then a door.
        assert_eq!(see(5, &OPENED).as_deref(), Some("1"));
        assert_eq!(see(13, &MOVED).as_deref(), Some("9"));
        assert_eq!(see(16, &MOVED), None);
    }

    #[test]
    fn needs_an_opening_to_know_the_numbering() {
        let mut zero = None;
        assert_eq!(highlight(5, &MOVED, &mut zero), None);
        assert_eq!(highlight(0, &OPENED, &mut zero), None);
        assert_eq!(zero, None);
    }

    #[test]
    fn a_highlight_from_elsewhere_keeps_the_numbering() {
        let mut zero = None;
        highlight(9, &OPENED, &mut zero);
        for place in [(KEYPAD_SCRIPT, 0x631B13), (0x4839_1B87, 0x631AA1)] {
            assert_eq!(highlight(5, &[place], &mut zero), None);
        }
        assert_eq!(highlight(9, &MOVED, &mut zero).as_deref(), Some("1"));
    }
}
