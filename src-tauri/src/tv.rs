//! Controls the TV itself over the network, for what HDMI-CEC through the Sync
//! Box can't do (the box never sends the TV to standby).
//!
//! Finds TVs with SSDP, then talks each brand's own protocol:
//! - Sony Bravia: REST with a pre-shared key set on the TV (tested on an XR-55X90J).
//! - LG webOS: WebSocket; the TV asks to allow the app once. Untested.
//! - Samsung Tizen: WebSocket; the TV asks to allow the app once. Untested.
//! - Roku TV: ECP keypresses, no pairing. Untested.
//!
//! TVs that drop off the network in standby are woken with Wake-on-LAN.

use crate::settings::log;
use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Brand {
    Sony,
    Lg,
    Samsung,
    Roku,
}

impl Brand {
    /// Brands nobody has tried against a real TV yet.
    pub fn tested(self) -> bool {
        matches!(self, Brand::Sony)
    }
}

/// A TV Huey Remote has been connected to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TvConfig {
    pub brand: Brand,
    pub host: String,
    pub name: String,
    #[serde(default)]
    pub model: String,
    /// For Wake-on-LAN, read from the ARP table when connecting.
    #[serde(default)]
    pub mac: Option<String>,
    /// Sony: the pre-shared key. LG: the client key. Samsung: the token.
    #[serde(default)]
    pub key: Option<String>,
}

/// A TV found on the network, not connected yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundTv {
    pub brand: Brand,
    pub host: String,
    pub name: String,
    pub model: String,
    #[serde(default)]
    pub tested: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TvPower {
    On,
    Standby,
    /// Doesn't answer: off, or standby with its network off.
    Unreachable,
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .timeout(Duration::from_secs(5))
        .build()
        .expect("http client")
}

fn net_err(e: impl std::fmt::Display) -> String {
    crate::i18n::tf("error.tvUnreachable", &[("detail", &e.to_string())])
}

// ------------------------------------------------------------------ discovery

/// What each brand answers to an SSDP search.
const SEARCH_TARGETS: &[(&str, Brand)] = &[
    ("urn:schemas-sony-com:service:ScalarWebAPI:1", Brand::Sony),
    ("urn:lge-com:service:webos-second-screen:1", Brand::Lg),
    ("urn:samsung.com:device:RemoteControlReceiver:1", Brand::Samsung),
    ("roku:ecp", Brand::Roku),
];

/// Searches for `wait`, then reads each TV's description for its name and model.
pub async fn discover(wait: Duration) -> Result<Vec<FoundTv>, String> {
    let replies = tauri::async_runtime::spawn_blocking(move || ssdp_search(wait))
        .await
        .map_err(|e| e.to_string())??;
    let client = http();
    let lookups = replies.into_iter().map(|((brand, host), location)| {
        let client = client.clone();
        async move { describe(&client, brand, &host, &location).await }
    });
    let mut found: Vec<FoundTv> = futures::future::join_all(lookups).await;
    found.sort_by(|a, b| a.name.cmp(&b.name).then(a.host.cmp(&b.host)));
    log(format!(
        "tv discovery: {}",
        if found.is_empty() {
            "none".to_string()
        } else {
            found.iter().map(|f| format!("{:?} {} at {}", f.brand, f.model, f.host)).collect::<Vec<_>>().join(", ")
        }
    ));
    Ok(found)
}

/// (brand, host) → description URL.
fn ssdp_search(wait: Duration) -> Result<BTreeMap<(Brand, String), String>, String> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|e| e.to_string())?;
    let _ = sock.set_multicast_ttl_v4(2);
    sock.set_read_timeout(Some(Duration::from_millis(300))).map_err(|e| e.to_string())?;
    let dest: SocketAddr = "239.255.255.250:1900".parse().unwrap();
    for _ in 0..2 {
        for (st, _) in SEARCH_TARGETS {
            let msg = format!(
                "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n"
            );
            let _ = sock.send_to(msg.as_bytes(), dest);
        }
    }
    let mut out = BTreeMap::new();
    let mut buf = [0u8; 4096];
    let deadline = Instant::now() + wait;
    while Instant::now() < deadline {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        let text = String::from_utf8_lossy(&buf[..n]);
        if let Some((brand, location)) = parse_ssdp_reply(&text) {
            out.entry((brand, from.ip().to_string())).or_insert(location);
        }
    }
    Ok(out)
}

