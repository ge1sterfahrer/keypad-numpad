//! Reads of this process's memory that fail instead of faulting. Nothing here writes to the game.

use std::ffi::c_void;
use std::ops::Range;

use crate::ffi::{GetCurrentProcess, ReadProcessMemory};

const USER: Range<usize> = 0x10000..0x7FFF_FFFE_FFFF;

/// The address range of the mapped game image.
#[derive(Clone, Copy, Debug)]
pub struct Image {
    pub base: usize,
    pub end: usize,
}

impl Image {
    pub fn at(base: usize) -> Option<Self> {
        if read::<u16>(base)? != 0x5A4D {
            return None;
        }
        let pe = base + read::<u32>(base + 0x3C)? as usize;
        if read::<u32>(pe)? != 0x4550 || read::<u16>(pe + 0x18)? != 0x20B {
            return None;
        }
        let size = read::<u32>(pe + 0x50)? as usize;
        Some(Self {
            base,
            end: base + size,
        })
    }

    pub fn contains(&self, address: usize) -> bool {
        (self.base..self.end).contains(&address)
    }
}

/// Types for which every bit pattern is a valid value.
///
/// # Safety
/// Implementors must have no invalid bit patterns and no padding.
pub unsafe trait Plain: Copy {}
unsafe impl Plain for u16 {}
unsafe impl Plain for u32 {}
unsafe impl Plain for usize {}
unsafe impl<T: Plain, const N: usize> Plain for [T; N] {}

pub fn read<T: Plain>(address: usize) -> Option<T> {
    if !USER.contains(&address) {
        return None;
    }
    // SAFETY: Plain types accept any bytes, zeros included.
    let mut value: T = unsafe { std::mem::zeroed() };
    let mut got = 0;
    // SAFETY: `value` is writable for its size; a bad source address makes the call fail.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            address as *const c_void,
            (&raw mut value).cast(),
            size_of::<T>(),
            &mut got,
        )
    };
    (ok != 0 && got == size_of::<T>()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_address_fails_instead_of_faulting() {
        let value = 0x1122_3344usize;
        assert_eq!(read::<usize>(&raw const value as usize), Some(value));
        for address in [0, 0x10000, usize::MAX - 3] {
            assert_eq!(read::<usize>(address), None);
        }
    }
}
