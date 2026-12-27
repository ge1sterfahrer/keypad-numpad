//! `KeypadNumpad.log` beside the plugin. There are only a few lines, so each is written at once.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::ffi::{GetLocalTime, GetModuleFileNameW, Handle, SystemTime};
use crate::lock;

static FILE: Mutex<Option<File>> = Mutex::new(None);

/// Milliseconds since the plugin first asked, the clock of every line in the log.
pub fn now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub fn local_time() -> String {
    let mut t = SystemTime::default();
    // SAFETY: writes the struct it is given.
    unsafe { GetLocalTime(&mut t) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

pub fn open(module: Handle) -> io::Result<()> {
    let path = path_beside(module).ok_or(io::ErrorKind::NotFound)?;
    *lock(&FILE) = Some(OpenOptions::new().create(true).append(true).open(path)?);
    Ok(())
}

pub fn line(text: &str) {
    if let Some(file) = lock(&FILE).as_mut() {
        // Nothing can be done about a full disk here.
        let _ = file.write_all(format!("[{}] {text}\n", now()).as_bytes());
    }
}

pub fn close() {
    *lock(&FILE) = None;
}

/// ViceHook runs a copy of the plugin but lets this name its file in the mods folder.
fn path_beside(module: Handle) -> Option<PathBuf> {
    let mut name = vec![0u16; 4096];
    // SAFETY: the size is the buffer's.
    let len = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
    if len == 0 || len == name.len() {
        return None;
    }
    Some(PathBuf::from(String::from_utf16(&name[..len]).ok()?).with_file_name("KeypadNumpad.log"))
}
