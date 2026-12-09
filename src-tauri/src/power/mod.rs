//! OS power notifications: sleep, wake and shutdown.
//!
//! `Sleep` and `Shutdown` handlers run synchronously on the notifying thread so the
//! OS waits (briefly) for the request to the Sync Box to go out before powering down.

use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    Sleep,
    Wake,
    Shutdown,
    /// The OS turned the screens on / off (Windows only).
    DisplayOn,
    DisplayOff,
}

pub type Handler = Arc<dyn Fn(PowerEvent) + Send + Sync + 'static>;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// Start listening. On macOS this must be called on the main thread.
pub fn start(handler: Handler) {
    #[cfg(windows)]
    windows::start(handler);
    #[cfg(target_os = "macos")]
    macos::start(handler);
    #[cfg(target_os = "linux")]
    linux::start(handler);
}
