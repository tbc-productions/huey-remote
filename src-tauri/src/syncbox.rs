//! Minimal client for the Philips Hue Play HDMI Sync Box local REST API (v1).
//! The box serves HTTPS with a self-signed certificate on the LAN, so certificate
//! checks are disabled for these requests only.

use crate::i18n::{t, tf};
use base64::Engine;
use reqwest::{header, Client, StatusCode};
use serde::Serialize;
use serde_json::{json, Value};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The box takes 3-5 s to set up each new HTTPS connection, and queues parallel
/// ones, but answers in ~0.1 s over a connection that is already open. So every
/// request shares one client (one pooled keep-alive connection) and requests are
/// sent one at a time.
fn shared_client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true)
            .connect_timeout(Duration::from_secs(15))
            .pool_max_idle_per_host(1)
            .pool_idle_timeout(Duration::from_secs(300))
            .tcp_keepalive(Duration::from_secs(30))
            .build()
            .expect("HTTP client")
    })
}

fn one_at_a_time() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Extra time allowed on top of a request's own timeout when a new connection
/// has to be set up first.
const HANDSHAKE_ALLOWANCE: Duration = Duration::from_secs(12);

pub const INPUTS: [&str; 4] = ["input1", "input2", "input3", "input4"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub host: String,
    pub name: String,
    pub unique_id: String,
    pub device_type: String,
    pub firmware: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputInfo {
    pub id: String,
    pub name: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoxStatus {
    pub name: String,
    pub mode: String,
    pub last_sync_mode: String,
    pub hdmi_source: String,
    pub hdmi_active: bool,
    pub sync_active: bool,
    pub brightness: i64,
    /// e.g. "3840 x 2160 @ 60000 - SDR"; "0 x 0 @ 0" when no picture comes in.
    pub content_specs: String,
    pub has_video: bool,
    pub inputs: Vec<InputInfo>,
}

impl BoxStatus {
    /// Someone is watching another device: the box is awake, on an input other
    /// than `pc`, and gets a picture from it. A sleeping device on that input
    /// doesn't count.
    pub fn other_input_on_screen(&self, pc: &str) -> bool {
        self.hdmi_active && self.mode != "powersave" && self.hdmi_source != pc && self.has_video
    }

    /// The `PUT /execution` fields that wake the box, and with HDMI-CEC the TV.
    /// `hdmiActive: true` alone doesn't bring the box out of powersave: leaving
    /// powersave takes a mode change.
    pub fn power_on_fields(&self) -> serde_json::Map<String, Value> {
        let mut f = serde_json::Map::new();
        if self.mode == "powersave" {
            f.insert("mode".into(), json!("passthrough"));
        } else {
            f.insert("hdmiActive".into(), json!(true));
        }
        f
    }
}

pub struct SyncBox {
    http: &'static Client,
    auth: Option<header::HeaderValue>,
    timeout: Duration,
    base: String,
    host: String,
}

impl SyncBox {
    pub fn new(host: &str, token: Option<&str>, timeout: Duration) -> Result<Self, String> {
        let host = host.trim().to_string();
        let authority = match host.parse::<IpAddr>() {
            Ok(IpAddr::V6(v6)) => format!("[{v6}]"),
            _ => host.clone(),
        };
        let auth = match token.filter(|t| !t.is_empty()) {
            Some(t) => Some(header::HeaderValue::from_str(&format!("Bearer {t}")).map_err(|e| e.to_string())?),
            None => None,
        };
        Ok(Self { http: shared_client(), auth, timeout, base: format!("https://{authority}/api/v1/"), host })
    }

    /// Sends one request (never two at once) and reads its JSON reply.
    async fn send(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
        self.send_once(method, path, body).await.map_err(|e| e.0)
    }

    /// Like `send`, but also says whether the failure was the network (worth a retry).
    async fn send_once(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Value, (String, bool)> {
        let _turn = one_at_a_time().lock().await;
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.base))
            .timeout(self.timeout + HANDSHAKE_ALLOWANCE);
        if let Some(a) = &self.auth {
            req = req.header(header::AUTHORIZATION, a.clone());
        }
        if let Some(b) = body {
            req = req.json(b);
        }
        let resp = req.send().await.map_err(|e| (net_err(e), true))?;
        read_json(resp).await.map_err(|e| (e, false))
    }

    /// GETs are safe to repeat, so a dropped connection gets one more try.
    async fn get(&self, path: &str) -> Result<Value, String> {
        match self.send_once(reqwest::Method::GET, path, None).await {
            Err((_, true)) => self.send(reqwest::Method::GET, path, None).await,
            other => other.map_err(|e| e.0),
        }
    }

    /// `GET /device` – needs no token; used to identify a box.
    pub async fn device(&self) -> Result<DeviceInfo, String> {
        let v = self.get("device").await?;
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        Ok(DeviceInfo {
            host: self.host.clone(),
            name: Some(s("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| "Hue Sync Box".into()),
            unique_id: s("uniqueId"),
            device_type: s("deviceType"),
            firmware: s("firmwareVersion"),
        })
    }

    /// `POST /registrations` until the user holds the button on the box
    /// (until the LED blinks green), then returns the access token.
    pub async fn register(&self, instance: &str, wait: Duration, cancel: &AtomicBool) -> Result<String, String> {
        // The box rejects anything but a 32-byte secret with code 15 "Invalid Value".
        let mut secret = [0u8; 32];
        getrandom::getrandom(&mut secret).map_err(|e| e.to_string())?;
        let body = json!({
            "appName": "Huey Remote",
            "appSecret": base64::engine::general_purpose::STANDARD.encode(secret),
            "instanceName": instance,
        });
        let deadline = Instant::now() + wait;
        let mut last = t("error.noResponse");
        while Instant::now() < deadline {
            if cancel.load(Ordering::SeqCst) {
                return Err(t("error.pairCancelled"));
            }
            let attempt = {
                let _turn = one_at_a_time().lock().await;
                self.http
                    .post(format!("{}registrations", self.base))
                    .timeout(self.timeout + HANDSHAKE_ALLOWANCE)
                    .json(&body)
                    .send()
                    .await
            };
            match attempt {
                Ok(resp) => {
                    let status = resp.status();
                    let text = resp.text().await.unwrap_or_default();
                    if status.is_success() {
                        if let Some(t) = serde_json::from_str::<Value>(&text)
                            .ok()
                            .and_then(|v| v.get("accessToken").and_then(Value::as_str).map(String::from))
                        {
                            return Ok(t);
                        }
                    }
                    // Code 16 "Invalid State" = button not pressed yet; keep waiting.
                    // Anything else means the request itself is wrong: stop now.
                    let body = serde_json::from_str::<Value>(&text).ok();
                    let code = body.as_ref().and_then(|v| v.get("code")).and_then(Value::as_i64);
                    if code != Some(16) {
                        let msg = body
                            .as_ref()
                            .and_then(|v| v.get("message").and_then(Value::as_str).map(String::from))
                            .unwrap_or(text);
                        return Err(tf("error.pairRefused", &[("code", &status.as_u16().to_string()), ("message", &msg)]));
                    }
                    last = t("error.pairWaiting");
                }
                Err(e) => last = net_err(e),
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        Err(tf("error.pairTimeout", &[("detail", &last)]))
    }

    /// `GET /` – the whole state; summarised.
    pub async fn status(&self) -> Result<BoxStatus, String> {
        Ok(parse_status(&self.get("").await?))
    }

    /// `PUT /execution`
    pub async fn execute(&self, fields: Value) -> Result<(), String> {
        self.send(reqwest::Method::PUT, "execution", Some(&fields)).await.map(|_| ())
    }

    pub async fn switch_input(&self, input: &str) -> Result<(), String> {
        self.execute(json!({ "hdmiSource": input })).await
    }

    /// Wakes the box from powersave; with HDMI-CEC the TV powers on too.
    pub async fn power_on(&self) -> Result<(), String> {
        let fields = self.status().await?.power_on_fields();
        self.execute(Value::Object(fields)).await
    }

    /// Puts the box in powersave; with HDMI-CEC the TV goes to standby too.
    pub async fn power_off(&self) -> Result<(), String> {
        self.execute(json!({ "mode": "powersave" })).await
    }
}

/// Summarises the box's `GET /api/v1` reply.
pub fn parse_status(v: &Value) -> BoxStatus {
    let ex = &v["execution"];
    let hdmi = &v["hdmi"];
    let str_at = |n: &Value, k: &str| n.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let content_specs = str_at(hdmi, "contentSpecs");
    let has_video = !content_specs.is_empty() && !content_specs.starts_with("0 x 0");
    BoxStatus {
        name: str_at(&v["device"], "name"),
        mode: str_at(ex, "mode"),
        last_sync_mode: str_at(ex, "lastSyncMode"),
        hdmi_source: str_at(ex, "hdmiSource"),
        hdmi_active: ex.get("hdmiActive").and_then(Value::as_bool).unwrap_or(false),
        sync_active: ex.get("syncActive").and_then(Value::as_bool).unwrap_or(false),
        brightness: ex.get("brightness").and_then(Value::as_i64).unwrap_or(0),
        content_specs,
        has_video,
        inputs: INPUTS
            .iter()
            .map(|id| InputInfo {
                id: id.to_string(),
                name: str_at(&hdmi[*id], "name"),
                status: str_at(&hdmi[*id], "status"),
            })
            .collect(),
    }
}

async fn read_json(resp: reqwest::Response) -> Result<Value, String> {
    let status = resp.status();
    let text = resp.text().await.map_err(net_err)?;
    if status == StatusCode::UNAUTHORIZED {
        return Err(t("error.unauthorized"));
    }
    if !status.is_success() {
        let msg = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("message").and_then(Value::as_str).map(String::from))
            .unwrap_or(text);
        return Err(tf("error.box", &[("code", &status.as_u16().to_string()), ("message", &msg)]));
    }
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn net_err(e: reqwest::Error) -> String {
    if e.is_timeout() {
        t("error.timeout")
    } else if e.is_connect() {
        t("error.unreachable")
    } else {
        e.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_status, BoxStatus};
    use serde_json::{json, Value};

    /// A saved reply from tests/fixtures (a real 8K box's, trimmed).
    fn fixture(name: &str) -> BoxStatus {
        let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        parse_status(&v)
    }

    #[test]
    fn reads_a_real_reply() {
        let st = fixture("other-on-screen");
        assert_eq!(st.name, "Sync Box");
        assert_eq!(st.mode, "passthrough");
        assert_eq!(st.last_sync_mode, "video");
        assert_eq!(st.hdmi_source, "input1");
        assert!(st.hdmi_active && !st.sync_active);
        assert_eq!(st.brightness, 38);
        assert_eq!(st.content_specs, "3840 x 2160 @ 60000 - SDR");
        assert!(st.has_video);
        let inputs: Vec<_> = st.inputs.iter().map(|i| (i.id.as_str(), i.name.as_str(), i.status.as_str())).collect();
        assert_eq!(
            inputs,
            [
                ("input1", "Apple TV", "linked"),
                ("input2", "Nintendo Switch 2", "unplugged"),
                ("input3", "PC", "plugged"),
                ("input4", "HDMI 4", "unplugged"),
            ]
        );
    }

    #[test]
    fn reads_each_state() {
        let pc = fixture("pc-on-screen");
        assert_eq!((pc.hdmi_source.as_str(), pc.mode.as_str(), pc.sync_active, pc.has_video), ("input3", "game", true, true));
        let off = fixture("standby");
        assert_eq!((off.mode.as_str(), off.hdmi_active, off.has_video), ("powersave", false, false));
        let asleep = fixture("other-no-signal");
        assert_eq!((asleep.hdmi_source.as_str(), asleep.hdmi_active, asleep.has_video), ("input1", true, false));
    }

    #[test]
    fn missing_or_odd_fields_read_as_empty() {
        let st = parse_status(&json!({}));
        assert_eq!((st.mode.as_str(), st.hdmi_source.as_str(), st.hdmi_active, st.has_video), ("", "", false, false));
        assert_eq!(st.inputs.len(), 4);
        let st = parse_status(&json!({ "execution": { "hdmiActive": "yes", "brightness": "high" }, "hdmi": { "contentSpecs": "" } }));
        assert!(!st.hdmi_active && !st.has_video);
        assert_eq!(st.brightness, 0);
    }

    fn status(source: &str, active: bool, mode: &str, video: bool) -> BoxStatus {
        BoxStatus {
            name: String::new(),
            mode: mode.into(),
            last_sync_mode: String::new(),
            hdmi_source: source.into(),
            hdmi_active: active,
            sync_active: false,
            brightness: 100,
            content_specs: String::new(),
            has_video: video,
            inputs: Vec::new(),
        }
    }

    #[test]
    fn another_device_on_screen_only_when_watching_it() {
        // Apple TV on HDMI 1, picture coming in: leave it alone.
        assert!(status("input1", true, "video", true).other_input_on_screen("input3"));
        // The PC itself is on screen.
        assert!(!status("input3", true, "video", true).other_input_on_screen("input3"));
        // TV off (box in powersave) or box inactive.
        assert!(!status("input1", true, "powersave", true).other_input_on_screen("input3"));
        assert!(!status("input1", false, "passthrough", true).other_input_on_screen("input3"));
        // Other input selected, but its device is asleep (no picture).
        assert!(!status("input1", true, "passthrough", false).other_input_on_screen("input3"));
    }
}
