//! Settings window: shortcut recorder (combinations and modifier taps), Input Monitoring status, menu-bar
//! icon, login and auto-paste, history retention, config files.
//! Built when opened and released when closed, so it costs nothing while hidden.

use super::*;
use crate::product;
use crate::shortcut::{MOD_KEYS, Trigger};

pub struct SettingsWin {
    pub window: Retained<NSWindow>,
    shortcut: Retained<NSTextField>,
    record: Retained<NSButton>,
    polish_shortcut: Retained<NSTextField>,
    polish_record: Retained<NSButton>,
    message: Retained<NSTextField>,
    im_status: Retained<NSTextField>,
    im_button: Retained<NSButton>,
    icon: Retained<NSPopUpButton>,
    login: Retained<NSButton>,
    paste: Retained<NSButton>,
    retention: Retained<NSPopUpButton>,
    usage: Retained<NSTextField>,
    catcher: Retained<KeyCatcher>,
}

const RETENTION: &[(u32, &str)] = &[
    (0, "Keep forever"),
    (365, "1 year"),
    (90, "90 days"),
    (30, "30 days"),
    (7, "7 days"),
];
const RECORD_HINT: &str = "Press a combination (e.g. ⌃⌥Space), or tap one modifier alone (e.g. Right ⌘; tap it twice for a double-tap). Esc cancels.";

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

impl Delegate {
    pub(super) fn show_settings(&self) {
        let mtm = self.mtm();
        if self.ivars().settings.borrow().is_none() {
            let s = self.build_settings(mtm);
            *self.ivars().settings.borrow_mut() = Some(s);
        }
        self.refresh_settings();
        activate_app(mtm);
        if let Some(s) = self.ivars().settings.borrow().as_ref() {
            stage(&s.window);
            s.window.makeKeyAndOrderFront(None);
        }
    }