/// The brand and description URL from an SSDP reply, if it's a TV we know.
fn parse_ssdp_reply(text: &str) -> Option<(Brand, String)> {
    let mut st = None;
    let mut location = String::new();
    for line in text.lines().skip(1) {
        let Some((k, v)) = line.split_once(':') else { continue };
        match k.trim().to_ascii_uppercase().as_str() {
            "ST" => st = Some(v.trim().to_string()),
            "LOCATION" => location = v.trim().to_string(),
            _ => {}
        }
    }
    let st = st?;
    let brand = SEARCH_TARGETS.iter().find(|(t, _)| st.eq_ignore_ascii_case(t))?.1;
    Some((brand, location))
}

async fn describe(client: &reqwest::Client, brand: Brand, host: &str, location: &str) -> FoundTv {
    let xml = match brand {
        // Roku's own description is richer than the SSDP one.
        Brand::Roku => client.get(format!("http://{host}:8060/query/device-info")).send().await,
        _ => client.get(location).send().await,
    };
    let xml = match xml {
        Ok(r) => r.text().await.unwrap_or_default(),
        Err(_) => String::new(),
    };
    let tag = |names: &[&str]| names.iter().find_map(|n| xml_tag(&xml, n)).unwrap_or_default();
    let (name, model) = match brand {
        Brand::Roku => (tag(&["user-device-name", "friendly-device-name"]), tag(&["model-name"])),
        _ => (tag(&["friendlyName"]), tag(&["modelName"])),
    };
    FoundTv {
        brand,
        host: host.to_string(),
        name: if name.is_empty() { default_name(brand) } else { name },
        model,
        tested: brand.tested(),
    }
}

fn default_name(brand: Brand) -> String {
    match brand {
        Brand::Sony => "Sony TV",
        Brand::Lg => "LG TV",
        Brand::Samsung => "Samsung TV",
        Brand::Roku => "Roku TV",
    }
    .into()
}

/// The text of the first `<name>` element, ignoring any namespace prefix.
fn xml_tag(xml: &str, name: &str) -> Option<String> {
    let mut rest = xml;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let end = rest.find('>')?;
        let tag = &rest[..end];
        let local = tag.rsplit(':').next().unwrap_or(tag);
        if local == name {
            let body = &rest[end + 1..];
            let close = body.find("</")?;
            let text = body[..close].trim();
            return Some(
                text.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'"),
            )
            .filter(|s| !s.is_empty());
        }
        rest = &rest[end + 1..];
    }
    None
}

// ------------------------------------------------------------------ connecting

/// Sets up control of a found TV. `key` is Sony's pre-shared key; the other brands
/// show a prompt on the TV (LG, Samsung) or need nothing (Roku).
pub async fn connect(found: &FoundTv, key: Option<String>) -> Result<TvConfig, String> {
    let key = match found.brand {
        Brand::Sony => {
            let psk = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).ok_or_else(|| crate::i18n::t("error.tvNeedsKey"))?;
            sony_check_key(&found.host, &psk).await?;
            Some(psk)
        }
        Brand::Lg => Some(lg_register(&found.host, None).await?),
        Brand::Samsung => samsung_pair(&found.host).await?,
        Brand::Roku => {
            roku_get(&found.host, "/query/device-info").await?;
            None
        }
    };
    let mut cfg = TvConfig {
        brand: found.brand,
        host: found.host.clone(),
        name: found.name.clone(),
        model: found.model.clone(),
        mac: None,
        key,
    };
    cfg.mac = learn_mac(&cfg).await;
    Ok(cfg)
}

