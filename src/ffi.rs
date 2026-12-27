use std::ffi::{c_char, c_void};

pub type Handle = *mut c_void;
pub type ScriptMain = extern "C" fn();
pub type KeyboardHandler = extern "C" fn(u32, u16, u8, i32, i32, i32, i32);
pub type NativeWatcher = extern "C" fn(u64, *const u64, i32, *const u64);
pub type NativeWatch = unsafe extern "C" fn(u64, NativeWatcher) -> i32;

#[repr(C)]
#[derive(Default)]
pub struct SystemTime {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetCurrentProcess() -> Handle;
    pub fn GetLocalTime(out: *mut SystemTime);
    pub fn GetModuleFileNameW(module: Handle, out: *mut u16, size: u32) -> u32;
    pub fn GetModuleHandleW(name: *const u16) -> Handle;
    pub fn GetProcAddress(module: Handle, name: *const c_char) -> *const c_void;
    pub fn ReadProcessMemory(
        process: Handle,
        address: *const c_void,
        buffer: *mut c_void,
        size: usize,
        read: *mut usize,
    ) -> i32;
}

#[cfg(not(test))]
#[link(name = "ViceHook", kind = "raw-dylib")]
unsafe extern "C" {
    pub fn scriptRegister(module: Handle, main: ScriptMain);
    pub fn scriptUnregister(module: Handle);
    pub fn scriptWait(ms: u32);
    pub fn nativeInit(id: u64);
    pub fn nativePush64(cell: u64);
    pub fn nativeCall() -> *mut u64;
    pub fn nativeExists(id: u64) -> i32;
    pub fn blockGameKey(vk: i32);
    pub fn blockGameInput(what: u32);
    pub fn keyboardHandlerRegister(handler: KeyboardHandler);
    pub fn keyboardHandlerUnregister(handler: KeyboardHandler);
    pub fn showNotification(utf8: *const c_char);
    pub fn getGameVersion() -> u32;
    pub fn getGameBase() -> Handle;
}

/// `nativeWatch` came with ViceHook 0.10.0. Importing it would make older ones refuse the whole plugin.
pub fn native_watch() -> Option<NativeWatch> {
    let name: Vec<u16> = "ViceHook.dll".encode_utf16().chain(Some(0)).collect();
    // SAFETY: both strings are null-terminated; the type is the export's documented signature.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return None;
        }
        let export = GetProcAddress(module, c"nativeWatch".as_ptr());
        (!export.is_null()).then(|| std::mem::transmute::<*const c_void, NativeWatch>(export))
    }
}

// The test executable must start without ViceHook.dll.
#[cfg(test)]
pub use stubs::*;

#[cfg(test)]
#[allow(non_snake_case)]
mod stubs {
    use super::*;

    pub unsafe fn scriptRegister(_: Handle, _: ScriptMain) {}
    pub unsafe fn scriptUnregister(_: Handle) {}
    pub unsafe fn scriptWait(_: u32) {}
    pub unsafe fn nativeInit(_: u64) {}
    pub unsafe fn nativePush64(_: u64) {}
    pub unsafe fn nativeCall() -> *mut u64 {
        std::ptr::null_mut()
    }
    pub unsafe fn nativeExists(_: u64) -> i32 {
        0
    }
    pub unsafe fn blockGameKey(_: i32) {}
    pub unsafe fn blockGameInput(_: u32) {}
    pub unsafe fn keyboardHandlerRegister(_: KeyboardHandler) {}
    pub unsafe fn keyboardHandlerUnregister(_: KeyboardHandler) {}
    pub unsafe fn showNotification(_: *const c_char) {}
    pub unsafe fn getGameVersion() -> u32 {
        0
    }
    pub unsafe fn getGameBase() -> Handle {
        std::ptr::null_mut()
    }
}