    fn build_settings(&self, mtm: MainThreadMarker) -> SettingsWin {
        let (w, h) = (580.0, 606.0);
        let window = window(mtm, &product::app_label("Settings"), w, h, false);
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        let v = window.contentView().unwrap();
        let t = self.target();
        let add = |view: &NSView| v.addSubview(view);
        let section = |text: &str, y: f64| {
            let l = label(mtm, text, rect(24.0, y, 300.0, 18.0), 13.0, true);
            v.addSubview(&l);
        };
        let note = |text: &str, frame: NSRect| {
            let l = label(mtm, text, frame, 11.0, false);
            l.setTextColor(Some(&NSColor::secondaryLabelColor()));
            l.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
            l
        };

        // Header: the app icon and version.
        let app_icon = NSApplication::sharedApplication(mtm)
            .applicationIconImage()
            .unwrap_or_else(|| NSImage::initWithSize(NSImage::alloc(), NSSize::new(48.0, 48.0)));
        let icon_view = NSImageView::imageViewWithImage(&app_icon, mtm);
        icon_view.setFrame(rect(22.0, h - 70.0, 52.0, 52.0));
        add(&icon_view);
        add(&label(
            mtm,
            product::DISPLAY_NAME,
            rect(84.0, h - 44.0, 300.0, 22.0),
            17.0,
            true,
        ));
        add(&note(
            &format!(
                "Version {} · cloud speech-to-text for long dictation",
                env!("CARGO_PKG_VERSION")
            ),
            rect(84.0, h - 64.0, 460.0, 18.0),
        ));

        section("Shortcuts", h - 108.0);
        add(&label(
            mtm,
            "Transcribe",
            rect(24.0, h - 130.0, 180.0, 16.0),
            11.0,
            false,
        ));
        let shortcut = label(mtm, "", rect(24.0, h - 158.0, 180.0, 28.0), 16.0, false);
        shortcut.setFont(Some(&NSFont::systemFontOfSize_weight(16.0, unsafe {
            NSFontWeightMedium
        })));
        shortcut.setBezeled(true);
        shortcut.setBezelStyle(NSTextFieldBezelStyle::RoundedBezel);
        shortcut.setDrawsBackground(true);
        shortcut.setAlignment(NSTextAlignment::Center);
        add(&shortcut);
        let record = button(
            mtm,
            "Record Shortcut",
            sel!(recordShortcut:),
            rect(214.0, h - 160.0, 160.0, 32.0),
            t,
        );
        add(&record);
        add(&button(
            mtm,
            "Reset to Default",
            sel!(resetShortcut:),
            rect(380.0, h - 160.0, 160.0, 32.0),
            t,
        ));
        add(&label(
            mtm,
            "Polish (when used to stop)",
            rect(24.0, h - 184.0, 220.0, 16.0),
            11.0,
            false,
        ));
        let polish_shortcut = label(mtm, "", rect(24.0, h - 212.0, 180.0, 28.0), 16.0, false);
        polish_shortcut.setFont(Some(&NSFont::systemFontOfSize_weight(16.0, unsafe {
            NSFontWeightMedium
        })));
        polish_shortcut.setBezeled(true);
        polish_shortcut.setBezelStyle(NSTextFieldBezelStyle::RoundedBezel);
        polish_shortcut.setDrawsBackground(true);
        polish_shortcut.setAlignment(NSTextAlignment::Center);
        add(&polish_shortcut);
        let polish_record = button(
            mtm,
            "Record Polish Shortcut",
            sel!(recordPolishShortcut:),
            rect(214.0, h - 214.0, 180.0, 32.0),
            t,
        );
        add(&polish_record);
        add(&button(
            mtm,
            "Reset",
            sel!(resetPolishShortcut:),
            rect(400.0, h - 214.0, 140.0, 32.0),
            t,
        ));
        let message = note("", rect(24.0, h - 252.0, w - 48.0, 32.0));
        add(&message);
        let im_status = note("", rect(24.0, h - 280.0, 340.0, 18.0));
        add(&im_status);
        let im_button = button(
            mtm,
            "Grant Input Monitoring…",
            sel!(grantInputMonitoring:),
            rect(350.0, h - 288.0, 200.0, 32.0),
            t,
        );
        add(&im_button);

        section("Menu bar", h - 318.0);
        add(&label(
            mtm,
            "Icon",
            rect(24.0, h - 348.0, 80.0, 18.0),
            13.0,
            false,
        ));
        let names: Vec<&str> = crate::icons::ICONS.iter().map(|i| i.1).collect();
        let icon = popup(
            mtm,
            &names,
            sel!(iconChanged:),
            rect(110.0, h - 354.0, 200.0, 28.0),
            t,
        );
        add(&button(
            mtm,
            "Reset HUD Position",
            sel!(resetHudPosition:),
            rect(350.0, h - 356.0, 200.0, 32.0),
            t,
        ));
        for (i, ic) in crate::icons::ICONS.iter().enumerate() {
            if let Some(item) = icon.itemAtIndex(i as isize) {
                item.setImage(Some(&template_image(ic.2, 18.0)));
            }
        }
        add(&icon);
        let login = checkbox(
            mtm,
            &format!("Start {} at login", product::DISPLAY_NAME),
            sel!(toggleLogin:),
            rect(24.0, h - 386.0, 300.0, 22.0),
            t,
        );
        add(&login);
        let paste = checkbox(
            mtm,
            "Paste the transcript into the previous app",
            sel!(toggleAutoPaste:),
            rect(24.0, h - 414.0, 320.0, 22.0),
            t,
        );
        add(&paste);
        add(&button(
            mtm,
            "Accessibility Settings…",
            sel!(openAccessibility:),
            rect(350.0, h - 420.0, 200.0, 32.0),
            t,
        ));
        add(&note(
            "Auto-paste needs Accessibility permission. The transcript is always copied to the clipboard.",
            rect(44.0, h - 442.0, 500.0, 16.0),
        ));

        section("History", h - 474.0);
        add(&label(
            mtm,
            "Keep recordings",
            rect(24.0, h - 504.0, 120.0, 18.0),
            13.0,
            false,
        ));
        let items: Vec<&str> = RETENTION.iter().map(|r| r.1).collect();
        let retention = popup(
            mtm,
            &items,
            sel!(retentionChanged:),
            rect(150.0, h - 510.0, 160.0, 28.0),
            t,
        );
        add(&retention);
        add(&button(
            mtm,
            "Show in Finder",
            sel!(showHistoryFolder:),
            rect(390.0, h - 512.0, 160.0, 32.0),
            t,
        ));
        let usage = note("", rect(24.0, h - 548.0, w - 48.0, 30.0));
        add(&usage);

        add(&note(
            &format!(
                "Settings: {}   Vocabulary: {}",
                tilde(&config::config_path()),
                tilde(&config::phrases_path())
            ),
            rect(24.0, 56.0, w - 48.0, 16.0),
        ));
        add(&button(
            mtm,
            "Open Config File",
            sel!(openConfig:),
            rect(20.0, 16.0, 170.0, 32.0),
            t,
        ));
        add(&button(
            mtm,
            "Open Vocabulary",
            sel!(openVocabulary:),
            rect(196.0, 16.0, 170.0, 32.0),
            t,
        ));

        let catcher = KeyCatcher::new(mtm);
        add(&catcher);
        window.center();
        SettingsWin {
            window,
            shortcut,
            record,
            polish_shortcut,
            polish_record,
            message,
            im_status,
            im_button,
            icon,
            login,
            paste,
            retention,
            usage,
            catcher,
        }
    }

