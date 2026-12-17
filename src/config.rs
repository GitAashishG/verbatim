//! Settings (`~/.config/verbatim/config.toml`) and the shared vocabulary (`~/.config/voice/phrases.txt`).

use crate::product;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub use crate::product::BUNDLE_ID;
/// Hyper+D: Control+Option+Shift+Command+D (CapsLock+D with Hyperkey). Not used by macOS or FluidVoice (Right Option).
pub const DEFAULT_SHORTCUT: &str = "ctrl+alt+shift+cmd+KeyD";
pub const DEFAULT_POLISH_SHORTCUT: &str = "tap:RightCommand";

/// One Azure Speech resource. Every key is empty until you set it (README: Azure setup).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Account {
    /// Resource name: the Keychain account for its key and the `-n` of `az cognitiveservices account keys list`.
    /// [fast] needs it; for [mai] it only labels errors.
    pub name: String,
    /// Resource group, for `az cognitiveservices account keys list -g`. Only [fast] uses it, and only to
    /// fetch a key that isn't in the Keychain yet.
    pub resource_group: String,
    /// e.g. `https://<custom-subdomain>.cognitiveservices.azure.com` ([mai] requires a custom subdomain)
    /// or `https://<region>.api.cognitive.microsoft.com` ([fast] only).
    pub endpoint: String,
}

/// Azure OpenAI resource used only for the optional post-transcription polish pass.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PolishConfig {
    /// Endpoint copied from Azure, or the resource base endpoint. A Responses URL is mapped to v1 chat completions.
    pub endpoint: String,
    /// Azure OpenAI deployment name.
    pub deployment: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Global toggle shortcut, e.g. "ctrl+alt+shift+cmd+KeyD" or "cmd+shift+F5".
    pub shortcut: String,
    /// Second shortcut: start/stop dictation, and polish when used to stop a recording.
    pub polish_shortcut: String,
    /// Paste the transcript into the app that was in front when recording started (needs Accessibility).
    pub auto_paste: bool,
    /// Menu-bar glyph: one of `icons::NAMES` ("keycap", "wave", ...) or a path to a 22×22 template SVG.
    pub icon: String,
    /// Delete history entries (audio and transcript) older than this many days; 0 keeps them forever.
    pub history_days: u32,
    /// MAI-Transcribe-2.5 output style: "verbatim" (default) or "clean" (drops fillers and false starts).
    pub style: String,
    /// Force one locale (e.g. "en-US"). Empty: MAI-Transcribe-2.5 auto-detects; the fallback uses en-US.
    pub locale: String,
    /// Send the shared vocabulary as `phraseList`.
    pub use_phrases: bool,
    /// Recording stops on its own after this many minutes (the service accepts under 2 hours).
    pub max_minutes: u32,
    /// Primary: MAI-Transcribe-2.5 via Fast Transcription, Entra token (needs the custom-domain endpoint).
    pub mai: Account,
    /// Fallback: standard Fast Transcription, resource key held in the macOS Keychain.
    pub fast: Account,
    /// Optional Azure OpenAI endpoint for transcript cleanup.
    pub polish: PolishConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            shortcut: DEFAULT_SHORTCUT.into(),
            polish_shortcut: DEFAULT_POLISH_SHORTCUT.into(),
            auto_paste: false,
            icon: "keycap".into(),
            history_days: 0,
            style: "verbatim".into(),
            locale: String::new(),
            use_phrases: true,
            max_minutes: 115,
            mai: Account::default(),
            fast: Account::default(),
            polish: PolishConfig::default(),
        }
    }
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("HOME is set"))
}

/// `VERBATIM_INSTANCE=dev` runs a separate instance (own settings, history, log and `ctl` channel) next to
/// the installed app, for profiling and tests that must not touch the live one. Empty for the real app.
/// Only a bare binary (`target/release/verbatim`) honours it: `open` passes the caller's environment on to
/// the app, and a `make install` from a shell with the variable set once turned the live app into a hidden
/// test instance that also persisted its hidden menu-bar item into the app's defaults.
pub fn instance() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    instance_for(&exe, std::env::var(product::INSTANCE_ENV).ok().as_deref())
}

