//! Shortcut recording and validation: macOS virtual key codes <-> `global-hotkey` names and ⌃⌥⇧⌘ labels.

/// (virtual key code, `global-hotkey` code name, label)
const KEYS: &[(u16, &str, &str)] = &[
    (0, "KeyA", "A"),
    (11, "KeyB", "B"),
    (8, "KeyC", "C"),
    (2, "KeyD", "D"),
    (14, "KeyE", "E"),
    (3, "KeyF", "F"),
    (5, "KeyG", "G"),
    (4, "KeyH", "H"),
    (34, "KeyI", "I"),
    (38, "KeyJ", "J"),
    (40, "KeyK", "K"),
    (37, "KeyL", "L"),
    (46, "KeyM", "M"),
    (45, "KeyN", "N"),
    (31, "KeyO", "O"),
    (35, "KeyP", "P"),
    (12, "KeyQ", "Q"),
    (15, "KeyR", "R"),
    (1, "KeyS", "S"),
    (17, "KeyT", "T"),
    (32, "KeyU", "U"),
    (9, "KeyV", "V"),
    (13, "KeyW", "W"),
    (7, "KeyX", "X"),
    (16, "KeyY", "Y"),
    (6, "KeyZ", "Z"),
    (29, "Digit0", "0"),
    (18, "Digit1", "1"),
    (19, "Digit2", "2"),
    (20, "Digit3", "3"),
    (21, "Digit4", "4"),
    (23, "Digit5", "5"),
    (22, "Digit6", "6"),
    (26, "Digit7", "7"),
    (28, "Digit8", "8"),
    (25, "Digit9", "9"),
    (49, "Space", "Space"),
    (36, "Enter", "↩"),
    (48, "Tab", "⇥"),
    (51, "Backspace", "⌫"),
    (117, "Delete", "⌦"),
    (53, "Escape", "⎋"),
    (50, "Backquote", "`"),
    (27, "Minus", "-"),
    (24, "Equal", "="),
    (33, "BracketLeft", "["),
    (30, "BracketRight", "]"),
    (42, "Backslash", "\\"),
    (41, "Semicolon", ";"),
    (39, "Quote", "'"),
    (43, "Comma", ","),
    (47, "Period", "."),
    (44, "Slash", "/"),
    (123, "ArrowLeft", "←"),
    (124, "ArrowRight", "→"),
    (125, "ArrowDown", "↓"),
    (126, "ArrowUp", "↑"),
    (115, "Home", "↖"),
    (119, "End", "↘"),
    (116, "PageUp", "⇞"),
    (121, "PageDown", "⇟"),
    (122, "F1", "F1"),
    (120, "F2", "F2"),
    (99, "F3", "F3"),
    (118, "F4", "F4"),
    (96, "F5", "F5"),
    (97, "F6", "F6"),
    (98, "F7", "F7"),
    (100, "F8", "F8"),
    (101, "F9", "F9"),
    (109, "F10", "F10"),
    (103, "F11", "F11"),
    (111, "F12", "F12"),
    (105, "F13", "F13"),
    (107, "F14", "F14"),
    (113, "F15", "F15"),
    (106, "F16", "F16"),
    (64, "F17", "F17"),
    (79, "F18", "F18"),
    (80, "F19", "F19"),
    (90, "F20", "F20"),
];

// NSEvent modifier flags (device independent).
pub const SHIFT: u64 = 1 << 17;
pub const CONTROL: u64 = 1 << 18;
pub const OPTION: u64 = 1 << 19;
pub const COMMAND: u64 = 1 << 20;
pub const MODS: u64 = SHIFT | CONTROL | OPTION | COMMAND;

pub const ESCAPE: u16 = 53;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Combo {
    pub mods: u64,
    pub key: u16,
}

