//! The console window, hidden when it is only in the way.
//!
//! This binary is a console program so that `hushmic doctor`, `hushmic clean`
//! and friends can print. Windows therefore opens a console for it, and a
//! double-clicked `hushmic.exe` would show that black window next to the real
//! one. When the process owns the console outright (it was started from
//! Explorer, not from `cmd`), hiding it leaves just the app. A console shared
//! with a shell is left alone: hiding that would hide the user's terminal.

#![allow(unsafe_code)]

use std::ffi::c_void;

#[link(name = "kernel32")]
extern "system" {
    fn GetConsoleWindow() -> *mut c_void;
    fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn ShowWindow(window: *mut c_void, command: i32) -> i32;
}

/// `SW_HIDE`.
const SW_HIDE: i32 = 0;

/// Hide the console window if this process is its only user.
pub fn hide_own() {
    // SAFETY: both calls are documented to take a buffer and its length; the
    // buffer outlives the call, and a null window handle is checked before it
    // is used.
    unsafe {
        let window = GetConsoleWindow();
        if window.is_null() {
            return;
        }
        let mut owners = [0u32; 4];
        let count = GetConsoleProcessList(owners.as_mut_ptr(), owners.len() as u32);
        // `count` is the number of processes; more than the four asked for is
        // reported as a larger number, which also means "not just us".
        if count == 1 {
            ShowWindow(window, SW_HIDE);
        }
    }
}
