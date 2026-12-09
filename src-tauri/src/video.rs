//! Restarting this computer's video output, as re-plugging the HDMI cable would.
//!
//! Some GPUs (seen with an RTX 5080 through a Sync Box 8K) keep "outputting" after the
//! box or TV power-cycles while the HDMI link is actually dead. Re-applying the display
//! mode makes the driver re-train the link.

/// Whether this platform supports resetting the output.
pub const SUPPORTED: bool = cfg!(windows);

/// Step 1: re-apply the current mode (CDS_RESET). Usually invisible when it works.
/// Step 2 (`bounce`): switch to another refresh rate and back.
/// Returns how many displays were reset.
#[cfg(windows)]
pub fn reset_outputs(bounce: bool) -> usize {
    use windows_sys::Win32::Graphics::Gdi::*;

    const ENUM_CURRENT_SETTINGS: u32 = u32::MAX; // (DWORD)-1
    const ATTACHED_TO_DESKTOP: u32 = 0x1;

    let mut done = 0;
    for name in attached_displays(ATTACHED_TO_DESKTOP) {
        unsafe {
            let mut mode: DEVMODEW = std::mem::zeroed();
            mode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
            if EnumDisplaySettingsW(name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) == 0 {
                continue;
            }
            mode.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
            let apply = |m: &DEVMODEW, flags: u32| {
                ChangeDisplaySettingsExW(name.as_ptr(), m, std::ptr::null_mut(), flags, std::ptr::null())
            };
            let ok = if bounce {
                let mut other = mode;
                other.dmDisplayFrequency = if mode.dmDisplayFrequency == 60 { 30 } else { 60 };
                let first = apply(&other, 0);
                std::thread::sleep(std::time::Duration::from_secs(3));
                let second = apply(&mode, 0);
                crate::settings::log(format!(
                    "video: bounce {} via {} Hz: {first}/{second}",
                    mode.dmDisplayFrequency, other.dmDisplayFrequency
                ));
                second == DISP_CHANGE_SUCCESSFUL
            } else {
                let r = apply(&mode, CDS_RESET);
                crate::settings::log(format!("video: reset {}x{}@{}: {r}", mode.dmPelsWidth, mode.dmPelsHeight, mode.dmDisplayFrequency));
                r == DISP_CHANGE_SUCCESSFUL
            };
            if ok {
                done += 1;
            }
        }
    }
    done
}

#[cfg(windows)]
fn attached_displays(flag: u32) -> Vec<[u16; 32]> {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayDevicesW, DISPLAY_DEVICEW};
    let mut out = Vec::new();
    for i in 0.. {
        unsafe {
            let mut dd: DISPLAY_DEVICEW = std::mem::zeroed();
            dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(std::ptr::null(), i, &mut dd, 0) == 0 {
                break;
            }
            if dd.StateFlags & flag != 0 {
                out.push(dd.DeviceName);
            }
        }
    }
    out
}

#[cfg(not(windows))]
pub fn reset_outputs(_bounce: bool) -> usize {
    0
}