pub fn mods_label(mods: u64) -> String {
    [(CONTROL, "⌃"), (OPTION, "⌥"), (SHIFT, "⇧"), (COMMAND, "⌘")]
        .iter()
        .filter(|(m, _)| mods & m != 0)
        .map(|(_, s)| *s)
        .collect()
}

impl Combo {
    pub fn new(key: u16, flags: u64) -> Self {
        Self {
            mods: flags & MODS,
            key,
        }
    }

    fn entry(&self) -> Option<&'static (u16, &'static str, &'static str)> {
        KEYS.iter().find(|k| k.0 == self.key)
    }

    pub fn label(&self) -> String {
        mods_label(self.mods) + self.entry().map(|k| k.2).unwrap_or("?")
    }

    /// The settings string, e.g. "ctrl+alt+shift+cmd+KeyD". None for keys Verbatim can't register.
    pub fn config_string(&self) -> Option<String> {
        let mut parts: Vec<&str> = [
            (CONTROL, "ctrl"),
            (OPTION, "alt"),
            (SHIFT, "shift"),
            (COMMAND, "cmd"),
        ]
        .iter()
        .filter(|(m, _)| self.mods & m != 0)
        .map(|(_, s)| *s)
        .collect();
        parts.push(self.entry()?.1);
        Some(parts.join("+"))
    }

    /// Parses a settings string back (for labels and collision checks).
    pub fn from_config(s: &str) -> Option<Self> {
        let mut mods = 0;
        let mut key = None;
        for t in s.split('+').map(str::trim) {
            match t.to_lowercase().as_str() {
                "ctrl" | "control" => mods |= CONTROL,
                "alt" | "option" => mods |= OPTION,
                "shift" => mods |= SHIFT,
                "cmd" | "command" | "super" | "meta" => mods |= COMMAND,
                _ => {
                    let lower = t.to_lowercase();
                    key = KEYS
                        .iter()
                        .find(|k| {
                            k.1.to_lowercase() == lower
                                || k.2.to_lowercase() == lower
                                || k.1.to_lowercase() == format!("key{lower}")
                                || k.1.to_lowercase() == format!("digit{lower}")
                        })
                        .map(|k| k.0);
                }
            }
        }
        Some(Self { mods, key: key? })
    }
}

/// Label for a settings string; falls back to the raw string.
pub fn label(s: &str) -> String {
    match Trigger::parse(s) {
        Some(t) => t.label(),
        None => s.to_string(),
    }
}

// ---- modifier taps ----

/// Lone modifier keys: (virtual key code, settings name, label, device-dependent flag bit, class flag).
pub const MOD_KEYS: &[(u16, &str, &str, u64, u64)] = &[
    (54, "RightCommand", "Right ⌘", 0x10, COMMAND),
    (55, "LeftCommand", "Left ⌘", 0x08, COMMAND),
    (61, "RightOption", "Right ⌥", 0x40, OPTION),
    (58, "LeftOption", "Left ⌥", 0x20, OPTION),
    (62, "RightControl", "Right ⌃", 0x2000, CONTROL),
    (59, "LeftControl", "Left ⌃", 0x01, CONTROL),
    (60, "RightShift", "Right ⇧", 0x04, SHIFT),
    (56, "LeftShift", "Left ⇧", 0x02, SHIFT),
    (63, "Fn", "Fn 🌐", 0, FN),
];
pub const FN: u64 = 1 << 23;
/// Down and up within this long, with nothing else pressed, is a tap.
pub const TAP_MS: u64 = 300;
/// Second tap of a double-tap must start within this long of the first one's release.
pub const DOUBLE_MS: u64 = 400;
const DEVICE_BITS: u64 = 0x01 | 0x02 | 0x04 | 0x08 | 0x10 | 0x20 | 0x40 | 0x2000;

fn mod_key(key: u16) -> Option<&'static (u16, &'static str, &'static str, u64, u64)> {
    MOD_KEYS.iter().find(|m| m.0 == key)
}

