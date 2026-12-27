//! The parts ViceHook calls: the script fiber and the keyboard handler.

use std::ffi::{CString, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use crate::driver::{Driver, Pulse, Typed};
use crate::ffi::{self, Handle};
use crate::grid::Button;
use crate::mem::Image;
use crate::{lock, log, watch};

const BUILD: u32 = 1_794_606_036;
const SET_CONTROL_VALUE_NEXT_FRAME: u64 = 0x045C_4FA1_175D_A798;

const VK_BACK: u32 = 0x08;
const VK_RETURN: u32 = 0x0D;
const VK_LEFT: u32 = 0x25;
const VK_DOWN: u32 = 0x28;
const VK_F8: u32 = 0x77;
const VK_GAMEPAD_A: u32 = 0xC3;
const VK_GAMEPAD_UP: u32 = 0xCB;
const VK_GAMEPAD_RIGHT: u32 = 0xCE;
/// The pad's d-pad, A and B.
const VH_BLOCK_PAD_NAV: u32 = 2;

static MODULE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// Whether digits go to a keypad at the moment.
static READY: AtomicBool = AtomicBool::new(false);
static KEYS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static LAST_PANIC: Mutex<Option<String>> = Mutex::new(None);

pub fn attach(module: Handle) {
    MODULE.store(module, Ordering::Release);
    log::now();
    std::panic::set_hook(Box::new(|info| {
        if let Ok(mut last) = LAST_PANIC.try_lock() {
            *last = Some(info.to_string());
        }
    }));
    // SAFETY: may be called from DllMain.
    unsafe { ffi::scriptRegister(module, script_main) };
}

pub fn detach(module: Handle) {
    // SAFETY: both may be called from DllMain.
    unsafe {
        ffi::keyboardHandlerUnregister(keyboard);
        ffi::scriptUnregister(module);
    }
    // The script ended at its last wait, where it holds no lock.
    let _ = catch_unwind(log::close);
}

/// What a virtual-key code means on a keypad.
fn typed(vk: u32) -> Option<Typed> {
    match vk {
        0x30..=0x39 => Button::digit((vk - 0x30) as u8).map(Typed::Button),
        0x60..=0x69 => Button::digit((vk - 0x60) as u8).map(Typed::Button),
        VK_BACK => Some(Typed::Reset),
        VK_RETURN | VK_LEFT..=VK_DOWN | VK_GAMEPAD_A | VK_GAMEPAD_UP..=VK_GAMEPAD_RIGHT => {
            Some(Typed::Manual)
        }
        _ => None,
    }
}

/// Whether the game doesn't get this key while a keypad is open.
fn is_ours(vk: u32) -> bool {
    matches!(typed(vk), Some(Typed::Button(_) | Typed::Reset))
}

extern "C" fn keyboard(vk: u32, _: u16, _: u8, _: i32, _: i32, was_down: i32, is_up: i32) {
    if was_down != 0 || is_up != 0 {
        return;
    }
    let wanted = if is_ours(vk) {
        READY.load(Ordering::Relaxed)
    } else {
        vk == VK_F8 || typed(vk).is_some()
    };
    if wanted {
        let _ = catch_unwind(|| lock(&KEYS).push(vk));
    }
}

extern "C" fn script_main() {
    let result = catch_unwind(setup).unwrap_or_else(|_| Err("the setup panicked".into()));
    let running = result.is_ok();
    let _ = catch_unwind(|| match result {
        Ok(()) => log::line("ready"),
        Err(why) => {
            log::line(&format!("stays idle: {why}"));
            notify(&why);
        }
    });

    let mut driver = Driver::default();
    loop {
        if running && catch_unwind(AssertUnwindSafe(|| frame(&mut driver))).is_err() {
            // Without a known cursor it does nothing until the next move.
            driver = Driver::default();
        }
        // SAFETY: this is the script's own fiber, and no lock is held.
        unsafe { ffi::scriptWait(0) };
    }
}

fn setup() -> Result<(), String> {
    let module = MODULE.load(Ordering::Acquire);
    if let Err(e) = log::open(module) {
        notify(&format!("can't write KeypadNumpad.log: {e}"));
    }
    // SAFETY: plain getters.
    let (build, base) = unsafe { (ffi::getGameVersion(), ffi::getGameBase()) };
    log::line(&format!(
        "KeypadNumpad {}, {}, game build {build}",
        env!("CARGO_PKG_VERSION"),
        log::local_time()
    ));
    if build != BUILD {
        return Err(format!("game build {build} isn't supported, only {BUILD}"));
    }
    let image = Image::at(base as usize).ok_or("the game image wasn't found")?;
    // SAFETY: ViceHook has started, as this is a script fiber.
    if unsafe { ffi::nativeExists(SET_CONTROL_VALUE_NEXT_FRAME) } == 0 {
        return Err("the game has no SET_CONTROL_VALUE_NEXT_FRAME".into());
    }
    let native_watch = ffi::native_watch().ok_or("needs ViceHook 0.10.0 or newer")?;
    for id in watch::NATIVES {
        // SAFETY: on a script fiber; the watcher lives until ViceHook drops it before unloading the plugin.
        if unsafe { native_watch(id, watch::watcher) } == 0 {
            return Err(format!("can't watch the native 0x{id:016X}"));
        }
    }
    watch::start(image);
    // SAFETY: may be called from any thread.
    unsafe { ffi::keyboardHandlerRegister(keyboard) };
    Ok(())
}

fn frame(driver: &mut Driver) {
    let now = log::now();
    for signal in watch::take() {
        driver.signal(signal, now);
    }
    let keys = std::mem::take(&mut *lock(&KEYS));
    for vk in keys {
        if vk == VK_F8 {
            driver.toggle_test(now);
        } else if let Some(typed) = typed(vk) {
            driver.typed(typed, now);
        }
    }
    let pulse = driver.tick(now);

    let ready = driver.ready();
    READY.store(ready, Ordering::Relaxed);
    if ready {
        for vk in (0..=0xFF).filter(|&vk| is_ours(vk)) {
            // SAFETY: may be called from any thread.
            unsafe { ffi::blockGameKey(vk as i32) };
        }
    }
    if let Some(pulse) = pulse {
        if pulse.press {
            for vk in (VK_LEFT..=VK_DOWN).chain([VK_RETURN]) {
                // SAFETY: may be called from any thread.
                unsafe { ffi::blockGameKey(vk as i32) };
            }
            // SAFETY: as above.
            unsafe { ffi::blockGameInput(VH_BLOCK_PAD_NAV) };
        }
        if !send(pulse) {
            driver.refused();
        }
    }

    for note in driver.take_notes() {
        log::line(&note.text);
        if note.show {
            notify(&note.text);
        }
    }
    let panic = lock(&LAST_PANIC).take();
    if let Some(text) = panic {
        log::line(&format!("PANIC {text}"));
    }
}

/// Returns whether the game took it.
fn send(pulse: Pulse) -> bool {
    // SAFETY: on the script fiber, with the three arguments the native takes.
    unsafe {
        ffi::nativeInit(SET_CONTROL_VALUE_NEXT_FRAME);
        ffi::nativePush64(pulse.pad.into());
        ffi::nativePush64(pulse.control.into());
        ffi::nativePush64(pulse.value.to_bits().into());
        let result = ffi::nativeCall();
        !result.is_null() && *result as u32 != 0
    }
}

fn notify(text: &str) {
    let text = CString::new(format!("KeypadNumpad: {text}")).unwrap_or_default();
    // SAFETY: a null-terminated string.
    unsafe { ffi::showNotification(text.as_ptr()) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_mean_what_they_say() {
        for d in 0..=9 {
            let digit = Button::digit(d).map(Typed::Button);
            assert_eq!(typed(u32::from(b'0' + d)), digit);
            assert_eq!(typed(0x60 + u32::from(d)), digit, "numpad");
        }
        assert_eq!(typed(0x08), Some(Typed::Reset), "Backspace");
        // The arrows, Enter, and the pad's d-pad and A.
        for vk in [0x25, 0x26, 0x27, 0x28, 0x0D, 0xCB, 0xCC, 0xCD, 0xCE, 0xC3] {
            assert_eq!(typed(vk), Some(Typed::Manual), "0x{vk:X}");
        }
        for vk in [0x2F, 0x3A, 0x5F, 0x6A, 0x0C, 0x24, VK_F8] {
            assert_eq!(typed(vk), None, "0x{vk:X}");
        }
        assert_eq!((0..0x200).filter(|&vk| is_ours(vk)).count(), 21);
    }

    #[test]
    fn keeps_first_presses_and_digits_only_with_a_keypad() {
        let press = |vk| keyboard(vk, 1, 0, 0, 0, 0, 0);
        press(0x35);
        press(0x25);
        READY.store(true, Ordering::Relaxed);
        press(0x36);
        press(0x41);
        press(VK_F8);
        keyboard(0x37, 1, 0, 0, 0, 1, 0);
        keyboard(0x37, 1, 0, 0, 0, 1, 1);
        assert_eq!(*lock(&KEYS), [0x25, 0x36, VK_F8]);
    }
}
