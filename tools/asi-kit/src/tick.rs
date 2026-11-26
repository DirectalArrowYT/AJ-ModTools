//! Running code on the game thread.
//!
//! An ASI has no engine tick of its own. UE's main loop pumps Windows messages once per frame on the game
//! thread, through `PeekMessageW`. So we swap the exe's `PeekMessageW` import for our own function. It runs
//! our work, then calls the previous pointer (the real function, or another mod's hook: the chain stays
//! intact).
//!
//! The game thread is the thread that loaded the ASI: `dsound.dll` is a static import of the exe, so our
//! `DllMain` runs on the process's main thread, and UE uses the main thread as its game thread.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::BOOL;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

use crate::hook::hook_iat;

static GAME_THREAD: AtomicU32 = AtomicU32::new(0);
static ORIG_PEEK: AtomicUsize = AtomicUsize::new(0);
static IN_TICK: AtomicBool = AtomicBool::new(false);

type Job = Box<dyn FnOnce() + Send>;
static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());

struct Timer {
    every: Duration,
    last: Option<Instant>,
    f: fn(),
}
static TIMERS: Mutex<Vec<Timer>> = Mutex::new(Vec::new());

/// Remember the current thread as the game thread. Call from `DllMain`.
pub fn set_game_thread() {
    GAME_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
}

/// Are we on the game thread right now?
pub fn on_game_thread() -> bool {
    unsafe { GetCurrentThreadId() == GAME_THREAD.load(Ordering::Relaxed) }
}

/// Run `f` once on the game thread, at the next frame.
pub fn run_on_game_thread(f: impl FnOnce() + Send + 'static) {
    if let Ok(mut j) = JOBS.lock() {
        j.push(Box::new(f));
    }
}

/// Run `f` on the game thread about every `ms` milliseconds. Keep the work small: it runs inside a frame.
pub fn every(ms: u64, f: fn()) {
    if let Ok(mut t) = TIMERS.lock() {
        t.push(Timer { every: Duration::from_millis(ms), last: None, f });
    }
}

fn run_due() {
    let jobs: Vec<Job> = JOBS.lock().map(|mut j| std::mem::take(&mut *j)).unwrap_or_default();
    for job in jobs {
        job();
    }
    let now = Instant::now();
    let due: Vec<fn()> = match TIMERS.lock() {
        Ok(mut ts) => ts
            .iter_mut()
            .filter(|t| t.last.is_none_or(|l| now.duration_since(l) >= t.every))
            .map(|t| {
                t.last = Some(now);
                t.f
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    for f in due {
        f();
    }
}

type PeekMessageW = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32) -> BOOL;

unsafe extern "system" fn peek_hook(msg: *mut c_void, hwnd: *mut c_void, min: u32, max: u32, remove: u32) -> BOOL {
    // The guard stops re-entry, for example if our work opens a message box that pumps messages itself.
    if on_game_thread() && !IN_TICK.swap(true, Ordering::Acquire) {
        run_due();
        IN_TICK.store(false, Ordering::Release);
    }
    let orig: PeekMessageW = std::mem::transmute(ORIG_PEEK.load(Ordering::Relaxed));
    orig(msg, hwnd, min, max, remove)
}

/// Install the `PeekMessageW` hook. Safe to call from any thread (it swaps one pointer).
pub fn install() -> Result<(), String> {
    if ORIG_PEEK.load(Ordering::Relaxed) != 0 {
        return Ok(());
    }
    unsafe { hook_iat("user32.dll", "PeekMessageW", peek_hook as *const () as usize, &ORIG_PEEK) }
}