/// A configured shortcut: a key combination (global hotkey) or a lone modifier tap (event monitor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Combo(Combo),
    Tap { key: u16, double: bool },
}

impl Trigger {
    /// "ctrl+alt+Space", "tap:RightCommand" or "doubletap:RightCommand".
    pub fn parse(s: &str) -> Option<Self> {
        let tap = |name: &str| {
            MOD_KEYS
                .iter()
                .find(|m| m.1.eq_ignore_ascii_case(name))
                .map(|m| m.0)
        };
        if let Some(n) = s.strip_prefix("tap:") {
            return Some(Trigger::Tap {
                key: tap(n)?,
                double: false,
            });
        }
        if let Some(n) = s.strip_prefix("doubletap:") {
            return Some(Trigger::Tap {
                key: tap(n)?,
                double: true,
            });
        }
        Combo::from_config(s).map(Trigger::Combo)
    }

    pub fn config_string(&self) -> Option<String> {
        match self {
            Trigger::Combo(c) => c.config_string(),
            Trigger::Tap { key, double } => Some(format!(
                "{}:{}",
                if *double { "doubletap" } else { "tap" },
                mod_key(*key)?.1
            )),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Trigger::Combo(c) => c.label(),
            Trigger::Tap { key, double } => format!(
                "{} {}",
                mod_key(*key).map(|m| m.2).unwrap_or("?"),
                if *double { "double-tap" } else { "tap" }
            ),
        }
    }
}

/// Recognises taps of one modifier from a stream of flagsChanged events (keycode + flags) and other input.
/// A tap: the key goes down with no other modifier held, nothing else is pressed, and it comes up within
/// `TAP_MS`. Holding the key to type (⌥E) or using it in a combination never counts.
#[derive(Debug)]
pub struct TapDetector {
    key: u16,
    double: bool,
    tap_ms: u64,
    down_at: Option<u64>,
    last_tap: Option<u64>,
}

impl TapDetector {
    pub fn new(key: u16, double: bool, tap_ms: u64) -> Self {
        Self {
            key,
            double,
            tap_ms,
            down_at: None,
            last_tap: None,
        }
    }

    /// A flagsChanged event. Returns true when the (double) tap completes.
    pub fn on_flags(&mut self, key: u16, flags: u64, now: u64) -> bool {
        let Some(&(_, _, _, own_dev, class)) = mod_key(self.key) else {
            return false;
        };
        if key != self.key {
            // Another modifier moved: whatever was in progress is a combination, not a tap.
            self.down_at = None;
            self.last_tap = None;
            return false;
        }
        if flags & class != 0 {
            // Pressed. Other modifier classes (or the other side of the same one) disqualify it; this is
            // also what keeps Hyperkey's Hyper (⌃⌥⇧⌘ added to every event) from ever counting.
            let others = flags & (MODS | FN) & !class != 0
                || (own_dev != 0 && flags & DEVICE_BITS & !own_dev & class_device_bits(class) != 0);
            self.down_at = if others { None } else { Some(now) };
            return false;
        }
        // Released.
        let Some(t) = self.down_at.take() else {
            return false;
        };
        if now.saturating_sub(t) > self.tap_ms {
            self.last_tap = None;
            return false;
        }
        if !self.double {
            return true;
        }
        match self.last_tap.take() {
            Some(prev) if t.saturating_sub(prev) <= DOUBLE_MS => true,
            _ => {
                self.last_tap = Some(now);
                false
            }
        }
    }

    /// Any key or mouse press cancels a tap in progress.
    pub fn on_other_input(&mut self) {
        self.down_at = None;
        self.last_tap = None;
    }
}

fn class_device_bits(class: u64) -> u64 {
    MOD_KEYS
        .iter()
        .filter(|m| m.4 == class)
        .map(|m| m.3)
        .fold(0, |a, b| a | b)
}

