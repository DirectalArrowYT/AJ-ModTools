//! A tiny log file next to the game exe (`HeroGame/Binaries/Win64/example.log`).
//!
//! The file is created fresh on each launch. Every line gets a timestamp in seconds since the mod loaded.
//! Log every patch result, also the ones that were NOT applied. After a game update you see at once what broke.

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::Instant;

/// Name of the log file. Change it when you rename the mod.
pub const LOG_NAME: &str = "example.log";

static FILE: Mutex<Option<File>> = Mutex::new(None);
static START: OnceLock<Instant> = OnceLock::new();

/// The folder that holds the game exe (`.../HeroGame/Binaries/Win64`).
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Create (or truncate) the log file. Call it once, from the init thread, not from `DllMain`.
pub fn open() {
    START.get_or_init(Instant::now);
    if let Ok(mut f) = FILE.lock() {
        *f = File::create(exe_dir().join(LOG_NAME)).ok();
    }
}

/// Write one line. Safe to call from any thread. Does nothing if the file could not be opened.
pub fn line(s: &str) {
    let t = START.get_or_init(Instant::now).elapsed().as_secs_f32();
    if let Ok(mut f) = FILE.lock() {
        if let Some(f) = f.as_mut() {
            let _ = writeln!(f, "[{t:9.3}] {s}");
            let _ = f.flush();
        }
    }
}

/// Like [`line`], but gives up instead of waiting if another thread holds the log. For the crash handler:
/// it may run while this same thread is inside [`line`].
pub fn try_line(s: &str) {
    let t = START.get_or_init(Instant::now).elapsed().as_secs_f32();
    if let Ok(mut f) = FILE.try_lock() {
        if let Some(f) = f.as_mut() {
            let _ = writeln!(f, "[{t:9.3}] {s}");
            let _ = f.flush();
        }
    }
}

/// `log!("x = {}", x)` writes a formatted line.
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log::line(&format!($($arg)*)) };
}
