//! What to do when the PC sleeps, shuts down, wakes or signs in, as pure
//! functions of the settings and the box's state, so that every combination is
//! tested. lib.rs does the talking to the box (and the retrying).
//!
//! `status` is what the box reported just before, or `None` if it wasn't asked
//! (or didn't answer in time). Without a status the PC acts as if nothing else
//! were on screen.

use crate::settings::Settings;
use crate::syncbox::BoxStatus;
use serde_json::{json, Map, Value};

#[derive(Debug, Clone, PartialEq)]
pub enum Sleep {
    /// Not paired, or "Power off TV" is off.
    Nothing,
    TvOff,
    /// Another input is on screen (named): leave the TV on.
    Skip(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Wake {
    /// Not paired, or neither "Switch to this PC" nor "Power on TV" is on.
    Nothing,
    /// The body for `PUT /execution`.
    Send(Value),
    /// Another input is on screen (named): leave the box alone.
    Skip(String),
}

/// Whether the box's state is worth asking for before deciding at sleep.
pub fn sleep_needs_status(s: &Settings) -> bool {
    sleep(s, None) != Sleep::Nothing && s.respect_other_inputs
}

pub fn sleep(s: &Settings, status: Option<&BoxStatus>) -> Sleep {
    if !s.is_paired() || !s.tv_off_at_power_off {
        return Sleep::Nothing;
    }
    match other_on_screen(s, status) {
        Some(other) => Sleep::Skip(other),
        None => Sleep::TvOff,
    }
}

/// Whether the box's state is worth asking for before deciding at wake.
/// Powering on the TV needs it too: waking from powersave takes a different command.
pub fn wake_needs_status(s: &Settings) -> bool {
    wake(s, None) != Wake::Nothing && (s.respect_other_inputs || s.tv_on_at_power_on)
}

pub fn wake(s: &Settings, status: Option<&BoxStatus>) -> Wake {
    if !s.is_paired() || !(s.tv_on_at_power_on || s.switch_on_power_on) {
        return Wake::Nothing;
    }
    if let Some(other) = other_on_screen(s, status) {
        return Wake::Skip(other);
    }
    let mut fields = Map::new();
    if s.tv_on_at_power_on {
        match status {
            Some(st) => fields.extend(st.power_on_fields()),
            None => {
                fields.insert("hdmiActive".into(), json!(true));
            }
        }
    }
    if s.switch_on_power_on {
        fields.insert("hdmiSource".into(), json!(s.pc_input));
    }
    Wake::Send(Value::Object(fields))
}

fn other_on_screen(s: &Settings, status: Option<&BoxStatus>) -> Option<String> {
    let st = status.filter(|_| s.respect_other_inputs)?;
    st.other_input_on_screen(&s.pc_input).then(|| st.hdmi_source.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncbox::parse_status;

    const PC: &str = "input3";

    fn settings(switch: bool, tv_on: bool, tv_off: bool, respect: bool) -> Settings {
        Settings {
            host: Some("192.0.2.10".into()),
            token: Some("test-token".into()),
            pc_input: PC.into(),
            switch_on_power_on: switch,
            tv_on_at_power_on: tv_on,
            tv_off_at_power_off: tv_off,
            respect_other_inputs: respect,
            ..Settings::default()
        }
    }

    /// The box's states that matter, from the saved replies in tests/fixtures.
    fn screens() -> Vec<(&'static str, Option<BoxStatus>)> {
        let load = |name: &str| {
            let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            Some(parse_status(&v))
        };
        vec![
            ("pc on screen", load("pc-on-screen")),
            ("apple tv on screen", load("other-on-screen")),
            ("tv off", load("standby")),
            ("other input selected, its device asleep", load("other-no-signal")),
            ("box not asked or no answer", None),
        ]
    }

    /// Every combination of the four settings.
    fn all_settings() -> Vec<Settings> {
        let mut out = Vec::new();
        for bits in 0..16u8 {
            let b = |i: u8| bits & (1 << i) != 0;
            out.push(settings(b(0), b(1), b(2), b(3)));
        }
        out
    }

    #[test]
    fn sleep_turns_tv_off_unless_another_device_is_watched() {
        for s in all_settings() {
            for (screen, st) in screens() {
                let got = sleep(&s, st.as_ref());
                let expected = if !s.tv_off_at_power_off {
                    Sleep::Nothing
                } else if s.respect_other_inputs && screen == "apple tv on screen" {
                    Sleep::Skip("input1".into())
                } else {
                    Sleep::TvOff
                };
                assert_eq!(got, expected, "{screen}, {s:?}");
            }
        }
    }

    #[test]
    fn wake_switches_and_turns_on_unless_another_device_is_watched() {
        for s in all_settings() {
            for (screen, st) in screens() {
                let got = wake(&s, st.as_ref());
                let expected = if !s.switch_on_power_on && !s.tv_on_at_power_on {
                    Wake::Nothing
                } else if s.respect_other_inputs && screen == "apple tv on screen" {
                    Wake::Skip("input1".into())
                } else {
                    let mut f = Map::new();
                    if s.tv_on_at_power_on {
                        if screen == "tv off" {
                            f.insert("mode".into(), json!("passthrough"));
                        } else {
                            f.insert("hdmiActive".into(), json!(true));
                        }
                    }
                    if s.switch_on_power_on {
                        f.insert("hdmiSource".into(), json!(PC));
                    }
                    Wake::Send(Value::Object(f))
                };
                assert_eq!(got, expected, "{screen}, {s:?}");
            }
        }
    }

    #[test]
    fn nothing_happens_until_paired() {
        let s = Settings { token: None, ..settings(true, true, true, true) };
        for (_, st) in screens() {
            assert_eq!(sleep(&s, st.as_ref()), Sleep::Nothing);
            assert_eq!(wake(&s, st.as_ref()), Wake::Nothing);
        }
        assert!(!sleep_needs_status(&s) && !wake_needs_status(&s));
    }

    #[test]
    fn the_box_is_only_asked_when_the_answer_matters() {
        assert!(sleep_needs_status(&settings(false, false, true, true)));
        assert!(!sleep_needs_status(&settings(true, true, true, false)));
        assert!(!sleep_needs_status(&settings(true, true, false, true)));
        assert!(wake_needs_status(&settings(true, false, false, true)));
        assert!(wake_needs_status(&settings(false, true, false, true)));
        assert!(!wake_needs_status(&settings(true, false, true, false)));
        assert!(wake_needs_status(&settings(false, true, false, false)));
        assert!(!wake_needs_status(&settings(false, false, true, true)));
    }
}