/// The TV's MAC for Wake-on-LAN: Sony says it; otherwise the ARP table, which
/// macOS may not let the app read.
pub async fn learn_mac(tv: &TvConfig) -> Option<String> {
    if tv.brand == Brand::Sony {
        if let Ok(info) = sony_call(&tv.host, tv.key.as_deref(), "system", "getSystemInformation", json!([])).await {
            if let Some(mac) = info[0]["macAddr"].as_str().and_then(find_mac) {
                return Some(mac);
            }
        }
    }
    let host = tv.host.clone();
    tauri::async_runtime::spawn_blocking(move || mac_for(&host)).await.ok().flatten()
}

// ------------------------------------------------------------------ power

pub async fn power_on(tv: &TvConfig) -> Result<(), String> {
    // Wake-on-LAN first: harmless if the TV is listening anyway, and the only way
    // in for TVs that turn their network off in standby.
    if let Some(mac) = &tv.mac {
        let _ = wake_on_lan(mac);
    }
    match tv.brand {
        Brand::Sony => retry_while_waking(tv, || sony_set_power(tv, true)).await,
        Brand::Roku => retry_while_waking(tv, || roku_post(&tv.host, "/keypress/PowerOn")).await,
        // LG and Samsung can't be told to turn on over the network; Wake-on-LAN
        // (sent above) is it. Don't report an error if there's no MAC either:
        // HDMI-CEC through the box may still do it.
        Brand::Lg | Brand::Samsung => Ok(()),
    }
}

/// A TV in deep standby takes a few seconds to answer after Wake-on-LAN: keep
/// trying for about 10 s while it doesn't answer at all. Other errors end it.
async fn retry_while_waking<F, Fut>(tv: &TvConfig, mut attempt: F) -> Result<(), String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match attempt().await {
            Err(_) if Instant::now() < deadline && power_status(tv).await == TvPower::Unreachable => {
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            r => return r,
        }
    }
}

pub async fn power_off(tv: &TvConfig) -> Result<(), String> {
    match tv.brand {
        Brand::Sony => sony_set_power(tv, false).await,
        Brand::Lg => lg_turn_off(tv).await,
        Brand::Samsung => {
            // KEY_POWER toggles: only press it when the TV is on.
            if power_status(tv).await == TvPower::On {
                samsung_key(tv, "KEY_POWER").await
            } else {
                Ok(())
            }
        }
        Brand::Roku => roku_post(&tv.host, "/keypress/PowerOff").await,
    }
}

pub async fn power_status(tv: &TvConfig) -> TvPower {
    match tv.brand {
        Brand::Sony => match sony_call(&tv.host, None, "system", "getPowerStatus", json!([])).await {
            Ok(r) if r[0]["status"] == "active" => TvPower::On,
            Ok(_) => TvPower::Standby,
            Err(_) => TvPower::Unreachable,
        },
        Brand::Roku => match roku_get(&tv.host, "/query/device-info").await {
            Ok(xml) if xml_tag(&xml, "power-mode").as_deref() == Some("PowerOn") => TvPower::On,
            Ok(_) => TvPower::Standby,
            Err(_) => TvPower::Unreachable,
        },
        Brand::Samsung => match http().get(format!("http://{}:8001/api/v2/", tv.host)).send().await {
            Ok(r) => match r.json::<Value>().await {
                Ok(v) if v["device"]["PowerState"].as_str().is_some_and(|s| s != "on") => TvPower::Standby,
                _ => TvPower::On,
            },
            Err(_) => TvPower::Unreachable,
        },
        // webOS only listens while on.
        Brand::Lg => {
            let host = tv.host.clone();
            let open = tauri::async_runtime::spawn_blocking(move || {
                [3001u16, 3000].iter().any(|p| {
                    let Ok(ip) = host.parse::<IpAddr>() else { return false };
                    std::net::TcpStream::connect_timeout(&SocketAddr::new(ip, *p), Duration::from_secs(2)).is_ok()
                })
            })
            .await
            .unwrap_or(false);
            if open {
                TvPower::On
            } else {
                TvPower::Unreachable
            }
        }
    }
}