/// Checks a modifier tap: warns about FluidVoice's key and keys macOS also uses.
pub fn check_tap(key: u16, fluidvoice: &[Combo]) -> Option<String> {
    let label = mod_key(key).map(|m| m.2).unwrap_or("?");
    if fluidvoice.iter().any(|f| f.key == key) {
        return Some(format!(
            "{label} is FluidVoice's dictation key; both apps would start at once."
        ));
    }
    match key {
        63 => Some("Fn 🌐 may also open the emoji picker or start macOS dictation (System Settings > Keyboard).".into()),
        55 | 58 | 59 | 56 => Some(format!("{label} is used all the time; a tap only counts when nothing else is pressed, but stray taps will start dictation.")),
        _ => None,
    }
}

pub enum Verdict {
    Refuse(String),
    Accept { warning: Option<String> },
}

fn is_typing_key(key: u16) -> bool {
    KEYS.iter().any(|k| {
        k.0 == key && (k.2.chars().count() == 1 && !"←→↓↑↖↘⇞⇟⌫⌦⎋⇥↩".contains(k.2) || k.1 == "Space")
    })
}

/// Shortcuts macOS (or every app) already uses.
const SYSTEM: &[(u64, u16, &str)] = &[
    (COMMAND, 49, "Spotlight"),
    (CONTROL, 49, "Select previous input source"),
    (CONTROL | OPTION, 49, "Select next input source"),
    (COMMAND | OPTION, 49, "Finder search window"),
    (CONTROL | COMMAND, 49, "Emoji & Symbols"),
    (COMMAND, 48, "App switcher"),
    (COMMAND | SHIFT, 20, "Screenshot"),
    (COMMAND | SHIFT, 21, "Screenshot of a selection"),
    (COMMAND | SHIFT, 23, "Screenshot and recording options"),
    (CONTROL | COMMAND, 12, "Lock Screen"),
    (COMMAND | OPTION, 53, "Force Quit"),
    (CONTROL, 126, "Mission Control"),
    (CONTROL, 125, "Application windows"),
    (CONTROL, 123, "Move one space left"),
    (CONTROL, 124, "Move one space right"),
    (COMMAND | OPTION, 2, "Show or hide the Dock"),
    (CONTROL | COMMAND, 3, "Full screen"),
    (
        SHIFT | COMMAND,
        6,
        "Fn/Globe dictation shortcut in some setups",
    ),
];

/// Checks a recorded combination. Refuses ones that would fire while typing; warns about known collisions.
pub fn check(c: &Combo, fluidvoice: &[Combo]) -> Verdict {
    let typing = is_typing_key(c.key);
    if c.config_string().is_none() {
        return Verdict::Refuse("That key can't be used for a global shortcut.".into());
    }
    // Alone, only F13-F20 are safe: they type nothing and macOS gives them no default meaning.
    const SPARE: [u16; 8] = [105, 107, 113, 106, 64, 79, 80, 90];
    if c.mods == 0 && !SPARE.contains(&c.key) {
        return Verdict::Refuse(format!(
            "{} alone would fire while you type. Add ⌃, ⌥ or ⌘.",
            c.label()
        ));
    }
    if c.mods == SHIFT && typing {
        return Verdict::Refuse(format!("{} types a character. Add ⌃, ⌥ or ⌘.", c.label()));
    }
    if let Some(f) = fluidvoice
        .iter()
        .find(|f| f.key == c.key && f.mods == c.mods)
    {
        return Verdict::Accept {
            warning: Some(format!(
                "{} is also FluidVoice's dictation shortcut.",
                f.label()
            )),
        };
    }
    if let Some((_, _, what)) = SYSTEM.iter().find(|(m, k, _)| *m == c.mods && *k == c.key) {
        return Verdict::Accept {
            warning: Some(format!(
                "{} is macOS's \"{what}\" shortcut; macOS may take it first.",
                c.label()
            )),
        };
    }
    if c.mods == COMMAND || c.mods == COMMAND | SHIFT {
        return Verdict::Accept {
            warning: Some(format!(
                "Apps commonly use {}; {} will take it from them everywhere.",
                c.label(),
                crate::product::DISPLAY_NAME
            )),
        };
    }
    if c.mods == OPTION && typing {
        return Verdict::Accept {
            warning: Some(format!("{} normally types a special character.", c.label())),
        };
    }
    Verdict::Accept { warning: None }
}

