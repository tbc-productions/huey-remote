//! User-facing text. The window and the Rust side (tray menu, tooltips, error
//! messages) share one catalogue per language in `ui/locales/<lang>.json`.
//!
//! To add a language: copy `ui/locales/en.json` to e.g. `ui/locales/de.json`,
//! translate the values (keep the keys and `{placeholders}`), and add a line to
//! `CATALOGUES` below. Missing keys fall back to English.

use std::collections::HashMap;
use std::sync::OnceLock;

/// (language tag, catalogue). English must stay first: it is the fallback.
const CATALOGUES: &[(&str, &str)] = &[("en", include_str!("../../ui/locales/en.json"))];

struct Strings {
    locale: String,
    messages: HashMap<String, String>,
}

fn strings() -> &'static Strings {
    static S: OnceLock<Strings> = OnceLock::new();
    S.get_or_init(|| {
        let wanted = sys_locale::get_locales().collect::<Vec<_>>();
        let (locale, catalogue) = pick(&wanted);
        let mut messages = parse(CATALOGUES[0].1);
        if locale != CATALOGUES[0].0 {
            messages.extend(parse(catalogue));
        }
        Strings { locale: locale.to_string(), messages }
    })
}

/// The first system language we have a catalogue for, matching "de-AT" to "de".
fn pick(wanted: &[String]) -> (&'static str, &'static str) {
    for tag in wanted {
        let tag = tag.replace('_', "-").to_ascii_lowercase();
        if let Some(c) = CATALOGUES.iter().find(|(l, _)| l.eq_ignore_ascii_case(&tag)) {
            return *c;
        }
        let base = tag.split('-').next().unwrap_or_default();
        if let Some(c) = CATALOGUES.iter().find(|(l, _)| l.eq_ignore_ascii_case(base)) {
            return *c;
        }
    }
    CATALOGUES[0]
}

fn parse(json: &str) -> HashMap<String, String> {
    serde_json::from_str(json).unwrap_or_default()
}

/// The language in use, e.g. "en".
pub fn locale() -> &'static str {
    &strings().locale
}

/// Every message, for the window.
pub fn messages() -> &'static HashMap<String, String> {
    &strings().messages
}

/// The message for `key` (the key itself if it is missing everywhere).
pub fn t(key: &str) -> String {
    strings().messages.get(key).cloned().unwrap_or_else(|| key.to_string())
}

/// The message for `key` with `{name}` placeholders filled in.
pub fn tf(key: &str, vars: &[(&str, &str)]) -> String {
    let mut s = t(key);
    for (k, v) in vars {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_catalogue_parses_and_fills_placeholders() {
        assert!(parse(CATALOGUES[0].1).len() > 50);
        assert_eq!(tf("inputs.hdmi", &[("n", "3")]), "HDMI 3");
    }

    // ---- the catalogue and the code agree

    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
    }

    fn read(rel: &str) -> String {
        std::fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
    }

    fn files(dir: &str, ext: &str) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(root().join(dir))
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.ends_with(ext))
            .map(|n| format!("{dir}/{n}"))
            .collect();
        out.sort();
        out
    }

    /// The contents of every string literal in `quote`s.
    fn literals(src: &str, quotes: &[char]) -> Vec<String> {
        let mut out = Vec::new();
        let mut chars = src.chars();
        while let Some(c) = chars.next() {
            if quotes.contains(&c) {
                let mut lit = String::new();
                while let Some(d) = chars.next() {
                    match d {
                        '\\' => {
                            chars.next();
                        }
                        d if d == c => break,
                        '\n' => break, // not a string after all (an apostrophe in a comment)
                        d => lit.push(d),
                    }
                }
                out.push(lit);
            }
        }
        out
    }

    /// The value of every `name="..."` attribute.
    fn attributes(html: &str, name: &str) -> Vec<String> {
        let needle = format!("{name}=\"");
        html.match_indices(&needle)
            .map(|(i, _)| html[i + needle.len()..].split('"').next().unwrap().to_string())
            .collect()
    }

    /// Message keys the window and the app use.
    fn used_keys() -> BTreeSet<String> {
        // Inside t()/tf(), a string like "status.on" is a key (and "macos" or
        // "input", a value or placeholder name, isn't).
        let looks_like_key = |s: &str| {
            let mut parts = s.split('.');
            matches!((parts.next(), parts.next(), parts.next()), (Some(ns), Some(rest), None)
                if !ns.is_empty() && !rest.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'))
        };
        let mut keys = BTreeSet::new();
        let html = read("ui/index.html");
        for attr in ["data-i18n", "data-i18n-title", "data-i18n-aria-label", "data-i18n-placeholder"] {
            keys.extend(attributes(&html, attr));
        }
        // app.js builds `mode.${status.mode}` for these.
        keys.extend(attributes(&html, "data-mode").into_iter().map(|m| format!("mode.{m}")));
        for f in files("ui", ".js") {
            for args in calls(&read(&f)) {
                keys.extend(literals(args, &['"', '\'']).into_iter().filter(|s| looks_like_key(s)));
            }
        }
        for f in files("src-tauri/src", ".rs") {
            for args in calls(&read(&f)) {
                keys.extend(literals(args, &['"']).into_iter().filter(|s| looks_like_key(s)));
            }
        }
        keys
    }

    /// The argument text of every `t(...)` and `tf(...)` call, such as
    /// `"status.on", { input }` or `cond ? "a.b" : "a.c"`.
    fn calls(src: &str) -> Vec<&str> {
        let bytes = src.as_bytes();
        let mut out = Vec::new();
        for (i, _) in src.match_indices('(') {
            let name_start = src[..i].rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map_or(0, |p| p + 1);
            let name = &src[name_start..i];
            let before = src[..name_start].chars().next_back();
            if !(name == "t" || name == "tf") || matches!(before, Some('.') | Some('$')) {
                continue;
            }
            let mut depth = 0;
            for (j, &b) in bytes.iter().enumerate().skip(i) {
                match b {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            out.push(&src[i + 1..j]);
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
        out
    }

    #[test]
    fn every_key_the_code_uses_is_in_english() {
        let english = parse(CATALOGUES[0].1);
        let missing: Vec<_> = used_keys().into_iter().filter(|k| !english.contains_key(k)).collect();
        assert!(missing.is_empty(), "missing from ui/locales/en.json: {missing:?}");
    }

    #[test]
    fn every_english_key_is_used() {
        let used = used_keys();
        let unused: Vec<_> = parse(CATALOGUES[0].1).into_keys().filter(|k| !used.contains(k)).collect();
        assert!(unused.is_empty(), "unused in ui/locales/en.json: {unused:?}");
    }

    #[test]
    fn translations_keep_the_placeholders() {
        let placeholders = |s: &str| -> BTreeSet<String> {
            s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(name, _)| name.to_string())).collect()
        };
        let english = parse(CATALOGUES[0].1);
        for (lang, json) in &CATALOGUES[1..] {
            for (key, text) in parse(json) {
                let en = english.get(&key).unwrap_or_else(|| panic!("{lang}: {key} isn't an English key"));
                assert_eq!(placeholders(&text), placeholders(en), "{lang}: {key}");
            }
        }
    }

    #[test]
    fn picks_base_language_and_falls_back_to_english() {
        assert_eq!(pick(&["en-AU".into()]).0, "en");
        assert_eq!(pick(&["xx-YY".into()]).0, "en");
    }
}