fn instance_for(exe: &Path, var: Option<&str>) -> String {
    if exe
        .components()
        .any(|c| c.as_os_str().to_string_lossy().ends_with(".app"))
    {
        return String::new();
    }
    var.filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(|s| format!("-{s}"))
        .unwrap_or_default()
}

pub fn config_path() -> PathBuf {
    home().join(format!(
        ".config/{}{}/config.toml",
        product::CONFIG_DIR,
        instance()
    ))
}

/// One vocabulary file shared with other speech-to-text tools.
pub fn phrases_path() -> PathBuf {
    home().join(".config/voice/phrases.txt")
}

pub fn log_path() -> PathBuf {
    home().join(format!(
        "Library/Logs/{}{}.log",
        product::DATA_DIR,
        instance()
    ))
}

pub fn data_dir() -> PathBuf {
    home().join(format!(
        "Library/Application Support/{}{}",
        product::DATA_DIR,
        instance()
    ))
}

pub fn launch_agent_path() -> PathBuf {
    home()
        .join("Library/LaunchAgents")
        .join(format!("{BUNDLE_ID}.plist"))
}

impl Config {
    /// Reads the settings, writing the defaults on first run. A broken file is reported, not overwritten.
    pub fn load() -> Result<Self, String> {
        let path = config_path();
        match std::fs::read_to_string(&path) {
            Ok(s) => toml::from_str(&s).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let cfg = Self::default();
                cfg.write_new()?;
                Ok(cfg)
            }
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// First run: the defaults, with a short header.
    fn write_new(&self) -> Result<(), String> {
        let path = config_path();
        let body = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        let text = format!(
            "# {} settings. Settings window or Menu > Reload Settings applies edits.\n\
             # shortcut: modifiers ctrl/alt(option)/shift/cmd + a key such as KeyD, Digit1, F5, Space.\n\
             # polish_shortcut: this shortcut starts normally, and polishes when used to stop.\n\
             # The vocabulary lives in {} (shared with other speech-to-text tools).\n\
             #\n\
             # Speech resources (README: Azure setup). Set at least one, then Reload Settings.\n\
             # [mai]  MAI-Transcribe-2.5: endpoint = \"https://<custom-subdomain>.cognitiveservices.azure.com\";\n\
             #        signs in with `az login` (role: Cognitive Services Speech User).\n\
             # [fast] Fast Transcription fallback: endpoint and name, plus resource_group so `az` can fetch\n\
             #        the key into the Keychain (or store the key there yourself).\n\
             # [polish] Azure OpenAI endpoint and deployment (Entra via `az login`).\n\n{body}",
            product::DISPLAY_NAME,
            phrases_path().display()
        );
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Writes the named top-level keys back into the file, keeping its comments, layout and other keys.
    pub fn save_keys(&self, keys: &[&str]) -> Result<(), String> {
        let path = config_path();
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return self.write_new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let out = update_toml(&text, self, keys)?;
        std::fs::write(&path, out).map_err(|e| format!("{}: {e}", path.display()))
    }
}

fn update_toml(text: &str, cfg: &Config, keys: &[&str]) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("config.toml: {e}"))?;
    let fresh: toml_edit::DocumentMut = toml::to_string(cfg)
        .map_err(|e| e.to_string())?
        .parse()
        .map_err(|e| format!("{e}"))?;
    for k in keys {
        let Some(new) = fresh.get(k).and_then(|i| i.as_value()).cloned() else {
            continue;
        };
        match doc.get_mut(k).and_then(|i| i.as_value_mut()) {
            Some(old) => {
                // Keep the spacing and any trailing comment on the existing line.
                let decor = old.decor().clone();
                *old = new;
                *old.decor_mut() = decor;
            }
            None => {
                doc.insert(k, toml_edit::Item::Value(new));
            }
        }
    }
    // v0.1 development builds wrote this; history replaced it.
    doc.remove("keep_last_recording");
    Ok(doc.to_string())
}

/// Phrase-list limits. Docs: 200 phrases and 3,200 characters are enforced for multilingual recognition
/// and recommended otherwise (latency). Probed on MAI-Transcribe-2 (2026-12-02): it rejects more than
/// 1,000 phrases or any phrase over 50 characters (HTTP 400), and very long lists (~20,000+ characters)
/// make it return less, down to nothing. Verbatim keeps the documented 3,200-character total, MAI's
/// 1,000-phrase and 50-character limits; longer phrases are skipped, lines past a total are dropped.
pub const MAX_PHRASES: usize = 1000;
pub const MAX_PHRASE_CHARS: usize = 3200;
pub const MAX_PHRASE_LEN: usize = 50;