/// FluidVoice's configured shortcuts (read-only, from its preferences), so collisions can be flagged.
pub fn fluidvoice_shortcuts() -> Vec<Combo> {
    #[derive(serde::Deserialize)]
    struct S {
        #[serde(rename = "keyCode")]
        key: u16,
        #[serde(rename = "modifierFlagsRawValue", default)]
        mods: u64,
    }
    let mut out = Vec::new();
    let Ok(o) = std::process::Command::new("/usr/bin/defaults")
        .args(["export", "com.FluidApp.app", "-"])
        .output()
    else {
        return out;
    };
    for key in ["PrimaryDictationShortcuts", "HotkeyShortcutKey"] {
        let Ok(x) = std::process::Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-", "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut c| {
                use std::io::Write;
                c.stdin.take().unwrap().write_all(&o.stdout)?;
                c.wait_with_output()
            })
        else {
            continue;
        };
        let Ok(b64) = String::from_utf8(x.stdout) else {
            continue;
        };
        let Some(json) = base64_decode(b64.trim()) else {
            continue;
        };
        if let Ok(list) = serde_json::from_slice::<Vec<S>>(&json) {
            out.extend(list.into_iter().map(|s| Combo::new(s.key, s.mods)));
        } else if let Ok(s) = serde_json::from_slice::<S>(&json) {
            out.push(Combo::new(s.key, s.mods));
        }
    }
    out.dedup();
    out
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes().filter(|c| *c != b'=' && !c.is_ascii_whitespace()) {
        buf = buf << 6 | val(c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_name_registers_with_global_hotkey() {
        for (vk, name, _) in KEYS {
            let s = Combo {
                mods: CONTROL | OPTION,
                key: *vk,
            }
            .config_string()
            .unwrap();
            assert!(s.parse::<global_hotkey::hotkey::HotKey>().is_ok(), "{name}");
            assert_eq!(
                Combo::from_config(&s),
                Some(Combo {
                    mods: CONTROL | OPTION,
                    key: *vk
                })
            );
        }
    }

    #[test]
    fn default_and_labels() {
        assert_eq!(label(crate::config::DEFAULT_SHORTCUT), "⌃⌥⇧⌘D");
        assert_eq!(
            Combo::new(49, CONTROL | OPTION | (1 << 8)).label(),
            "⌃⌥Space"
        );
    }

    #[test]
    fn refuses_typing_keys_and_flags_collisions() {
        assert!(matches!(check(&Combo::new(2, 0), &[]), Verdict::Refuse(_)));
        assert!(matches!(
            check(&Combo::new(2, SHIFT), &[]),
            Verdict::Refuse(_)
        ));
        assert!(
            matches!(check(&Combo::new(96, 0), &[]), Verdict::Refuse(_)),
            "F5 alone is a media key"
        );
        assert!(
            matches!(
                check(&Combo::new(105, 0), &[]),
                Verdict::Accept { warning: None }
            ),
            "F13 alone is fine"
        );
        assert!(matches!(
            check(&Combo::new(49, COMMAND), &[]),
            Verdict::Accept { warning: Some(_) }
        ));
        let fv = [Combo::new(2, CONTROL | OPTION)];
        assert!(
            matches!(check(&Combo::new(2, CONTROL | OPTION), &fv), Verdict::Accept { warning: Some(w) } if w.contains("FluidVoice"))
        );
        assert!(matches!(
            check(&Combo::new(2, CONTROL | OPTION | SHIFT | COMMAND), &fv),
            Verdict::Accept { warning: None }
        ));
    }

    const RCMD: u16 = 54;
    const RCMD_DOWN: u64 = COMMAND | 0x10;

    #[test]
    fn tap_fires_only_for_a_quick_lone_press() {
        let mut d = TapDetector::new(RCMD, false, TAP_MS);
        assert!(!d.on_flags(RCMD, RCMD_DOWN, 1000));
        assert!(d.on_flags(RCMD, 0, 1120), "quick tap");

        // Held too long (e.g. waiting to type a combination).
        assert!(!d.on_flags(RCMD, RCMD_DOWN, 2000));
        assert!(!d.on_flags(RCMD, 0, 2400));

        // Used in a combination: a key went down while it was held.
        assert!(!d.on_flags(RCMD, RCMD_DOWN, 3000));
        d.on_other_input();
        assert!(!d.on_flags(RCMD, 0, 3100));

        // Pressed while another modifier is held, or another one joins.
        assert!(!d.on_flags(RCMD, RCMD_DOWN | SHIFT | 0x02, 4000));
        assert!(!d.on_flags(RCMD, SHIFT | 0x02, 4050));
        assert!(!d.on_flags(RCMD, RCMD_DOWN, 5000));
        assert!(!d.on_flags(56, RCMD_DOWN | SHIFT | 0x02, 5050));
        assert!(!d.on_flags(RCMD, SHIFT | 0x02, 5100));

        // Left ⌘ held, right ⌘ tapped: same class, other side.
        assert!(!d.on_flags(RCMD, COMMAND | 0x08 | 0x10, 6000));
        assert!(!d.on_flags(RCMD, COMMAND | 0x08, 6050));

        // Other keys' events never fire it.
        assert!(!d.on_flags(61, OPTION | 0x40, 7000));
        assert!(!d.on_flags(61, 0, 7050));
    }

    #[test]
    fn hyper_never_looks_like_a_tap() {
        // Hyperkey adds ⌃⌥⇧⌘ to every event while CapsLock is held, including modifier flagsChanged events,
        // and its own injected events may carry device-independent flags only.
        let hyper = CONTROL | OPTION | SHIFT | COMMAND;
        let mut d = TapDetector::new(RCMD, false, TAP_MS);
        assert!(!d.on_flags(RCMD, hyper | 0x10, 1000));
        assert!(!d.on_flags(RCMD, hyper, 1080));
        // Injected without device bits, but no Hyper: still a clean tap.
        assert!(!d.on_flags(RCMD, COMMAND, 2000));
        assert!(d.on_flags(RCMD, 0, 2080));
    }

    #[test]
    fn double_tap_needs_two_quick_taps() {
        let mut d = TapDetector::new(RCMD, true, TAP_MS);
        assert!(!d.on_flags(RCMD, RCMD_DOWN, 1000));
        assert!(!d.on_flags(RCMD, 0, 1080), "first tap only arms it");
        assert!(!d.on_flags(RCMD, RCMD_DOWN, 1250));
        assert!(d.on_flags(RCMD, 0, 1320));
        // Too far apart.
        assert!(!d.on_flags(RCMD, RCMD_DOWN, 3000));
        assert!(!d.on_flags(RCMD, 0, 3080));
        assert!(!d.on_flags(RCMD, RCMD_DOWN, 3700));
        assert!(!d.on_flags(RCMD, 0, 3780));
    }

    #[test]
    fn tap_settings_round_trip() {
        for s in ["tap:RightCommand", "doubletap:RightOption", "tap:Fn"] {
            assert_eq!(Trigger::parse(s).unwrap().config_string().unwrap(), s);
        }
        assert_eq!(label("tap:RightCommand"), "Right ⌘ tap");
        assert!(
            check_tap(61, &[Combo::new(61, 0)])
                .unwrap()
                .contains("FluidVoice")
        );
        assert!(check_tap(54, &[Combo::new(61, 0)]).is_none());
    }
}