// ------------------------------------------------------------------ Sony

/// `POST /sony/<service>`; returns `result`. With `psk`, authenticates.
async fn sony_call(host: &str, psk: Option<&str>, service: &str, method: &str, params: Value) -> Result<Value, String> {
    let mut req = http()
        .post(format!("http://{host}/sony/{service}"))
        .json(&json!({ "method": method, "id": 1, "params": params, "version": "1.0" }));
    if let Some(k) = psk {
        req = req.header("X-Auth-PSK", k);
    }
    let resp = req.send().await.map_err(net_err)?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if let Some(err) = body.get("error").and_then(Value::as_array) {
        let code = err.first().and_then(Value::as_i64).unwrap_or(0);
        // 403 / 40101-40104: the key is wrong, or IP control is off.
        return Err(if code == 403 || (40100..40200).contains(&code) || status == 403 {
            crate::i18n::t("error.tvSonyKey")
        } else {
            crate::i18n::tf("error.tv", &[("detail", &format!("{code} {}", err.get(1).and_then(Value::as_str).unwrap_or("")))])
        });
    }
    if status == 403 {
        return Err(crate::i18n::t("error.tvSonyKey"));
    }
    Ok(body.get("result").cloned().unwrap_or(Value::Null))
}

/// A call that needs the key, so a wrong key fails here rather than at shutdown.
async fn sony_check_key(host: &str, psk: &str) -> Result<(), String> {
    sony_call(host, Some(psk), "system", "getSystemInformation", json!([])).await.map(|_| ())
}

async fn sony_set_power(tv: &TvConfig, on: bool) -> Result<(), String> {
    sony_call(&tv.host, tv.key.as_deref(), "system", "setPowerStatus", json!([{ "status": on }]))
        .await
        .map(|_| ())
}

// ------------------------------------------------------------------ Roku

async fn roku_get(host: &str, path: &str) -> Result<String, String> {
    let r = http().get(format!("http://{host}:8060{path}")).send().await.map_err(net_err)?;
    r.text().await.map_err(net_err)
}

async fn roku_post(host: &str, path: &str) -> Result<(), String> {
    let r = http().post(format!("http://{host}:8060{path}")).send().await.map_err(net_err)?;
    if r.status().is_success() {
        Ok(())
    } else {
        // 403: "Control by mobile apps" is off on the Roku.
        Err(crate::i18n::tf("error.tv", &[("detail", &format!("HTTP {}", r.status().as_u16()))]))
    }
}

// ------------------------------------------------------------------ WebSockets (LG, Samsung)

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Opens the first URL that answers. TVs use self-signed certificates.
async fn ws_connect(urls: &[String]) -> Result<Ws, String> {
    let tls = native_tls::TlsConnector::builder()
        .danger_accept_invalid_certs(true)
        .danger_accept_invalid_hostnames(true)
        .build()
        .map_err(|e| e.to_string())?;
    let mut last = String::new();
    for url in urls {
        let attempt = tokio::time::timeout(
            Duration::from_secs(5),
            tokio_tungstenite::connect_async_tls_with_config(
                url.as_str(),
                None,
                false,
                Some(tokio_tungstenite::Connector::NativeTls(tls.clone())),
            ),
        )
        .await;
        match attempt {
            Ok(Ok((ws, _))) => return Ok(ws),
            Ok(Err(e)) => last = e.to_string(),
            Err(_) => last = "timeout".into(),
        }
    }
    Err(net_err(last))
}

