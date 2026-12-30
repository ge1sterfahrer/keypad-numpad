//! The script VM's thread, frame and program layout on build 1794606036, after BetterMoneyTransfer's `vm.rs`
//! (Copyright (c) 2026 neocromicon, MIT, see licenses/BetterMoneyTransfer.txt).

use std::arch::asm;
use std::sync::atomic::{AtomicI32, Ordering};

use crate::mem::{Image, read};

/// The keypad's calls are told apart by the current frame and the one below it.
pub const MAX_FRAMES: usize = 2;
const FRAME_CELLS: usize = 7;
const FRAME_SIZE: usize = FRAME_CELLS * 8;
const TLS_SLOTS: usize = 128;
/// The biggest offsets seen in this build's programs are around 8 MB.
const MAX_CODE: usize = 64 << 20;

static SLOT: AtomicI32 = AtomicI32::new(-1);

#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    /// The script's hash; 0 when it can't be read.
    pub program: u32,
    /// Relative to the program's code; 0 when it isn't inside.
    pub pc: u32,
    /// Where the arguments of the script's function are.
    pub args: usize,
    /// Everything about the frame looks as expected.
    clean: bool,
}

/// Frames from the current one towards the base.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stack {
    frames: [Frame; MAX_FRAMES],
    len: usize,
}

impl Stack {
    pub fn frames(&self) -> &[Frame] {
        &self.frames[..self.len]
    }

    #[cfg(test)]
    pub fn of(places: &[(u32, u32)]) -> Self {
        let mut stack = Self {
            len: places.len(),
            ..Self::default()
        };
        for (frame, &(program, pc)) in stack.frames.iter_mut().zip(places) {
            (frame.program, frame.pc, frame.clean) = (program, pc, true);
        }
        stack
    }

    #[cfg(test)]
    pub fn with_args(mut self, args: usize) -> Self {
        self.frames[0].args = args;
        self
    }
}

/// Gives back the address of an object if it is of the type with this number in this program.
///
/// An object's first cell is its type's record, with garbage collector bits in the high byte. The record has to be
/// where its own program says; anything else isn't an object.
pub fn object(address: usize, program: u32, number: u32) -> Option<usize> {
    let at = read::<usize>(address)? & 0x00FF_FFFF_FFFF_FFFF;
    let record = read::<[usize; 11]>(at)?;
    let owner = read::<[usize; 7]>(record[10])?;
    let in_place = owner[6].wrapping_add(0x88 * number as usize) == at;
    let fits = (record[3] >> 32) as u32 == number && owner[2] as u32 == program && in_place;
    fits.then_some(address)
}

/// The script stack of the calling thread. Only meaningful inside a native called by a script.
pub fn current(image: Image) -> Option<Stack> {
    let tls: usize;
    // SAFETY: gs:[0x58] is the TEB's ThreadLocalStoragePointer on x64 Windows.
    unsafe {
        asm!("mov {}, gs:[0x58]", out(reg) tls, options(nostack, readonly, preserves_flags));
    }

    let cached = SLOT.load(Ordering::Relaxed);
    if cached >= 0 {
        return walk(thread_at(tls, cached as usize, image)?);
    }
    let (slot, stack) = search(tls, image)?;
    SLOT.store(slot as i32, Ordering::Relaxed);
    Some(stack)
}

/// The slot is cached for all threads, so it has to lead to a clean current frame, not only to a VM thread.
fn search(tls: usize, image: Image) -> Option<(usize, Stack)> {
    (0..TLS_SLOTS).find_map(|slot| {
        let stack = walk(thread_at(tls, slot, image)?)?;
        stack.frames[0].clean.then_some((slot, stack))
    })
}

fn thread_at(tls: usize, slot: usize, image: Image) -> Option<usize> {
    let block = read::<usize>(tls.wrapping_add(slot * 8))?;
    let vm = read::<usize>(block.wrapping_add(0x1478))?;
    let vtable = read::<usize>(vm)?;
    if !image.contains(vtable) {
        return None;
    }
    let method = read::<usize>(vtable.wrapping_add(0x20))?;
    image.contains(method).then_some(vm)
}

