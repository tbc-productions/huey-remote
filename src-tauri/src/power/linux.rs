//! systemd-logind: PrepareForSleep / PrepareForShutdown signals, with a "delay"
//! inhibitor lock so there is time to switch the TV off before the system goes down.

use super::{Handler, PowerEvent};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedFd;

pub fn start(handler: Handler) {
    std::thread::Builder::new()
        .name("power-events".into())
        .spawn(move || {
            if let Err(e) = run(handler) {
                crate::settings::log(format!("power: logind unavailable: {e}"));
            }
        })
        .ok();
}

fn run(handler: Handler) -> zbus::Result<()> {
    let conn = Connection::system()?;
    let proxy = Proxy::new(
        &conn,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let inhibit = || -> Option<OwnedFd> {
        proxy
            .call("Inhibit", &("sleep:shutdown", "Huey Remote", "Powering off the TV", "delay"))
            .map_err(|e| crate::settings::log(format!("power: inhibit failed: {e}")))
            .ok()
    };

    let mut lock = inhibit();
    for msg in proxy.receive_all_signals()? {
        let header = msg.header();
        let Some(member) = header.member() else { continue };
        let Ok(active) = msg.body().deserialize::<bool>() else { continue };
        match (member.as_str(), active) {
            ("PrepareForSleep", true) => {
                handler(PowerEvent::Sleep);
                lock.take(); // releasing the lock lets the system continue
            }
            ("PrepareForSleep", false) => {
                lock = inhibit();
                handler(PowerEvent::Wake);
            }
            ("PrepareForShutdown", true) => {
                handler(PowerEvent::Shutdown);
                lock.take();
            }
            ("PrepareForShutdown", false) => {
                // shutdown was cancelled
                if lock.is_none() {
                    lock = inhibit();
                }
            }
            _ => {}
        }
    }
    Ok(())
}