/// Waits up to `wait` for a JSON message that `pick` accepts.
async fn ws_wait<T>(ws: &mut Ws, wait: Duration, mut pick: impl FnMut(&Value) -> Option<Result<T, String>>) -> Result<T, String> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let msg = tokio::time::timeout_at(deadline, ws.next())
            .await
            .map_err(|_| crate::i18n::t("error.tvNoAnswer"))?;
        match msg {
            Some(Ok(Message::Text(t))) => {
                if let Ok(v) = serde_json::from_str::<Value>(t.as_ref()) {
                    if let Some(r) = pick(&v) {
                        return r;
                    }
                }
            }
            Some(Ok(_)) => {}
            Some(Err(e)) => return Err(net_err(e)),
            None => return Err(net_err("connection closed")),
        }
    }
}

// ------------------------------------------------------------------ LG

fn lg_urls(host: &str) -> Vec<String> {
    // webOS 6+ only takes the secure port.
    vec![format!("wss://{host}:3001/"), format!("ws://{host}:3000/")]
}

/// Registers with the TV and returns the client key. Without a key the TV shows
/// a prompt; give the user time to accept it.
async fn lg_register(host: &str, key: Option<&str>) -> Result<String, String> {
    let mut ws = ws_connect(&lg_urls(host)).await?;
    lg_register_on(&mut ws, key).await
}

async fn lg_register_on(ws: &mut Ws, key: Option<&str>) -> Result<String, String> {
    let mut payload = json!({
        "forcePairing": false,
        "pairingType": "PROMPT",
        "manifest": {
            "manifestVersion": 1,
            "appVersion": "1.0",
            "permissions": ["CONTROL_POWER", "READ_POWER_STATE"],
        },
    });
    if let Some(k) = key {
        payload["client-key"] = json!(k);
    }
    let msg = json!({ "type": "register", "id": "register_0", "payload": payload });
    ws.send(Message::Text(msg.to_string().into())).await.map_err(net_err)?;
    ws_wait(ws, Duration::from_secs(60), |v| match v["type"].as_str() {
        Some("registered") => Some(
            v["payload"]["client-key"].as_str().map(String::from).ok_or_else(|| crate::i18n::t("error.tvRefused")),
        ),
        Some("error") => Some(Err(crate::i18n::t("error.tvRefused"))),
        _ => None, // "response" with pairingType PROMPT: still waiting for the user
    })
    .await
}

async fn lg_turn_off(tv: &TvConfig) -> Result<(), String> {
    let mut ws = ws_connect(&lg_urls(&tv.host)).await?;
    lg_register_on(&mut ws, tv.key.as_deref()).await?;
    let msg = json!({ "type": "request", "id": "off_1", "uri": "ssap://system/turnOff" });
    ws.send(Message::Text(msg.to_string().into())).await.map_err(net_err)?;
    let r = ws_wait(&mut ws, Duration::from_secs(5), |v| {
        (v["id"] == "off_1").then(|| {
            if v["type"] == "error" {
                Err(crate::i18n::tf("error.tv", &[("detail", v["error"].as_str().unwrap_or("turnOff"))]))
            } else {
                Ok(())
            }
        })
    })
    .await;
    let _ = ws.close(None).await;
    r
}

// ------------------------------------------------------------------ Samsung

fn samsung_urls(host: &str, token: Option<&str>) -> Vec<String> {
    use base64::Engine;
    let name = base64::engine::general_purpose::STANDARD.encode("Huey Remote");
    let tok = token.map(|t| format!("&token={t}")).unwrap_or_default();
    vec![
        format!("wss://{host}:8002/api/v2/channels/samsung.remote.control?name={name}{tok}"),
        format!("ws://{host}:8001/api/v2/channels/samsung.remote.control?name={name}"),
    ]
}