    pub(super) fn refresh_settings(&self) {
        let s = self.ivars().settings.borrow();
        let Some(s) = s.as_ref() else { return };
        let cfg = self.ivars().cfg.borrow();
        if !self.ivars().capturing.get() {
            s.shortcut
                .setStringValue(&NSString::from_str(&shortcut::label(&cfg.shortcut)));
            s.polish_shortcut
                .setStringValue(&NSString::from_str(&shortcut::label(&cfg.polish_shortcut)));
        }
        let is_tap = [&cfg.shortcut, &cfg.polish_shortcut]
            .iter()
            .any(|s| matches!(Trigger::parse(s), Some(Trigger::Tap { .. })));
        let allowed = tap::allowed();
        let status = match (allowed, is_tap, tap::installed()) {
            (true, true, true) => {
                "Input Monitoring: allowed · listening for the tap (listen-only)."
            }
            (true, _, _) => "Input Monitoring: allowed (used only by modifier-tap shortcuts).",
            (false, true, _) => "Input Monitoring: not allowed · the tap shortcut is inactive.",
            (false, false, _) => "Input Monitoring: not needed for key combinations.",
        };
        s.im_status.setStringValue(&NSString::from_str(status));
        s.im_status.setTextColor(Some(&*if !allowed && is_tap {
            NSColor::systemOrangeColor()
        } else {
            NSColor::secondaryLabelColor()
        }));
        s.im_button.setHidden(allowed);
        let idx = crate::icons::ICONS
            .iter()
            .position(|i| i.0 == cfg.icon)
            .unwrap_or(0);
        s.icon.selectItemAtIndex(idx as isize);
        let on = |b: bool| {
            if b {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            }
        };
        s.login.setState(on(config::launch_agent_path().exists()));
        s.paste.setState(on(cfg.auto_paste));
        let r = RETENTION
            .iter()
            .position(|r| r.0 == cfg.history_days)
            .unwrap_or(0);
        s.retention.selectItemAtIndex(r as isize);
        let (n, bytes) = history::usage();
        let noun = if n == 1 { "recording" } else { "recordings" };
        s.usage.setStringValue(&NSString::from_str(&format!("{n} {noun} · {} on disk · {}\nKept only on this Mac (not synced). Export a dataset from History.", human_bytes(bytes), tilde(&history::root()))));
    }

    pub(super) fn set_message(&self, text: &str, warn: bool) {
        if let Some(s) = self.ivars().settings.borrow().as_ref() {
            s.message.setStringValue(&NSString::from_str(text));
            s.message.setTextColor(Some(&*if warn {
                NSColor::systemOrangeColor()
            } else {
                NSColor::secondaryLabelColor()
            }));
        }
    }