/// Non-empty, non-comment lines of the vocabulary file, de-duplicated, within the limits above.
/// A missing file is an empty list.
pub fn load_phrases() -> Vec<String> {
    std::fs::read_to_string(phrases_path())
        .map(|s| parse_phrases(&s))
        .unwrap_or_default()
}

pub fn parse_phrases(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut chars = 0;
    for line in text.lines() {
        let p = line.split('#').next().unwrap_or("").trim();
        if p.is_empty() || p.chars().count() > MAX_PHRASE_LEN || out.iter().any(|q| q == p) {
            continue;
        }
        if out.len() == MAX_PHRASES || chars + p.chars().count() > MAX_PHRASE_CHARS {
            break;
        }
        chars += p.chars().count();
        out.push(p.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installed_app_ignores_the_test_instance_variable() {
        let app = Path::new("/Users/x/Applications/Verbatim.app/Contents/MacOS/verbatim");
        let bare = Path::new("/Users/x/src/verbatim/target/release/verbatim");
        assert_eq!(instance_for(app, Some("dev")), "");
        assert_eq!(instance_for(bare, Some("dev")), "-dev");
        assert_eq!(instance_for(bare, None), "");
        assert_eq!(
            instance_for(bare, Some("../x")),
            "",
            "only plain names select an instance"
        );
    }

    #[test]
    fn phrases_skip_comments_blanks_and_duplicates_and_respect_limits() {
        let text = "# header\nOMP\n\n  Tern  # the multiplexer\nOMP\nC# \n";
        // `#` always starts a comment, so "C#" is read as "C".
        assert_eq!(parse_phrases(text), ["OMP", "Tern", "C"]);
        // Short, distinct phrases (3,028 characters in all): the count limit applies first.
        let many: String = (0..1100).map(|i| format!("{i:x}\n")).collect();
        assert_eq!(parse_phrases(&many).len(), MAX_PHRASES);
        let long: String = (0..100)
            .map(|i| format!("{i:02}{}\n", "x".repeat(48)))
            .collect();
        assert_eq!(parse_phrases(&long).len(), 64);
        assert_eq!(
            parse_phrases(&format!("{}\nOMP\n", "y".repeat(51))),
            ["OMP"]
        );
    }

    #[test]
    fn saving_a_key_keeps_comments_and_other_keys() {
        let text = "# my notes\nshortcut = \"cmd+KeyD\"   # old one\nauto_paste = false\nkeep_last_recording = false\n\n[mai]\n# primary\nname = \"x\"\nresource_group = \"g\"\nendpoint = \"https://x\"\n";
        let cfg = Config {
            shortcut: "ctrl+alt+Space".into(),
            history_days: 30,
            ..Config::default()
        };
        let out = update_toml(text, &cfg, &["shortcut", "history_days"]).unwrap();
        assert!(
            out.starts_with(
                "# my notes\nshortcut = \"ctrl+alt+Space\"   # old one\nauto_paste = false\n"
            ),
            "{out}"
        );
        assert!(out.contains("history_days = 30"), "{out}");
        assert!(!out.contains("keep_last_recording"), "{out}");
        assert!(out.contains("[mai]\n# primary\nname = \"x\""), "{out}");
        let back: Config = toml::from_str(&out).unwrap();
        assert_eq!(back.shortcut, "ctrl+alt+Space");
        assert_eq!(back.mai.name, "x");
    }

    #[test]
    fn default_shortcut_parses() {
        let hk: global_hotkey::hotkey::HotKey = DEFAULT_SHORTCUT.parse().unwrap();
        assert_eq!(hk.key, global_hotkey::hotkey::Code::KeyD);
    }

    #[test]
    fn example_config_matches_the_schema() {
        let cfg: Config = toml::from_str(include_str!("../config.example.toml")).unwrap();
        assert_eq!(cfg.polish_shortcut, DEFAULT_POLISH_SHORTCUT);
        assert!(cfg.polish.endpoint.contains("<ai-resource>"));
    }
}
