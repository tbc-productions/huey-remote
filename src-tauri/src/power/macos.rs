//! NSWorkspace notifications: will-sleep, did-wake, will-power-off.

use super::{Handler, PowerEvent};
use block2::RcBlock;
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceWillPowerOffNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_foundation::NSNotification;
use std::ptr::NonNull;

pub fn start(handler: Handler) {
    unsafe {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        let subscriptions = [
            (NSWorkspaceWillSleepNotification, PowerEvent::Sleep),
            (NSWorkspaceDidWakeNotification, PowerEvent::Wake),
            (NSWorkspaceWillPowerOffNotification, PowerEvent::Shutdown),
        ];
        for (name, ev) in subscriptions {
            let h = handler.clone();
            let block = RcBlock::new(move |_n: NonNull<NSNotification>| h(ev));
            let observer = center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block);
            // Observe for the lifetime of the app.
            std::mem::forget(observer);
        }
    }
}