    pub(super) fn grant_input_monitoring(&self) {
        if !tap::request() {
            // After the first prompt macOS only changes this in System Settings.
            open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent");
            self.set_message(
                &format!(
                    "Turn on {} under Input Monitoring. If macOS asks, let it quit and reopen {}.",
                    product::DISPLAY_NAME,
                    product::DISPLAY_NAME
                ),
                true,
            );
        }
        if tap::allowed() {
            self.register_shortcut();
        }
        self.refresh_settings();
    }

    // ---- shortcut recorder ----

    pub(super) fn record_shortcut(&self, polish: bool) {
        if self.ivars().capturing.get() {
            self.end_capture(None);
            return;
        }
        if !matches!(*self.ivars().phase.borrow(), Phase::Idle) {
            self.set_message("Finish the current dictation first.", true);
            return;
        }
        let s = self.ivars().settings.borrow();
        let Some(s) = s.as_ref() else { return };
        *self.ivars().fluidvoice.borrow_mut() = shortcut::fluidvoice_shortcuts();
        // The current shortcut would fire (or be swallowed by the system) while recording a new one.
        self.unregister_shortcut();
        self.ivars().capturing.set(true);
        self.ivars().capture_polish.set(polish);
        self.ivars().cap_tap.set(None);
        self.ivars().cap_pending.set(None);
        if polish {
            s.polish_shortcut
                .setStringValue(ns_string!("Type shortcut…"));
            s.polish_record.setTitle(ns_string!("Cancel"));
        } else {
            s.shortcut.setStringValue(ns_string!("Type shortcut…"));
            s.record.setTitle(ns_string!("Cancel"));
        }
        s.window.makeFirstResponder(Some(&s.catcher));
        self.set_message(RECORD_HINT, false);
    }

    /// Ends shortcut capture. `Some(msg)` keeps the new shortcut; `None` restores the old one.
    pub(super) fn end_capture(&self, saved: Option<(String, bool)>) {
        if !self.ivars().capturing.replace(false) {
            return;
        }
        self.ivars().cap_tap.set(None);
        self.ivars().cap_pending.set(None);
        self.register_shortcut();
        if let Some(s) = self.ivars().settings.borrow().as_ref() {
            s.record.setTitle(ns_string!("Record Shortcut"));
            s.polish_record
                .setTitle(ns_string!("Record Polish Shortcut"));
            s.window.makeFirstResponder(None);
        }
        self.refresh_settings();
        match saved {
            Some((msg, warn)) => self.set_message(&msg, warn),
            None => self.set_message("Kept the current shortcut.", false),
        }
    }

    /// Modifier changes while recording: shows held modifiers live, and detects a lone modifier tap.
    pub(super) fn captured_flags(&self, key: u16, flags: u64) {
        if !self.ivars().capturing.get() {
            return;
        }
        if let Some(s) = self.ivars().settings.borrow().as_ref() {
            let m = shortcut::mods_label(flags & shortcut::MODS);
            let field = if self.ivars().capture_polish.get() {
                &s.polish_shortcut
            } else {
                &s.shortcut
            };
            field.setStringValue(&NSString::from_str(&if m.is_empty() {
                "Type shortcut…".to_string()
            } else {
                format!("{m}…")
            }));
        }
        let Some(&(_, _, _, _, class)) = MOD_KEYS.iter().find(|m| m.0 == key) else {
            return;
        };
        let now = now_ms();
        if flags & class != 0 {
            let alone = flags & (shortcut::MODS | shortcut::FN) & !class == 0;
            self.ivars().cap_tap.set(alone.then_some((key, now)));
            if self
                .ivars()
                .cap_pending
                .get()
                .is_some_and(|(k, _)| k != key)
            {
                self.ivars().cap_pending.set(None);
            }
            return;
        }
        // Released: a tap if it was the only key, pressed briefly (the recorder is a little more lenient).
        let tapped = self
            .ivars()
            .cap_tap
            .take()
            .is_some_and(|(k, t)| k == key && now - t <= 800);
        if !tapped {
            return;
        }
        match self.ivars().cap_pending.take() {
            Some((k, released)) if k == key && now - released <= shortcut::DOUBLE_MS + 200 => {
                self.accept_tap(key, true)
            }
            _ => {
                self.ivars().cap_pending.set(Some((key, now)));
                unsafe {
                    let _: () = msg_send![self, performSelector: sel!(finishTapCapture:), withObject: Option::<&AnyObject>::None, afterDelay: 0.5f64];
                }
            }
        }
    }

