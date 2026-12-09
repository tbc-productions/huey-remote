use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub host: Option<String>,
    pub token: Option<String>,
    pub device_name: Option<String>,
    pub device_id: Option<String>,
    pub pc_input: String,
    /// The user has said which input this PC is on (asked right after pairing).
    /// Settings saved before this was asked count as chosen.
    #[serde(default = "chosen")]
    pub pc_input_chosen: bool,
    pub switch_on_power_on: bool,
    pub tv_on_at_power_on: bool,
    pub tv_off_at_power_off: bool,
    /// Leave the box alone at power events while another input is on screen.
    pub respect_other_inputs: bool,
    /// Install new versions from GitHub by itself.
    pub auto_update: bool,
    /// Reset this PC's video output when the box gets no picture from it (Windows).
    pub fix_lost_video: bool,
    pub input_names: BTreeMap<String, String>,
    /// The TV, when controlled over the network as well as through the box.
    pub tv: Option<crate::tv::TvConfig>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            host: None,
            token: None,
            device_name: None,
            device_id: None,
            pc_input: "input1".into(),
            pc_input_chosen: true,
            switch_on_power_on: true,
            tv_on_at_power_on: true,
            tv_off_at_power_off: true,
            respect_other_inputs: true,
            auto_update: true,
            fix_lost_video: true,
            input_names: BTreeMap::new(),
            tv: None,
        }
    }
}

fn chosen() -> bool {
    true
}

impl Settings {
    pub fn is_paired(&self) -> bool {
        self.host.as_deref().is_some_and(|h| !h.is_empty()) && self.token.as_deref().is_some_and(|t| !t.is_empty())
    }

    /// "HDMI 2 · Gaming PC" or just "HDMI 2".
    pub fn input_label(&self, input: &str) -> String {
        let n = crate::i18n::tf("inputs.hdmi", &[("n", input.trim_start_matches("input"))]);
        match self.input_names.get(input) {
            Some(name) if !name.is_empty() && !name.eq_ignore_ascii_case(&n) => format!("{n} · {name}"),
            _ => n,
        }
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
    }
}

// ------------------------------------------------------------------ log

static LOG_PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn init_log(path: PathBuf) {
    let _ = LOG_PATH.set(path);
}

pub fn log_path() -> Option<&'static PathBuf> {
    LOG_PATH.get()
}

pub fn log(msg: impl AsRef<str>) {
    use std::io::Write;
    let Some(path) = LOG_PATH.get() else { return };
    if std::fs::metadata(path).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(path);
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{secs}] {}", msg.as_ref());
    }
}

#[cfg(test)]
mod pc_input_tests {
    use super::Settings;

    #[test]
    fn settings_saved_before_the_question_count_as_chosen() {
        let old: Settings = serde_json::from_str(r#"{"host":"192.0.2.10","token":"t","pcInput":"input3"}"#).unwrap();
        assert!(old.pc_input_chosen);
        let asked: Settings = serde_json::from_str(r#"{"pcInput":"input1","pcInputChosen":false}"#).unwrap();
        assert!(!asked.pc_input_chosen);
    }
}