/// Connects, letting the TV show its "Allow" prompt; returns the token it hands
/// out (older models give none).
async fn samsung_pair(host: &str) -> Result<Option<String>, String> {
    let mut ws = ws_connect(&samsung_urls(host, None)).await?;
    let r = samsung_wait_connect(&mut ws).await;
    let _ = ws.close(None).await;
    r
}

async fn samsung_wait_connect(ws: &mut Ws) -> Result<Option<String>, String> {
    ws_wait(ws, Duration::from_secs(60), |v| match v["event"].as_str() {
        Some("ms.channel.connect") => Some(Ok(v["data"]["token"].as_str().map(String::from))),
        Some("ms.channel.unauthorized") => Some(Err(crate::i18n::t("error.tvRefused"))),
        _ => None,
    })
    .await
}

async fn samsung_key(tv: &TvConfig, key: &str) -> Result<(), String> {
    let mut ws = ws_connect(&samsung_urls(&tv.host, tv.key.as_deref())).await?;
    samsung_wait_connect(&mut ws).await?;
    let msg = json!({
        "method": "ms.remote.control",
        "params": { "Cmd": "Click", "DataOfCmd": key, "Option": "false", "TypeOfRemote": "SendRemoteKey" },
    });
    ws.send(Message::Text(msg.to_string().into())).await.map_err(net_err)?;
    // The TV doesn't acknowledge keys; give it a moment before closing.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let _ = ws.close(None).await;
    Ok(())
}

// ------------------------------------------------------------------ Wake-on-LAN

