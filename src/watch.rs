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

const HIGHLIGHTED: u32 = 1f32.to_bits();
const PRESS_SOUND: u32 = 0x4502_1B6F;

static IMAGE: OnceLock<Image> = OnceLock::new();
static SIGNALS: Mutex<Vec<Signal>> = Mutex::new(Vec::new());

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
    let signal = classify(id, args, &vm::current(image)?)?;
    let mut signals = lock(&SIGNALS);
    // One sign of life says as much as many, so the list stays short while the fiber doesn't run.
    if signal != Signal::Alive || signals.last() != Some(&Signal::Alive) {
        signals.push(signal);
    }
    Some(())
}

pub fn classify(id: u64, args: &[u64], stack: &Stack) -> Option<Signal> {
    let signal = candidate(id, args)?;
    let (depth, places): (_, &[u32]) = match signal {
        Signal::Alive => (0, &[0x631B13]),
        // When the keypad opens, and when the cursor moves.
        Signal::Cursor(_) => (0, &[0x631AA1, 0xD6C98]),
        // The sound comes from a helper script.
        Signal::Pressed => (1, &[0xD66B4]),
    };
    let frame = stack.frames().get(depth)?;
    (frame.program == KEYPAD_SCRIPT && places.contains(&frame.pc)).then_some(signal)
}

/// What the call means if the keypad made it. Only the low half of a 32-bit argument is defined.
fn candidate(id: u64, args: &[u64]) -> Option<Signal> {
    let arg = |i: usize| args.get(i).map(|&cell| cell as u32);
    match id {
        ALIVE => Some(Signal::Alive),
        SNAP_JOINT_TO_RATIO if arg(3)? == HIGHLIGHTED => {
            Button::from_bone(arg(2)?).map(Signal::Cursor)
        }
        CREATE_SOUND_HANDLE if arg(1)? == PRESS_SOUND => Some(Signal::Pressed),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIGH: u64 = 0x2_0000_0000;
    const RATIO: u64 = HIGH | 0x3F80_0000;
    const SOUND: u64 = HIGH | 0x4502_1B6F;

    fn at(id: u64, args: &[u64], places: &[(u32, u32)]) -> Option<Signal> {
        classify(id, args, &Stack::of(places))
    }

    #[test]
    fn recognises_the_calls_of_the_keypad() {
        let one = Signal::Cursor(Button::digit(1).unwrap());
        assert_eq!(
            at(ALIVE, &[], &[(KEYPAD_SCRIPT, 0x631B13)]),
            Some(Signal::Alive)
        );
        for pc in [0x631AA1, 0xD6C98] {
            let place = [(KEYPAD_SCRIPT, pc)];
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

        let moved = [(KEYPAD_SCRIPT, 0xD6C98)];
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
}
