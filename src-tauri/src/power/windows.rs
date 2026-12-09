//! A hidden top-level window on its own thread receives WM_POWERBROADCAST
//! (including Modern Standby, via RegisterSuspendResumeNotification) and
//! WM_QUERYENDSESSION / WM_ENDSESSION.

use super::{Handler, PowerEvent};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::core::GUID;
use windows_sys::Win32::System::Power::{
    RegisterPowerSettingNotification, RegisterSuspendResumeNotification, POWERBROADCAST_SETTING,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const GUID_CONSOLE_DISPLAY_STATE: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

static HANDLER: OnceLock<Handler> = OnceLock::new();

pub fn start(handler: Handler) {
    if HANDLER.set(handler).is_err() {
        return;
    }
    std::thread::Builder::new()
        .name("power-events".into())
        .spawn(|| unsafe { run() })
        .ok();
}

unsafe fn run() {
    let class: Vec<u16> = "HueyRemotePowerWindow\0".encode_utf16().collect();
    let hinstance = GetModuleHandleW(std::ptr::null());
    let mut wc: WNDCLASSW = std::mem::zeroed();
    wc.lpfnWndProc = Some(wndproc);
    wc.hInstance = hinstance;
    wc.lpszClassName = class.as_ptr();
    RegisterClassW(&wc);

    // Top-level (not message-only) so it gets session-end broadcasts; never shown.
    let hwnd = CreateWindowExW(
        0,
        class.as_ptr(),
        class.as_ptr(),
        WS_OVERLAPPED,
        0,
        0,
        0,
        0,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        hinstance,
        std::ptr::null(),
    );
    if hwnd.is_null() {
        crate::settings::log("power: could not create notification window");
        return;
    }
    RegisterSuspendResumeNotification(hwnd, DEVICE_NOTIFY_WINDOW_HANDLE);
    // Screens on/off (including the display-off timeout); fires once right away with the current state.
    RegisterPowerSettingNotification(hwnd, &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);

    let mut msg: MSG = std::mem::zeroed();
    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

fn same_guid(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

fn fire(ev: PowerEvent) {
    if let Some(h) = HANDLER.get() {
        h(ev);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_POWERBROADCAST => {
            match wparam as u32 {
                PBT_APMSUSPEND => fire(PowerEvent::Sleep),
                // Sent on every resume (also unattended); PBT_APMRESUMESUSPEND would duplicate it.
                PBT_APMRESUMEAUTOMATIC => fire(PowerEvent::Wake),
                PBT_POWERSETTINGCHANGE if lparam != 0 => {
                    let setting = &*(lparam as *const POWERBROADCAST_SETTING);
                    if same_guid(&setting.PowerSetting, &GUID_CONSOLE_DISPLAY_STATE) && setting.DataLength >= 1 {
                        // 0 = off, 1 = on, 2 = dimmed (still showing a picture)
                        match setting.Data[0] {
                            0 => fire(PowerEvent::DisplayOff),
                            _ => fire(PowerEvent::DisplayOn),
                        }
                    }
                }
                _ => {}
            }
            1
        }
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            let ending = wparam != 0;
            let logoff_only = (lparam as u32 & ENDSESSION_LOGOFF) != 0;
            if ending && !logoff_only {
                fire(PowerEvent::Shutdown);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