    /// No second tap followed: it's a single tap.
    pub(super) fn finish_tap_capture(&self) {
        if !self.ivars().capturing.get() {
            return;
        }
        if let Some((key, released)) = self.ivars().cap_pending.get() {
            if now_ms() - released >= 450 {
                self.ivars().cap_pending.set(None);
                self.accept_tap(key, false);
            }
        }
    }

    fn accept_tap(&self, key: u16, double: bool) {
        let trigger = Trigger::Tap { key, double };
        let Some(text) = trigger.config_string() else {
            return;
        };
        let label = trigger.label();
        let polish = self.ivars().capture_polish.get();
        if let Some(s) = self.ivars().settings.borrow().as_ref() {
            if polish {
                s.polish_shortcut
                    .setStringValue(&NSString::from_str(&label));
            } else {
                s.shortcut.setStringValue(&NSString::from_str(&label));
            }
        }
        let other = {
            let cfg = self.ivars().cfg.borrow();
            if polish {
                cfg.shortcut.clone()
            } else {
                cfg.polish_shortcut.clone()
            }
        };
        if text == other {
            self.set_message(
                "The two shortcuts must be different. Try another key.",
                true,
            );
            return;
        }
        if !tap::allowed() && !tap::request() {
            self.end_capture(None);
            self.set_message(&format!("{label} needs Input Monitoring. Click Grant Input Monitoring…, allow {}, then record it again.", product::DISPLAY_NAME), true);
            return;
        }
        if polish {
            self.ivars().cfg.borrow_mut().polish_shortcut = text;
            self.save_cfg(&["polish_shortcut"]);
        } else {
            self.ivars().cfg.borrow_mut().shortcut = text;
            self.save_cfg(&["shortcut"]);
        }
        let warning = shortcut::check_tap(key, &self.ivars().fluidvoice.borrow());
        let msg = match warning {
            Some(w) => (format!("Saved {label}. Note: {w}"), true),
            None => (
                format!("Saved {label}. It works now; no restart needed."),
                false,
            ),
        };
        self.end_capture(Some(msg));
    }

    pub(super) fn captured_key(&self, key: u16, flags: u64) {
        if !self.ivars().capturing.get() {
            return;
        }
        self.ivars().cap_tap.set(None);
        self.ivars().cap_pending.set(None);
        let c = shortcut::Combo::new(key, flags);
        if c.key == shortcut::ESCAPE && c.mods == 0 {
            self.end_capture(None);
            return;
        }
        if let Some(s) = self.ivars().settings.borrow().as_ref() {
            if self.ivars().capture_polish.get() {
                s.polish_shortcut
                    .setStringValue(&NSString::from_str(&c.label()));
            } else {
                s.shortcut.setStringValue(&NSString::from_str(&c.label()));
            }
        }
        let verdict = shortcut::check(&c, &self.ivars().fluidvoice.borrow());
        let warning = match verdict {
            shortcut::Verdict::Refuse(why) => {
                self.set_message(&format!("{why} Try another, or Esc to cancel."), true);
                return;
            }
            shortcut::Verdict::Accept { warning } => warning,
        };
        let Some(text) = c.config_string() else {
            return;
        };
        let polish = self.ivars().capture_polish.get();
        let other = {
            let cfg = self.ivars().cfg.borrow();
            if polish {
                cfg.shortcut.clone()
            } else {
                cfg.polish_shortcut.clone()
            }
        };
        if text == other {
            self.set_message(
                "The two shortcuts must be different. Try another key.",
                true,
            );
            return;
        }
        let registered = match (self.ivars().hotkeys.get(), text.parse::<HotKey>()) {
            (Some(m), Ok(hk)) => m
                .register(hk)
                .map(|_| {
                    let _ = m.unregister(hk);
                    hk
                })
                .map_err(|e| e.to_string()),
            (None, _) => Err("global shortcuts are unavailable".into()),
            (_, Err(e)) => Err(e.to_string()),
        };
        match registered {
            Ok(_hk) => {
                if polish {
                    self.ivars().cfg.borrow_mut().polish_shortcut = text;
                    self.save_cfg(&["polish_shortcut"]);
                } else {
                    self.ivars().cfg.borrow_mut().shortcut = text;
                    self.save_cfg(&["shortcut"]);
                }
                let msg = match warning {
                    Some(w) => (format!("Saved {}. Note: {w}", c.label()), true),
                    None => (format!("Saved {}. It works now; no restart needed.", c.label()), false),
                };
                self.end_capture(Some(msg));
            }
            Err(e) => self.set_message(&format!("macOS refused {} ({e}); another app may own it. Try another, or Esc to cancel.", c.label()), true),
        }
    }

