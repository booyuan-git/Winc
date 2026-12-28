//! Lightweight Windows Spacebar quick-preview launcher for Winc.
//!
//! Listens for bare `Space` presses in File Explorer and on the Desktop using a
//! low-level keyboard hook (`WH_KEYBOARD_LL`), reads the selected file path via
//! COM `IShellWindows` without touching the clipboard, and launches
//! `winc.exe --preview "<file>"` in stateless mode.

#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(windows, allow(unsafe_code))]

#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    win::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("winc-peek is only supported on Windows.");
}