fn walk(vm: usize) -> Option<Stack> {
    let t = read::<[usize; 20]>(vm)?;
    let (base, top, end) = (t[8], t[9], t[11]);
    let values = (t[16], t[17]);

    if base == 0
        || top < base
        || top >= end
        || end - top < FRAME_SIZE
        || !(top - base).is_multiple_of(FRAME_SIZE)
        || values.0 == 0
        || values.1 <= values.0
    {
        return None;
    }

    let mut stack = Stack {
        len: ((top - base) / FRAME_SIZE + 1).min(MAX_FRAMES),
        ..Stack::default()
    };
    for (i, frame) in stack.frames[..stack.len].iter_mut().enumerate() {
        *frame = decode(read(top - i * FRAME_SIZE)?, values);
    }
    Some(stack)
}

/// Below the current frame the saved pc is assumed to be a return address. A frame that doesn't fit is kept, as the
/// other one can still tell where the call came from.
fn decode(cells: [usize; FRAME_CELLS], values: (usize, usize)) -> Frame {
    let [pc, program, args, field, ..] = cells;
    let Some(p) = read::<[usize; 0x1E]>(program) else {
        return Frame::default();
    };
    let hash = p[2] as u32;
    let code = p[0x1D];
    let offset = pc
        .checked_sub(code)
        .filter(|&offset| code != 0 && offset < MAX_CODE);
    let args_fit = args >= values.0 && args < values.1 && values.1 - args >= 8;
    Frame {
        program: hash,
        pc: offset.unwrap_or(0) as u32,
        args,
        clean: hash != 0 && offset.is_some() && args_fit && field != 0,
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The type of a script's objects: its record, and the program that has it.
    pub struct FakeType {
        record: Vec<usize>,
        program: Vec<usize>,
    }

    impl FakeType {
        pub fn new(program: u32, number: u32) -> Self {
            let mut fake = Self {
                record: vec![0; 11],
                program: vec![0; 7],
            };
            fake.record[3] = (number as usize) << 32 | 7;
            fake.record[10] = fake.program.as_ptr() as usize;
            fake.program[2] = program as usize;
            let types = (fake.record.as_ptr() as usize).wrapping_sub(0x88 * number as usize);
            fake.program[6] = types;
            fake
        }

        /// The first cell of its objects.
        pub fn header(&self) -> usize {
            0x81 << 56 | self.record.as_ptr() as usize
        }
    }

    #[test]
    fn knows_an_object_by_its_type() {
        let mut ty = FakeType::new(0x08D1_7348, 4433);
        let cells = [ty.header(), 0];
        let at = cells.as_ptr() as usize;
        assert_eq!(object(at, 0x08D1_7348, 4433), Some(at));
        assert_eq!(object(at, 0x08D1_7348, 4434), None, "other type");
        assert_eq!(object(at, 0x08D1_7349, 4433), None, "other program");
        assert_eq!(object(at + 8, 0x08D1_7348, 4433), None, "no header");
        assert_eq!(object(0, 0x08D1_7348, 4433), None, "null");
        ty.program[6] += 0x88;
        assert_eq!(object(at, 0x08D1_7348, 4433), None, "not in its place");
    }

    const CODE: usize = 0x5000_0000;

    /// A VM thread with its frames, value stack and one program, all in the test's own memory.
    struct Fake {
        thread: Vec<usize>,
        frames: Vec<usize>,
        values: Vec<usize>,
        program: Vec<usize>,
    }

    impl Fake {
        fn new(frames: usize) -> Self {
            let mut fake = Self {
                thread: vec![0; 20],
                frames: vec![0; (frames + 1) * FRAME_CELLS],
                values: vec![0; 64],
                program: vec![0; 0x1E],
            };
            fake.program[2] = 0x17CA_1D94;
            fake.program[0x1D] = CODE;

            let values = fake.values.as_ptr() as usize;
            for i in 0..frames {
                let at = i * FRAME_CELLS;
                fake.frames[at] = CODE + 0x100 * (i + 1);
                fake.frames[at + 1] = fake.program.as_ptr() as usize;
                fake.frames[at + 2] = values + i * 8;
                fake.frames[at + 3] = 1;
            }

            let base = fake.frames.as_ptr() as usize;
            fake.thread[8] = base;
            fake.thread[9] = base + (frames - 1) * FRAME_SIZE;
            fake.thread[11] = base + (frames + 1) * FRAME_SIZE;
            fake.thread[16] = values;
            fake.thread[17] = values + 64 * 8;
            fake
        }

        fn walk(&self) -> Option<Stack> {
            walk(self.thread.as_ptr() as usize)
        }
    }

    fn pcs(stack: &Stack) -> Vec<u32> {
        stack.frames().iter().map(|f| f.pc).collect()
    }

    #[test]
    fn walks_from_the_current_frame_towards_the_base() {
        let stack = Fake::new(3).walk().unwrap();
        assert_eq!(pcs(&stack), [0x300, 0x200]);
        assert_eq!(stack.frames()[0].program, 0x17CA_1D94);
        assert_eq!(stack.frames()[0].args - stack.frames()[1].args, 8);
        assert_eq!(pcs(&Fake::new(1).walk().unwrap()), [0x100]);
    }

    #[test]
    fn a_malformed_frame_never_looks_like_a_place_in_a_script() {
        let broken = |cell: usize, value: usize| {
            let mut fake = Fake::new(2);
            fake.frames[FRAME_CELLS + cell] = value;
            let stack = fake.walk().unwrap();
            assert_eq!(stack.frames()[1].pc, 0x100, "the other frame is kept");
            let top = stack.frames()[0];
            assert!(!top.clean);
            (top.program, top.pc)
        };
        assert_eq!(broken(0, CODE - 1), (0x17CA_1D94, 0));
        assert_eq!(broken(1, 0x10), (0, 0));
        broken(2, 0xDEAD_BEEF);
        broken(3, 0);
    }

    #[test]
    fn rejects_a_thread_that_is_not_laid_out_as_expected() {
        let broken = |change: fn(&mut Fake)| {
            let mut fake = Fake::new(3);
            change(&mut fake);
            fake.walk().is_none()
        };
        assert!(broken(|f| f.thread[9] += 8), "misaligned frame");
        assert!(
            broken(|f| f.thread[9] = f.thread[8] - FRAME_SIZE),
            "below the base"
        );
        assert!(broken(|f| f.thread[9] = f.thread[11]), "past the end");
        assert!(broken(|f| f.thread[17] = f.thread[16]), "empty value stack");
        assert!(broken(|f| f.thread[8] = 0), "no frames");
        assert!(walk(0).is_none());
    }

    #[test]
    fn finds_the_tls_slot_and_skips_lookalikes() {
        let game: Vec<usize> = vec![0; 16];
        let at = game.as_ptr() as usize;
        let image = Image {
            base: at,
            end: at + 16 * 8,
        };

        let mut vtable = game;
        vtable[4] = at;

        let mut good = Fake::new(2);
        good.thread[0] = at;
        let mut lookalike = Fake::new(2);
        lookalike.thread[0] = at;
        lookalike.frames[FRAME_CELLS + 1] = 0;

        let block = |vm: &Fake| {
            let mut block = vec![0usize; 0x1480 / 8];
            block[0x1478 / 8] = vm.thread.as_ptr() as usize;
            block
        };
        let (first, second) = (block(&lookalike), block(&good));
        let mut tls = vec![0usize; TLS_SLOTS];
        tls[3] = first.as_ptr() as usize;
        tls[7] = second.as_ptr() as usize;

        let (slot, stack) = search(tls.as_ptr() as usize, image).unwrap();
        assert_eq!(slot, 7);
        assert_eq!(pcs(&stack), [0x200, 0x100]);
    }
}