    pub(super) fn reset_shortcut(&self, polish: bool) {
        self.end_capture(None);
        if polish {
            self.ivars().cfg.borrow_mut().polish_shortcut = config::DEFAULT_POLISH_SHORTCUT.into();
            self.save_cfg(&["polish_shortcut"]);
        } else {
            self.ivars().cfg.borrow_mut().shortcut = config::DEFAULT_SHORTCUT.into();
            self.save_cfg(&["shortcut"]);
        }
        self.register_shortcut();
        self.refresh_settings();
        let text = if polish {
            config::DEFAULT_POLISH_SHORTCUT
        } else {
            config::DEFAULT_SHORTCUT
        };
        self.set_message(&format!("Reset to {}.", shortcut::label(text)), false);
    }

    // ---- other settings ----

    pub(super) fn icon_changed(&self) {
        let idx = self
            .ivars()
            .settings
            .borrow()
            .as_ref()
            .map(|s| s.icon.indexOfSelectedItem())
            .unwrap_or(0);
        if let Some(ic) = crate::icons::ICONS.get(idx.max(0) as usize) {
            self.ivars().cfg.borrow_mut().icon = ic.0.into();
            self.save_cfg(&["icon"]);
            self.load_icon();
            self.set_icon_state(IconState::Idle);
        }
    }

    pub(super) fn toggle_login(&self) {
        if let Err(e) = set_login_item(!config::launch_agent_path().exists()) {
            self.set_message(&format!("Start at login: {e}"), true);
        }
        self.refresh_settings();
    }

    pub(super) fn toggle_auto_paste(&self) {
        let on = !self.ivars().cfg.borrow().auto_paste;
        if on && !ax_trusted(true) {
            self.set_message(
                &format!(
                    "Allow {} in Privacy & Security > Accessibility, then tick the box again.",
                    product::DISPLAY_NAME
                ),
                true,
            );
            self.refresh_settings();
            return;
        }
        self.ivars().cfg.borrow_mut().auto_paste = on;
        self.save_cfg(&["auto_paste"]);
        self.refresh_settings();
    }

    pub(super) fn retention_changed(&self) {
        let idx = self
            .ivars()
            .settings
            .borrow()
            .as_ref()
            .map(|s| s.retention.indexOfSelectedItem())
            .unwrap_or(0);
        let (days, name) = RETENTION
            .get(idx.max(0) as usize)
            .copied()
            .unwrap_or(RETENTION[0]);
        let old = history::older_than(days).len();
        if old > 0 {
            // Shortening retention deletes data at once: ask first.
            let alert = NSAlert::new(self.mtm());
            alert.setMessageText(&NSString::from_str(&format!(
                "Delete {old} recordings older than {name}?"
            )));
            alert.setInformativeText(ns_string!(
                "Their audio and transcripts are deleted from this Mac. This can't be undone."
            ));
            alert.addButtonWithTitle(ns_string!("Delete"));
            alert.addButtonWithTitle(ns_string!("Cancel"));
            if alert.runModal() != NSAlertFirstButtonReturn {
                self.refresh_settings();
                return;
            }
        }
        self.ivars().cfg.borrow_mut().history_days = days;
        self.save_cfg(&["history_days"]);
        let pruned = history::prune(days);
        self.refresh_settings();
        if pruned > 0 {
            self.set_message(
                &format!("Deleted {pruned} recordings older than {name}."),
                false,
            );
        }
    }
}