/// "aa:bb:cc:dd:ee:ff" → magic packet to the broadcast address.
pub fn wake_on_lan(mac: &str) -> Result<(), String> {
    let bytes = parse_mac(mac).ok_or_else(|| format!("bad MAC {mac}"))?;
    let mut packet = vec![0xffu8; 6];
    for _ in 0..16 {
        packet.extend_from_slice(&bytes);
    }
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|e| e.to_string())?;
    sock.set_broadcast(true).map_err(|e| e.to_string())?;
    for port in [9u16, 7] {
        sock.send_to(&packet, (Ipv4Addr::BROADCAST, port)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn parse_mac(mac: &str) -> Option<[u8; 6]> {
    let parts: Vec<u8> = mac
        .split([':', '-'])
        .map(|p| u8::from_str_radix(p, 16))
        .collect::<Result<_, _>>()
        .ok()?;
    parts.try_into().ok()
}

/// The TV's MAC from the ARP table (we've just talked to it, so it's there).
fn mac_for(host: &str) -> Option<String> {
    #[cfg(windows)]
    let out = {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("arp").args(["-a", host]).creation_flags(0x0800_0000).output().ok()?
    };
    #[cfg(windows)]
    return find_mac(&String::from_utf8_lossy(&out.stdout));
    // arp lives in /usr/sbin, often not on PATH; Linux may only have `ip`.
    #[cfg(not(windows))]
    {
        let tries: [(&str, &[&str]); 4] = [
            ("/usr/sbin/arp", &["-n", host]),
            ("/sbin/arp", &["-n", host]),
            ("arp", &["-n", host]),
            ("ip", &["neigh", "show", host]),
        ];
        tries.iter().find_map(|(cmd, args)| {
            let out = std::process::Command::new(cmd).args(*args).output().ok()?;
            find_mac(&String::from_utf8_lossy(&out.stdout))
        })
    }
}

/// The first MAC address in `arp` output, normalised to "aa:bb:cc:dd:ee:ff".
fn find_mac(text: &str) -> Option<String> {
    text.split_whitespace().find_map(|w| {
        let parts: Vec<&str> = w.split([':', '-']).collect();
        if parts.len() != 6 || !parts.iter().all(|p| (1..=2).contains(&p.len()) && p.chars().all(|c| c.is_ascii_hexdigit())) {
            return None;
        }
        Some(parts.iter().map(|p| format!("{:0>2}", p.to_ascii_lowercase())).collect::<Vec<_>>().join(":"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssdp_replies_name_the_brand() {
        let sony = "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nLOCATION: http://192.168.1.101:53681/sony/webapi/ssdp/dd.xml\r\nST: urn:schemas-sony-com:service:ScalarWebAPI:1\r\n\r\n";
        assert_eq!(
            parse_ssdp_reply(sony),
            Some((Brand::Sony, "http://192.168.1.101:53681/sony/webapi/ssdp/dd.xml".into()))
        );
        let roku = "HTTP/1.1 200 OK\r\nSt: roku:ecp\r\nLocation: http://192.168.1.50:8060/\r\n\r\n";
        assert_eq!(parse_ssdp_reply(roku), Some((Brand::Roku, "http://192.168.1.50:8060/".into())));
        let sonos = "HTTP/1.1 200 OK\r\nST: urn:schemas-upnp-org:device:ZonePlayer:1\r\nLOCATION: http://x/\r\n\r\n";
        assert_eq!(parse_ssdp_reply(sonos), None);
    }

    #[test]
    fn descriptions_give_name_and_model() {
        let xml = r#"<root><device><friendlyName>Lounge Room TV</friendlyName><manufacturer>Sony Corporation</manufacturer>
            <modelName>XR-55X90J</modelName><av:X_ScalarWebAPI_DeviceInfo><av:X_ScalarWebAPI_BaseURL>http://192.168.1.101/sony</av:X_ScalarWebAPI_BaseURL></av:X_ScalarWebAPI_DeviceInfo></device></root>"#;
        assert_eq!(xml_tag(xml, "friendlyName").as_deref(), Some("Lounge Room TV"));
        assert_eq!(xml_tag(xml, "modelName").as_deref(), Some("XR-55X90J"));
        assert_eq!(xml_tag(xml, "X_ScalarWebAPI_BaseURL").as_deref(), Some("http://192.168.1.101/sony"));
        assert_eq!(xml_tag(xml, "serialNumber"), None);
        let roku = "<device-info><user-device-name>Den &amp; Study</user-device-name><power-mode>DisplayOff</power-mode></device-info>";
        assert_eq!(xml_tag(roku, "user-device-name").as_deref(), Some("Den & Study"));
    }

    #[test]
    fn macs_come_from_arp_output_on_every_platform() {
        let mac = "? (192.168.1.101) at 4:5d:4b:a:12:ff on en0 ifscope [ethernet]";
        assert_eq!(find_mac(mac).as_deref(), Some("04:5d:4b:0a:12:ff"));
        let linux = "Address HWtype HWaddress Flags Mask Iface\n192.168.1.101 ether 04:5d:4b:0a:12:ff C wlan0";
        assert_eq!(find_mac(linux).as_deref(), Some("04:5d:4b:0a:12:ff"));
        let windows = "Interface: 192.168.1.20 --- 0x5\n  192.168.1.101   04-5d-4b-0a-12-ff     dynamic";
        assert_eq!(find_mac(windows).as_deref(), Some("04:5d:4b:0a:12:ff"));
        assert_eq!(find_mac("? (192.168.1.101) at (incomplete) on en0"), None);
    }

    #[test]
    fn wake_on_lan_needs_a_real_mac() {
        assert_eq!(parse_mac("04:5d:4b:0a:12:ff"), Some([0x04, 0x5d, 0x4b, 0x0a, 0x12, 0xff]));
        assert_eq!(parse_mac("04-5d-4b-0a-12-ff"), Some([0x04, 0x5d, 0x4b, 0x0a, 0x12, 0xff]));
        assert_eq!(parse_mac("04:5d:4b"), None);
        assert_eq!(parse_mac("zz:5d:4b:0a:12:ff"), None);
    }

    #[test]
    fn only_sony_is_marked_tested() {
        assert!(Brand::Sony.tested());
        assert!(!Brand::Lg.tested() && !Brand::Samsung.tested() && !Brand::Roku.tested());
    }
}
