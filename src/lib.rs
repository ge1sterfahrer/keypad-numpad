//! A ViceHook plugin for typing digits on GTA VI's in-game keypads. See README.md.
#![cfg(all(windows, target_arch = "x86_64"))]

use std::sync::{Mutex, MutexGuard, PoisonError};

mod driver;
mod ffi;
mod grid;
mod log;
mod mem;
mod plugin;
mod queue;
mod vm;
mod watch;

const PROCESS_DETACH: u32 = 0;
const PROCESS_ATTACH: u32 = 1;

#[unsafe(no_mangle)]
extern "system" fn DllMain(module: ffi::Handle, reason: u32, reserved: ffi::Handle) -> i32 {
    match reason {
        PROCESS_ATTACH => plugin::attach(module),
        // At process exit the other threads are already gone, maybe with a lock held, so only a real unload cleans up.
        PROCESS_DETACH if reserved.is_null() => plugin::detach(module),
        _ => {}
    }
    1
}

/// The data stays usable after a panic, so poisoning is ignored.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
