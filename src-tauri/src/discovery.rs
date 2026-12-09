//! Finds Sync Boxes on the LAN via mDNS / Bonjour (`_huesync._tcp`).

use crate::syncbox::{DeviceInfo, SyncBox};
use crate::settings::log;
use mdns_sd::{DaemonEvent, ServiceDaemon, ServiceEvent};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

const SERVICE: &str = "_huesync._tcp.local.";

/// Browse for `duration`, then confirm each candidate by asking it for `/device`.
pub async fn discover(duration: Duration) -> Result<Vec<DeviceInfo>, String> {
    let hosts = tauri::async_runtime::spawn_blocking(move || browse(duration))
        .await
        .map_err(|e| e.to_string())??;

    let probes = hosts.into_iter().map(|host| async move {
        let client = SyncBox::new(&host, None, Duration::from_secs(4)).ok()?;
        client.device().await.ok()
    });
    let mut found: Vec<DeviceInfo> = futures::future::join_all(probes).await.into_iter().flatten().collect();
    found.sort_by(|a, b| a.name.cmp(&b.name).then(a.host.cmp(&b.host)));
    found.dedup_by(|a, b| !a.unique_id.is_empty() && a.unique_id == b.unique_id);
    Ok(found)
}

fn browse(duration: Duration) -> Result<BTreeSet<String>, String> {
    let mdns = ServiceDaemon::new().map_err(|e| format!("mDNS unavailable: {e}"))?;
    let monitor = mdns.monitor().ok();
    let rx = mdns.browse(SERVICE).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + duration;
    let mut hosts = BTreeSet::new();
    let (mut found, mut resolved) = (0, 0);
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(remaining) {
            Ok(ServiceEvent::ServiceFound(..)) => found += 1,
            Ok(ServiceEvent::ServiceResolved(info)) => {
                resolved += 1;
                // Prefer IPv4; fall back to whatever was advertised.
                let addrs: Vec<_> = info.get_addresses().iter().copied().collect();
                let pick = addrs.iter().find(|a| a.is_ipv4()).or(addrs.first());
                if let Some(a) = pick {
                    hosts.insert(a.to_string());
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    // Daemon errors (e.g. a socket the OS refused) say why nothing came back.
    let errors: Vec<String> = monitor
        .map(|m| m.try_iter().filter_map(|e| match e {
            DaemonEvent::Error(e) => Some(e.to_string()),
            _ => None,
        }).collect())
        .unwrap_or_default();
    log(format!(
        "discovery: {found} found, {resolved} resolved, hosts {hosts:?}{}",
        if errors.is_empty() { String::new() } else { format!(", errors: {}", errors.join("; ")) }
    ));
    let _ = mdns.stop_browse(SERVICE);
    let _ = mdns.shutdown();
    Ok(hosts)
}
