//! The menu-bar app: status item, global shortcut, recording HUD, result, Settings and History windows,
//! all native AppKit through objc2.

mod guard;
mod history_win;
mod hudpos;
mod paste;
mod settings;
mod tap;
mod ui;

use crate::capture::{Level, Recorder, read_level};
use crate::config::{self, BUNDLE_ID, Config};
use crate::history::{self, Entry, Version};
use crate::shortcut;
use crate::stt::{Choice, Pipeline, Transcript};
use global_hotkey::hotkey::{Code, HotKey};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
pub use guard::install_check;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Instant;
use ui::*;

fn ctl_name() -> Retained<NSString> {
    NSString::from_str(&format!(
        "{}.ctl{}",
        crate::product::BUNDLE_ID,
        config::instance()
    ))
}

/// What a job's audio step produced (the encoded take, or the existing history file for a re-run).
type Audio = Result<crate::audio::Encoded, String>;

/// A finished job: the history entry it belongs to, and the transcript or the error.
struct Outcome {
    id: String,
    /// Whether the completed text should be copied/pasted. History-only jobs open a result window instead.
    deliver: bool,
    result: Result<Transcript, String>,
}

enum Phase {
    Idle,
    Recording {
        rec: Recorder,
        started: Instant,
        entry: Entry,
        streamed: bool,
    },
    Transcribing {
        rx: Receiver<Outcome>,
        started: Instant,
        label: &'static str,
        cancel: Arc<AtomicBool>,
    },
}

struct Hud {
    panel: Retained<NSPanel>,
    dot: Retained<NSTextField>,
    title: Retained<NSTextField>,
    meter: Retained<NSLevelIndicator>,
    hint: Retained<NSTextField>,
}

struct ResultWin {
    window: Retained<NSWindow>,
    text: Retained<NSTextView>,
    status: Retained<NSTextField>,
    /// The history entry shown, so edits become its `final_text`.
    entry: RefCell<Option<String>>,
}

struct Items {
    toggle: Retained<NSMenuItem>,
    polish: Retained<NSMenuItem>,
    cancel: Retained<NSMenuItem>,
    show_last: Retained<NSMenuItem>,
}

pub struct Ivars {
    cfg: RefCell<Config>,
    phrases: RefCell<Arc<Vec<String>>>,
    pipeline: Arc<Pipeline>,
    level: Level,
    phase: RefCell<Phase>,
    prev_app: RefCell<Option<Retained<NSRunningApplication>>>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    status: OnceCell<Retained<NSStatusItem>>,
    icon: RefCell<Option<Retained<NSImage>>>,
    items: OnceCell<Items>,
    hud: OnceCell<Hud>,
    result: RefCell<Option<ResultWin>>,
    settings: RefCell<Option<settings::SettingsWin>>,
    history: RefCell<Option<history_win::HistoryWin>>,
    capturing: Cell<bool>,
    capture_polish: Cell<bool>,
    /// Recorder: a lone modifier currently down (key, ms) and a finished first tap awaiting a possible second.
    cap_tap: Cell<Option<(u16, u64)>>,
    cap_pending: Cell<Option<(u16, u64)>>,
    mic_live: Cell<bool>,
    fluidvoice: RefCell<Vec<shortcut::Combo>>,
    last_id: RefCell<Option<String>>,
    hotkeys: OnceCell<GlobalHotKeyManager>,
    main_hk: Cell<Option<HotKey>>,
    polish_hk: Cell<Option<HotKey>>,
    esc_hk: HotKey,
    esc_on: Cell<bool>,
    /// Set while the app itself moves the HUD, so only the user's drags are remembered.
    positioning_hud: Cell<bool>,
    paste: RefCell<Option<paste::PasteJob>>,
}

thread_local! {
    static DELEGATE: OnceCell<Retained<Delegate>> = const { OnceCell::new() };
}

fn with_delegate(f: impl FnOnce(&Delegate)) {
    DELEGATE.with(|d| {
        if let Some(d) = d.get() {
            f(d);
        }
    });
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; Delegate does not implement Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _n: &NSNotification) {
            self.setup();
        }
        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _n: &NSNotification) {
            self.commit_final();
        }
    }

    unsafe impl NSMenuDelegate for Delegate {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, _menu: &NSMenu) {
            self.refresh_menu();
        }
    }

    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, n: &NSNotification) {
            self.on_window_close(n);
        }
        #[unsafe(method(windowDidMove:))]
        fn window_did_move(&self, n: &NSNotification) {
            self.hud_moved(n);
        }
    }

    unsafe impl NSTableViewDataSource for Delegate {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _t: &NSTableView) -> NSInteger {
            self.history_rows()
        }
        #[unsafe(method_id(tableView:objectValueForTableColumn:row:))]
        fn object_value(&self, _t: &NSTableView, column: Option<&NSTableColumn>, row: NSInteger) -> Option<Retained<AnyObject>> {
            self.history_cell(column, row)
        }
    }

    unsafe impl NSControlTextEditingDelegate for Delegate {}

    unsafe impl NSTableViewDelegate for Delegate {
        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, _n: &NSNotification) {
            self.history_selection_changed();
        }
    }

    impl Delegate {
        // ---- menu ----
        #[unsafe(method(toggleRecording:))]
        fn a_toggle(&self, _s: Option<&AnyObject>) {
            self.toggle(false);
        }
        #[unsafe(method(togglePolishRecording:))]
        fn a_toggle_polish(&self, _s: Option<&AnyObject>) {
            self.toggle(true);
        }
        #[unsafe(method(cancelRecording:))]
        fn a_cancel(&self, _s: Option<&AnyObject>) {
            self.cancel();
        }
        #[unsafe(method(showLast:))]
        fn a_show_last(&self, _s: Option<&AnyObject>) {
            self.show_last();
        }
        #[unsafe(method(retryLast:))]
        fn a_retry(&self, _s: Option<&AnyObject>) {
            if let Some(e) = history::list().into_iter().find(|e| e.audio_path().exists()) {
                self.retranscribe(e);
            }
        }
        #[unsafe(method(transcribeFile:))]
        fn a_transcribe_file(&self, _s: Option<&AnyObject>) {
            self.transcribe_file();
        }
        #[unsafe(method(showSettings:))]
        fn a_settings(&self, _s: Option<&AnyObject>) {
            self.show_settings();
        }
        #[unsafe(method(showHistory:))]
        fn a_history(&self, _s: Option<&AnyObject>) {
            self.show_history();
        }
        #[unsafe(method(reloadSettings:))]
        fn a_reload(&self, _s: Option<&AnyObject>) {
            self.reload_settings();
        }
        #[unsafe(method(quit:))]
        fn a_quit(&self, _s: Option<&AnyObject>) {
            self.cancel();
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }

        // ---- result window ----
        #[unsafe(method(copyResult:))]
        fn a_copy_result(&self, _s: Option<&AnyObject>) {
            self.copy_result();
        }
        #[unsafe(method(closeResult:))]
        fn a_close_result(&self, _s: Option<&AnyObject>) {
            let window = self.ivars().result.borrow().as_ref().map(|r| r.window.clone());
            if let Some(w) = window {
                w.performClose(None);
            }
        }

        // ---- settings window ----
        #[unsafe(method(grantInputMonitoring:))]
        fn a_grant(&self, _s: Option<&AnyObject>) {
            self.grant_input_monitoring();
        }
        #[unsafe(method(finishTapCapture:))]
        fn a_finish_tap(&self, _s: Option<&AnyObject>) {
            self.finish_tap_capture();
        }
        #[unsafe(method(recordShortcut:))]
        fn a_record(&self, _s: Option<&AnyObject>) {
            self.record_shortcut(false);
        }
        #[unsafe(method(recordPolishShortcut:))]
        fn a_record_polish(&self, _s: Option<&AnyObject>) {
            self.record_shortcut(true);
        }
        #[unsafe(method(resetShortcut:))]
        fn a_reset(&self, _s: Option<&AnyObject>) {
            self.reset_shortcut(false);
        }
        #[unsafe(method(resetPolishShortcut:))]
        fn a_reset_polish(&self, _s: Option<&AnyObject>) {
            self.reset_shortcut(true);
        }
        #[unsafe(method(iconChanged:))]
        fn a_icon(&self, _s: Option<&AnyObject>) {
            self.icon_changed();
        }
        #[unsafe(method(toggleLogin:))]
        fn a_login(&self, _s: Option<&AnyObject>) {
            self.toggle_login();
        }
        #[unsafe(method(toggleAutoPaste:))]
        fn a_paste(&self, _s: Option<&AnyObject>) {
            self.toggle_auto_paste();
        }
        #[unsafe(method(openAccessibility:))]
        fn a_ax(&self, _s: Option<&AnyObject>) {
            open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility");
        }
        #[unsafe(method(retentionChanged:))]
        fn a_retention(&self, _s: Option<&AnyObject>) {
            self.retention_changed();
        }
        #[unsafe(method(showHistoryFolder:))]
        fn a_history_folder(&self, _s: Option<&AnyObject>) {
            let _ = std::fs::create_dir_all(history::root());
            reveal(&history::root());
        }
        #[unsafe(method(openConfig:))]
        fn a_open_config(&self, _s: Option<&AnyObject>) {
            open_text(&config::config_path());
        }
        #[unsafe(method(openVocabulary:))]
        fn a_open_vocab(&self, _s: Option<&AnyObject>) {
            let p = config::phrases_path();
            if !p.exists() {
                let _ = std::fs::create_dir_all(p.parent().unwrap());
                let _ = std::fs::write(&p, "# Shared speech-to-text vocabulary. One phrase per line; '#' starts a comment.\n");
            }
            open_text(&p);
        }

        // ---- history window ----
        #[unsafe(method(searchChanged:))]
        fn a_search(&self, _s: Option<&AnyObject>) {
            self.history_filter();
        }
        #[unsafe(method(historyPlay:))]
        fn a_play(&self, _s: Option<&AnyObject>) {
            self.history_play();
        }
        #[unsafe(method(historyCopy:))]
        fn a_hcopy(&self, _s: Option<&AnyObject>) {
            self.history_copy();
        }
        #[unsafe(method(historyRetranscribe:))]
        fn a_hretry(&self, _s: Option<&AnyObject>) {
            if let Some(e) = self.history_selected() {
                self.retranscribe(e);
            }
        }
        #[unsafe(method(historyPolish:))]
        fn a_hpolish(&self, _s: Option<&AnyObject>) {
            if let Some(e) = self.history_selected() {
                self.polish_history(e);
            }
        }
        #[unsafe(method(historyReveal:))]
        fn a_hreveal(&self, _s: Option<&AnyObject>) {
            if let Some(e) = self.history_selected() {
                reveal(&e.audio_path());
            }
        }
        #[unsafe(method(historyDelete:))]
        fn a_hdelete(&self, _s: Option<&AnyObject>) {
            self.history_delete();
        }
        #[unsafe(method(historyExport:))]
        fn a_hexport(&self, _s: Option<&AnyObject>) {
            self.history_export();
        }

        // ---- plumbing ----
        #[unsafe(method(tick:))]
        fn a_tick(&self, _t: Option<&AnyObject>) {
            self.tick();
        }
        #[unsafe(method(pasteFocus:))]
        fn a_paste_focus(&self, _s: Option<&AnyObject>) {
            self.paste_focus();
        }
        #[unsafe(method(pasteVerify:))]
        fn a_paste_verify(&self, _s: Option<&AnyObject>) {
            self.paste_verify();
        }
        #[unsafe(method(resetHudPosition:))]
        fn a_reset_hud(&self, _s: Option<&AnyObject>) {
            self.reset_hud_position();
        }
        #[unsafe(method(hidePolishNotice:))]
        fn a_hide_polish_notice(&self, _s: Option<&AnyObject>) {
            if matches!(*self.ivars().phase.borrow(), Phase::Idle) {
                if let Some(hud) = self.ivars().hud.get() {
                    hud.panel.orderOut(None);
                }
            }
        }
        #[unsafe(method(remoteCommand:))]
        fn a_remote(&self, n: &NSNotification) {
            let cmd = n.object().and_then(|o| o.downcast::<NSString>().ok()).map(|s| s.to_string());
            match cmd.as_deref() {
                Some("toggle") => self.toggle(false),
                Some("cancel") => self.cancel(),
                Some("settings") => self.show_settings(),
                Some("history") => self.show_history(),
                Some("locate") => self.log_status_frame(),
                Some("show-last") => self.show_last(),
                // Test instances only: move the HUD as a drag would, to check that its position is saved.
                Some("nudge-hud") if !config::instance().is_empty() => {
                    if let Some(h) = self.ivars().hud.get() {
                        let o = h.panel.frame().origin;
                        h.panel.setFrameOrigin(NSPoint::new(o.x - 200.0, o.y - 100.0));
                    }
                }
                Some("close") => self.close_windows(),
                Some(c) if c.starts_with("transcribe:") && matches!(*self.ivars().phase.borrow(), Phase::Idle) => self.transcribe_path(c["transcribe:".len()..].into()),
                Some("record-shortcut") => {
                    self.show_settings();
                    self.record_shortcut(false);
                }
                _ => {}
            }
        }
    }
);

/// An NSView that receives key events while the Settings window records a shortcut.
pub struct KeyCatcherIvars;

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = KeyCatcherIvars]
    struct KeyCatcher;

    unsafe impl NSObjectProtocol for KeyCatcher {}

    impl KeyCatcher {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }
        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            with_delegate(|d| {
                d.captured_key(e.keyCode(), e.modifierFlags().0 as u64);
            });
        }
        #[unsafe(method(performKeyEquivalent:))]
        fn key_equivalent(&self, e: &NSEvent) -> bool {
            let mut handled = false;
            with_delegate(|d| {
                if d.ivars().capturing.get() {
                    d.captured_key(e.keyCode(), e.modifierFlags().0 as u64);
                    handled = true;
                }
            });
            handled
        }
        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, e: &NSEvent) {
            with_delegate(|d| d.captured_flags(e.keyCode(), e.modifierFlags().0 as u64));
        }
    }
);

impl KeyCatcher {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(KeyCatcherIvars);
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 1.0, 1.0)] }
    }
}

impl Delegate {
    fn new(mtm: MainThreadMarker, cfg: Config) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            cfg: RefCell::new(cfg),
            phrases: RefCell::new(Arc::new(Vec::new())),
            pipeline: Arc::new(Pipeline::new()),
            level: Default::default(),
            phase: RefCell::new(Phase::Idle),
            prev_app: RefCell::new(None),
            timer: RefCell::new(None),
            status: OnceCell::new(),
            icon: RefCell::new(None),
            items: OnceCell::new(),
            hud: OnceCell::new(),
            result: RefCell::new(None),
            settings: RefCell::new(None),
            history: RefCell::new(None),
            capturing: Cell::new(false),
            capture_polish: Cell::new(false),
            cap_tap: Cell::new(None),
            cap_pending: Cell::new(None),
            mic_live: Cell::new(false),
            fluidvoice: RefCell::new(Vec::new()),
            last_id: RefCell::new(None),
            hotkeys: OnceCell::new(),
            main_hk: Cell::new(None),
            polish_hk: Cell::new(None),
            esc_hk: HotKey::new(None, Code::Escape),
            esc_on: Cell::new(false),
            positioning_hud: Cell::new(false),
            paste: RefCell::new(None),
        });
        unsafe { msg_send![super(this), init] }
    }

    fn target(&self) -> &AnyObject {
        self.as_ref()
    }

    fn setup(&self) {
        let mtm = self.mtm();
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let menu = NSMenu::new(mtm);
        menu.setDelegate(Some(ProtocolObject::from_ref(self)));
        menu.setAutoenablesItems(false);
        let add = |title: &str, action: objc2::runtime::Sel, key: &str| -> Retained<NSMenuItem> {
            let it = menu_item(mtm, title, action, key, self.target());
            menu.addItem(&it);
            it
        };
        let toggle = add("Start Dictation", sel!(toggleRecording:), "");
        let polish = add(
            "Start Dictation with Polish",
            sel!(togglePolishRecording:),
            "",
        );
        let cancel = add("Cancel Recording (esc)", sel!(cancelRecording:), "");
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let show_last = add("Show Last Transcript", sel!(showLast:), "");
        add("Retry Last Recording", sel!(retryLast:), "");
        add("Transcribe File…", sel!(transcribeFile:), "");
        add("History…", sel!(showHistory:), "y");
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        add("Settings…", sel!(showSettings:), ",");
        add("Reload Settings", sel!(reloadSettings:), "");
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        add(
            &format!("Quit {}", crate::product::DISPLAY_NAME),
            sel!(quit:),
            "q",
        );
        item.setMenu(Some(&menu));
        if hidden_ui() {
            item.setVisible(false);
        }
        let _ = self.ivars().items.set(Items {
            toggle,
            polish,
            cancel,
            show_last,
        });
        let _ = self.ivars().status.set(item);
        self.load_icon();
        self.set_icon_state(IconState::Idle);

        match GlobalHotKeyManager::new() {
            Ok(m) => {
                let _ = self.ivars().hotkeys.set(m);
            }
            Err(e) => eprintln!("hotkeys unavailable: {e}"),
        }
        GlobalHotKeyEvent::set_event_handler(Some(|e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed {
                with_delegate(|d| d.on_hotkey(e.id));
            }
        }));
        self.register_shortcut();

        unsafe {
            NSDistributedNotificationCenter::defaultCenter().addObserver_selector_name_object(
                self.target(),
                sel!(remoteCommand:),
                Some(&ctl_name()),
                None,
            );
        }
        self.ivars().pipeline.stt.token.warm();
        self.ivars()
            .pipeline
            .warm_polish(&self.ivars().cfg.borrow());
        // First run: no Speech resource is configured yet, so say where to set one.
        let hint = crate::stt::setup_hint(&self.ivars().cfg.borrow());
        if let Some(hint) = hint {
            eprintln!("{} {hint}", stamp());
            self.show_result(None, "", &hint, false);
        }
        // Grants are tied to the ad-hoc signature, so each reinstall can drop them: log what this build has (no prompts).
        eprintln!(
            "{} {} {} launched: input_monitoring={} accessibility={}",
            stamp(),
            crate::product::BINARY_NAME,
            env!("CARGO_PKG_VERSION"),
            if tap::allowed() { "granted" } else { "missing" },
            if ax_trusted(false) {
                "granted"
            } else {
                "missing"
            }
        );
        // Seal audio left by a crash before any new recording can start, then prune in the background.
        let recovered = history::recover();
        if recovered > 0 {
            eprintln!(
                "{} history: recovered {recovered} interrupted recording(s)",
                stamp()
            );
        }
        let days = self.ivars().cfg.borrow().history_days;
        std::thread::spawn(move || {
            let pruned = history::prune(days);
            if pruned > 0 {
                eprintln!("{} history: pruned {pruned}", stamp());
            }
        });
        eprintln!(
            "{} started (shortcut {}, polish {})",
            stamp(),
            self.ivars().cfg.borrow().shortcut,
            self.ivars().cfg.borrow().polish_shortcut
        );
    }

    /// Logs where the status item is on screen (for `screencapture -R` in docs and tests).
    fn log_status_frame(&self) {
        if let Some(w) = self
            .ivars()
            .status
            .get()
            .and_then(|i| i.button(self.mtm()))
            .and_then(|b| b.window())
        {
            let f = w.frame();
            let screen_h = NSScreen::mainScreen(self.mtm())
                .map(|s| s.frame().size.height)
                .unwrap_or(0.0);
            eprintln!(
                "{} status item at x={:.0} y={:.0} w={:.0} h={:.0} (top-left origin)",
                stamp(),
                f.origin.x,
                screen_h - f.origin.y - f.size.height,
                f.size.width,
                f.size.height
            );
        }
    }

    /// Activates both configured shortcuts: global hotkeys for combinations, one event tap for modifier taps.
    fn register_shortcut(&self) {
        self.unregister_shortcut();
        if hidden_ui() {
            return;
        }
        let cfg = self.ivars().cfg.borrow();
        let configured = [
            (cfg.shortcut.clone(), false),
            (cfg.polish_shortcut.clone(), true),
        ];
        drop(cfg);
        let mut taps = Vec::new();
        let mut errors = Vec::new();
        for (s, polish) in configured {
            let result: Result<(), String> = match shortcut::Trigger::parse(&s) {
                Some(shortcut::Trigger::Tap { key, double }) => {
                    if tap::allowed() {
                        taps.push((key, double, polish));
                        Ok(())
                    } else {
                        Err(format!(
                            "Input Monitoring is off for this build of {}. Grant it in System Settings > Privacy & Security > Input Monitoring",
                            crate::product::DISPLAY_NAME
                        ))
                    }
                }
                Some(shortcut::Trigger::Combo(_)) => match self.ivars().hotkeys.get() {
                    None => Err("global shortcuts are unavailable".into()),
                    Some(m) => s
                        .parse::<HotKey>()
                        .map_err(|e| e.to_string())
                        .and_then(|hk| m.register(hk).map(|_| hk).map_err(|e| e.to_string()))
                        .map(|hk| {
                            if polish {
                                self.ivars().polish_hk.set(Some(hk))
                            } else {
                                self.ivars().main_hk.set(Some(hk))
                            }
                        }),
                },
                None => Err("the saved shortcut is invalid".into()),
            };
            if let Err(e) = result {
                eprintln!("{} shortcut {s} not active: {e}", stamp());
                errors.push(format!("{} isn't active: {e}", shortcut::label(&s)));
            }
        }
        if !taps.is_empty()
            && let Err(e) = tap::install(&taps)
        {
            eprintln!("{} tap shortcut not active: {e}", stamp());
            errors.push(format!("The modifier-tap shortcut isn't active: {e}"));
        }
        if let Some(error) = errors.first() {
            self.show_settings();
            self.set_message(error, true);
        }
    }

    fn unregister_shortcut(&self) {
        if let (Some(m), Some(old)) = (self.ivars().hotkeys.get(), self.ivars().main_hk.take()) {
            let _ = m.unregister(old);
        }
        if let (Some(m), Some(old)) = (self.ivars().hotkeys.get(), self.ivars().polish_hk.take()) {
            let _ = m.unregister(old);
        }
        tap::uninstall();
    }

    fn on_hotkey(&self, id: u32) {
        if self.ivars().main_hk.get().is_some_and(|h| h.id() == id) {
            self.toggle(false);
        } else if self.ivars().polish_hk.get().is_some_and(|h| h.id() == id) {
            self.toggle(true);
        } else if id == self.ivars().esc_hk.id() {
            self.cancel();
        }
    }

    fn set_esc(&self, on: bool) {
        if hidden_ui() {
            return;
        }
        let Some(m) = self.ivars().hotkeys.get() else {
            return;
        };
        if on != self.ivars().esc_on.get() {
            let r = if on {
                m.register(self.ivars().esc_hk)
            } else {
                m.unregister(self.ivars().esc_hk)
            };
            if r.is_ok() {
                self.ivars().esc_on.set(on);
            }
        }
    }

    fn load_icon(&self) {
        let name = self.ivars().cfg.borrow().icon.clone();
        *self.ivars().icon.borrow_mut() = Some(template_image(&crate::icons::svg(&name), 18.0));
    }

    fn set_icon_state(&self, state: IconState) {
        let Some(button) = self.ivars().status.get().and_then(|i| i.button(self.mtm())) else {
            return;
        };
        let icon = self.ivars().icon.borrow();
        let Some(glyph) = icon.as_ref() else { return };
        let img = match state {
            IconState::Idle => glyph.clone(),
            IconState::Recording => with_dot(glyph, &NSColor::systemRedColor()),
            IconState::Busy => with_dot(glyph, &NSColor::systemBlueColor()),
        };
        button.setImage(Some(&img));
    }

    fn refresh_menu(&self) {
        let Some(it) = self.ivars().items.get() else {
            return;
        };
        let (recording, busy) = match &*self.ivars().phase.borrow() {
            Phase::Idle => (false, false),
            Phase::Recording { .. } => (true, false),
            Phase::Transcribing { .. } => (false, true),
        };
        let label = shortcut::label(&self.ivars().cfg.borrow().shortcut);
        let title = if recording {
            format!("Stop and Transcribe ({label})")
        } else {
            format!("Start Dictation ({label})")
        };
        it.toggle.setTitle(&NSString::from_str(&title));
        it.toggle.setEnabled(!busy);
        let polish_label = shortcut::label(&self.ivars().cfg.borrow().polish_shortcut);
        let polish_title = if recording {
            format!("Stop and Polish ({polish_label})")
        } else {
            format!("Start Dictation; stop to Polish ({polish_label})")
        };
        it.polish.setTitle(&NSString::from_str(&polish_title));
        it.polish.setEnabled(!busy);
        it.cancel.setTitle(if busy {
            ns_string!("Cancel Transcription (esc)")
        } else {
            ns_string!("Cancel Recording (esc)")
        });
        it.cancel.setEnabled(recording || busy);
        it.show_last.setEnabled(true);
    }

    fn save_cfg(&self, keys: &[&str]) {
        if let Err(e) = self.ivars().cfg.borrow().save_keys(keys) {
            eprintln!("settings not saved: {e}");
        }
    }

    fn reload_settings(&self) {
        match Config::load() {
            Ok(c) => {
                *self.ivars().cfg.borrow_mut() = c;
                self.register_shortcut();
                self.load_icon();
                self.set_icon_state(IconState::Idle);
                self.refresh_settings();
            }
            Err(e) => self.show_result(None, "", &format!("Settings not reloaded: {e}"), true),
        }
    }

    // ---- recording state machine ----

    fn toggle(&self, polish: bool) {
        if self.ivars().capturing.get() {
            return;
        }
        let (recording, idle) = match &*self.ivars().phase.borrow() {
            Phase::Recording { .. } => (true, false),
            Phase::Idle => (false, true),
            Phase::Transcribing { .. } => (false, false),
        };
        if recording {
            self.stop(polish);
        } else if idle {
            self.start();
        }
    }

    fn start(&self) {
        let mtm = self.mtm();
        self.commit_final();
        *self.ivars().phrases.borrow_mut() = Arc::new(if self.ivars().cfg.borrow().use_phrases {
            config::load_phrases()
        } else {
            Vec::new()
        });
        let front = NSWorkspace::sharedWorkspace().frontmostApplication();
        let mine = NSRunningApplication::currentApplication();
        *self.ivars().prev_app.borrow_mut() =
            front.filter(|a| a.processIdentifier() != mine.processIdentifier());
        if let Some(app) = self.ivars().prev_app.borrow().as_ref()
            && !hidden_ui()
            && self.ivars().cfg.borrow().auto_paste
            && ax_trusted(false)
        {
            paste::wake_paste_target(app.processIdentifier());
        }
        // Audio goes to history from the first block; if that fails the take still runs in memory.
        let entry = Entry::new("microphone");
        let file = entry
            .begin()
            .map_err(|e| eprintln!("{} history unavailable, recording in memory: {e}", stamp()))
            .ok();
        let streamed = file.is_some();
        match Recorder::start(self.ivars().level.clone(), file) {
            Ok(rec) => {
                *self.ivars().phase.borrow_mut() = Phase::Recording {
                    rec,
                    started: Instant::now(),
                    entry,
                    streamed,
                }
            }
            Err(e) => {
                if streamed {
                    let _ = std::fs::remove_file(entry.part_path());
                    let _ = std::fs::remove_file(entry.dir().join(format!("{}.json", entry.id)));
                }
                self.show_result(None, "", &e, true);
                return;
            }
        }
        self.ivars().pipeline.stt.token.warm();
        self.ivars()
            .pipeline
            .warm_polish(&self.ivars().cfg.borrow());
        self.set_esc(true);
        self.set_icon_state(IconState::Recording);
        let hud = self.hud(mtm);
        hud.meter.setHidden(false);
        self.ivars().mic_live.set(false);
        hud.dot.setTextColor(Some(&NSColor::systemOrangeColor()));
        let cfg = self.ivars().cfg.borrow();
        hud.hint.setStringValue(&NSString::from_str(&format!(
            "{} raw  ·  {} polish  ·  esc cancel",
            shortcut::label(&cfg.shortcut),
            shortcut::label(&cfg.polish_shortcut)
        )));
        self.show_hud(&hud.panel);
        self.start_timer();
        self.tick();
    }

    fn stop(&self, polish: bool) {
        let phase = std::mem::replace(&mut *self.ivars().phase.borrow_mut(), Phase::Idle);
        let Phase::Recording {
            rec,
            entry,
            streamed,
            ..
        } = phase
        else {
            return;
        };
        self.set_esc(false);
        let encoder = rec.stop(); // microphone closed here, on the main thread
        let audio = move || encoder.join().map_err(|_| "encoder failed".to_string());
        self.begin_job(
            if polish {
                "Transcribing and polishing…"
            } else {
                "Transcribing…"
            },
            entry,
            JobKind::New { streamed },
            polish,
            audio,
        );
    }

    fn transcribe_file(&self) {
        let mtm = self.mtm();
        NSApplication::sharedApplication(mtm).activate();
        let panel = NSOpenPanel::openPanel(mtm);
        panel.setCanChooseDirectories(false);
        panel.setAllowsMultipleSelection(false);
        if panel.runModal() != NSModalResponseOK {
            return;
        }
        let Some(path) = panel.URL().and_then(|u| u.path()) else {
            return;
        };
        self.transcribe_path(std::path::PathBuf::from(path.to_string()));
    }

    /// Encodes an audio file straight into a new history entry, then transcribes it.
    fn transcribe_path(&self, path: std::path::PathBuf) {
        let entry = Entry::new("file");
        let file = entry
            .begin()
            .map_err(|e| eprintln!("{} history unavailable, encoding in memory: {e}", stamp()))
            .ok();
        let streamed = file.is_some();
        self.begin_job(
            "Transcribing file…",
            entry,
            JobKind::New { streamed },
            false,
            move || crate::audio::encode_file(&path, file),
        );
    }

    fn retranscribe(&self, e: Entry) {
        let path = e.audio_path();
        let audio = move || {
            path.metadata()
                .map(|m| crate::audio::Encoded {
                    bytes: None,
                    len: m.len(),
                    seconds: 0.0,
                    peak: 1.0,
                })
                .map_err(|e| format!("Recording not found: {e}"))
        };
        self.begin_job("Transcribing again…", e, JobKind::Again, false, audio);
    }

    fn polish_history(&self, entry: Entry) {
        if !matches!(*self.ivars().phase.borrow(), Phase::Idle) {
            return;
        }
        let input = entry.text().to_string();
        if input.is_empty() {
            self.show_result(
                Some(&entry.id),
                "",
                "This recording has no transcript to polish yet.",
                true,
            );
            return;
        }
        let (tx, rx) = mpsc::channel();
        let pipeline = self.ivars().pipeline.clone();
        let cfg = self.ivars().cfg.borrow().clone();
        let phrases = Arc::new(if cfg.use_phrases {
            config::load_phrases()
        } else {
            Vec::new()
        });
        let id = entry.id.clone();
        std::thread::spawn(move || {
            let outcome = objc2::rc::autoreleasepool(|_| {
                let engine = entry
                    .versions
                    .last()
                    .map(|v| {
                        if v.model.starts_with("MAI-") {
                            crate::stt::Engine::Mai
                        } else {
                            crate::stt::Engine::Fast
                        }
                    })
                    .unwrap_or(crate::stt::Engine::Mai);
                let source = entry.versions.last().cloned().unwrap_or_default();
                let raw = entry.raw_text.clone().unwrap_or_else(|| input.clone());
                let result = pipeline.polish_text(&cfg, &input);
                let hash = history::phrases_hash(&phrases);
                history::update(&id, |e| {
                    let mut version = Version {
                        at: history::now_iso(),
                        model: source.model.clone(),
                        fell_back: source.fell_back.clone(),
                        style: "verbatim".into(),
                        locale: source.locale.clone(),
                        phrases_count: phrases.len(),
                        phrases_hash: hash,
                        raw_text: Some(raw.clone()),
                        polish_input_text: Some(input.clone()),
                        ..Default::default()
                    };
                    match &result {
                        Ok(output) => {
                            version.polished_text = Some(output.text.clone());
                            version.polish_model = Some(output.model.clone());
                            version.polish_auth_ms = output.auth_ms;
                            version.polish_request_ms = output.request_ms;
                            e.polished_text = Some(output.text.clone());
                            e.final_text = Some(output.text.clone());
                            e.edited = false;
                        }
                        Err(error) => version.polish_error = Some(error.clone()),
                    }
                    e.versions.push(version);
                });
                let transcript = match result {
                    Ok(output) => Transcript {
                        raw_text: raw,
                        text: output.text,
                        engine,
                        fell_back: source.fell_back,
                        auth_ms: 0,
                        request_ms: 0,
                        audio_seconds: entry.duration_s,
                        polish_model: Some(output.model),
                        polish_auth_ms: output.auth_ms,
                        polish_request_ms: output.request_ms,
                        polish_error: None,
                    },
                    Err(error) => Transcript {
                        raw_text: raw,
                        text: input,
                        engine,
                        fell_back: source.fell_back,
                        auth_ms: 0,
                        request_ms: 0,
                        audio_seconds: entry.duration_s,
                        polish_model: None,
                        polish_auth_ms: 0,
                        polish_request_ms: 0,
                        polish_error: Some(error),
                    },
                };
                Outcome {
                    id,
                    deliver: false,
                    result: Ok(transcript),
                }
            });
            let _ = tx.send(outcome);
        });
        let cancel = Arc::new(AtomicBool::new(false));
        *self.ivars().phase.borrow_mut() = Phase::Transcribing {
            rx,
            started: Instant::now(),
            label: "Polishing saved transcript…",
            cancel,
        };
        self.set_icon_state(IconState::Busy);
        let mtm = self.mtm();
        let hud = self.hud(mtm);
        hud.meter.setHidden(true);
        hud.dot.setTextColor(Some(&NSColor::systemBlueColor()));
        hud.hint
            .setStringValue(ns_string!("esc returns to History · the original is saved"));
        self.set_esc(true);
        self.show_hud(&hud.panel);
        self.start_timer();
        self.tick();
    }

    /// Runs `audio` then the pipeline on a worker thread, recording everything in history; `tick` collects the result.
    fn begin_job(
        &self,
        label: &'static str,
        entry: Entry,
        kind: JobKind,
        polish: bool,
        audio: impl FnOnce() -> Audio + Send + 'static,
    ) {
        if !matches!(*self.ivars().phase.borrow(), Phase::Idle) {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let rx = self.spawn_job(entry, kind, polish, audio, cancel.clone());
        *self.ivars().phase.borrow_mut() = Phase::Transcribing {
            rx,
            started: Instant::now(),
            label,
            cancel,
        };
        self.set_icon_state(IconState::Busy);
        let mtm = self.mtm();
        let hud = self.hud(mtm);
        hud.meter.setHidden(true);
        hud.dot.setTextColor(Some(&NSColor::systemBlueColor()));
        hud.hint.setStringValue(ns_string!(
            "esc cancel  ·  the recording is saved in History"
        ));
        self.set_esc(true);
        self.show_hud(&hud.panel);
        self.start_timer();
        self.tick();
    }

    fn spawn_job(
        &self,
        mut entry: Entry,
        kind: JobKind,
        polish: bool,
        audio: impl FnOnce() -> Audio + Send + 'static,
        cancel: Arc<AtomicBool>,
    ) -> Receiver<Outcome> {
        let (tx, rx) = mpsc::channel();
        let pipeline = self.ivars().pipeline.clone();
        let cfg = self.ivars().cfg.borrow().clone();
        let phrases = self.ivars().phrases.borrow().clone();
        std::thread::spawn(move || {
            // Security.framework (TLS trust) autoreleases on this thread; drain it per job.
            let outcome = objc2::rc::autoreleasepool(|_| {
                let id = entry.id.clone();
                let result = (|| -> Result<Transcript, String> {
                    let enc = match audio() {
                        Ok(a) => a,
                        Err(e) => {
                            if let JobKind::New { streamed: true } = kind {
                                let _ = history::seal_audio(&entry);
                            }
                            entry.status = "failed".into();
                            history::save_new(&entry);
                            return Err(e);
                        }
                    };
                    // Where the audio is uploaded from: always the history file when there is one.
                    let mut on_disk = entry.audio_path();
                    if let JobKind::New { streamed } = kind {
                        // The audio is on disk before anything is uploaded.
                        let saved = match (&enc.bytes, streamed) {
                            (_, true) => history::seal_audio(&entry),
                            (Some(b), false) => history::write_audio(&entry, b),
                            (None, false) => Ok(()),
                        };
                        if let Err(e) = saved {
                            eprintln!("history: audio not sealed: {e}");
                            if streamed {
                                on_disk = entry.part_path();
                            }
                        }
                        entry.stopped_at = Some(history::now_iso());
                        entry.duration_s = (enc.seconds * 10.0).round() / 10.0;
                        entry.audio_bytes = enc.len;
                        entry.status = if cancel.load(Ordering::Relaxed) {
                            "cancelled"
                        } else {
                            "recorded"
                        }
                        .into();
                        history::save_new(&entry);
                        if cancel.load(Ordering::Relaxed) {
                            return Err("Cancelled; the recording is in History.".into());
                        }
                    }
                    if enc.peak == 0.0 {
                        let msg = format!(
                            "No sound was captured. Check System Settings > Privacy & Security > Microphone for {}, and the input device in Sound settings.",
                            crate::product::DISPLAY_NAME
                        );
                        history::update(&id, |e| e.status = "failed".into());
                        return Err(msg.into());
                    }
                    let upload = match (&enc.bytes, on_disk.exists()) {
                        (_, true) => crate::stt::Audio::File(&on_disk),
                        (Some(b), false) => crate::stt::Audio::Bytes(b),
                        (None, false) => return Err("The recording file is missing.".into()),
                    };
                    let hash = history::phrases_hash(&phrases);
                    let r = pipeline.run(upload, enc.seconds, Choice::Auto, &cfg, &phrases, polish);
                    let cancelled = cancel.load(Ordering::Relaxed);
                    history::update(&id, |e| {
                        let mut v = Version {
                            at: history::now_iso(),
                            style: if polish {
                                "verbatim".into()
                            } else {
                                cfg.style.clone()
                            },
                            locale: cfg.locale.clone(),
                            phrases_count: phrases.len(),
                            phrases_hash: hash.clone(),
                            ..Default::default()
                        };
                        match &r {
                            Ok(t) => {
                                v.model = t.engine.model().into();
                                v.fell_back = t.fell_back.clone();
                                v.auth_ms = t.auth_ms;
                                v.request_ms = t.request_ms;
                                v.raw_text = Some(t.raw_text.clone());
                                v.polish_model = t.polish_model.clone();
                                v.polish_auth_ms = t.polish_auth_ms;
                                v.polish_request_ms = t.polish_request_ms;
                                v.polish_input_text = polish.then(|| t.raw_text.clone());
                                v.polished_text = t.polish_model.as_ref().map(|_| t.text.clone());
                                v.polish_error = t.polish_error.clone();
                                e.raw_text = Some(t.raw_text.clone());
                                e.polished_text = v.polished_text.clone();
                                if !e.edited {
                                    e.final_text = Some(t.text.clone());
                                }
                                if e.duration_s == 0.0 {
                                    e.duration_s = (t.audio_seconds * 10.0).round() / 10.0;
                                }
                                e.status = if cancelled {
                                    "cancelled"
                                } else {
                                    "transcribed"
                                }
                                .into();
                            }
                            Err(err) => {
                                v.error = Some(err.to_string());
                                if e.raw_text.is_none() {
                                    e.status = "failed".into();
                                }
                            }
                        }
                        e.versions.push(v);
                    });
                    r.map_err(|e| e.to_string())
                })();
                Outcome {
                    id,
                    deliver: true,
                    result,
                }
            });
            let _ = tx.send(outcome);
        });
        rx
    }

    fn cancel(&self) {
        if self.ivars().capturing.get() {
            return;
        }
        let phase = std::mem::replace(&mut *self.ivars().phase.borrow_mut(), Phase::Idle);
        match phase {
            Phase::Recording {
                rec,
                entry,
                streamed,
                ..
            } => {
                // Kept in History as "cancelled"; nothing is uploaded.
                let encoder = rec.stop();
                let audio = move || encoder.join().map_err(|_| "encoder failed".to_string());
                let _ = self.spawn_job(
                    entry,
                    JobKind::New { streamed },
                    false,
                    audio,
                    Arc::new(AtomicBool::new(true)),
                );
            }
            Phase::Transcribing { cancel, .. } => cancel.store(true, Ordering::Relaxed),
            Phase::Idle => return,
        }
        self.end_ui();
    }

    fn end_ui(&self) {
        self.set_esc(false);
        if let Some(t) = self.ivars().timer.borrow_mut().take() {
            t.invalidate();
        }
        if let Some(h) = self.ivars().hud.get() {
            h.panel.orderOut(None);
        }
        self.set_icon_state(IconState::Idle);
        release_memory();
    }

    fn start_timer(&self) {
        if self.ivars().timer.borrow().is_some() {
            return;
        }
        let t = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                0.1,
                self.target(),
                sel!(tick:),
                None,
                true,
            )
        };
        unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes) };
        *self.ivars().timer.borrow_mut() = Some(t);
    }

    fn tick(&self) {
        let mtm = self.mtm();
        enum Next {
            Nothing,
            AutoStop,
            Done(Outcome, Instant),
        }
        let next = {
            let phase = self.ivars().phase.borrow();
            let hud = self.hud(mtm);
            match &*phase {
                Phase::Idle => Next::Nothing,
                Phase::Recording { started, .. } => {
                    let s = started.elapsed().as_secs();
                    let level = read_level(&self.ivars().level);
                    if level < 0.0 {
                        hud.dot.setTextColor(Some(&NSColor::systemOrangeColor()));
                        hud.title.setStringValue(ns_string!("Starting microphone…"));
                    } else {
                        if !self.ivars().mic_live.replace(true) {
                            hud.dot.setTextColor(Some(&NSColor::systemRedColor()));
                            eprintln!(
                                "{} microphone live after {} ms",
                                stamp(),
                                started.elapsed().as_millis()
                            );
                        }
                        hud.title.setStringValue(&NSString::from_str(&format!(
                            "Recording  {}:{:02}",
                            s / 60,
                            s % 60
                        )));
                    }
                    let peak = level.max(1e-5);
                    hud.meter.setDoubleValue(
                        ((20.0 * peak.log10() + 50.0) / 50.0).clamp(0.0, 1.0) as f64
                    );
                    if s >= self.ivars().cfg.borrow().max_minutes as u64 * 60 {
                        Next::AutoStop
                    } else {
                        Next::Nothing
                    }
                }
                Phase::Transcribing {
                    rx, started, label, ..
                } => match rx.try_recv() {
                    Ok(o) => Next::Done(o, *started),
                    Err(TryRecvError::Empty) => {
                        hud.title.setStringValue(&NSString::from_str(&format!(
                            "{label}  {:.1} s",
                            started.elapsed().as_secs_f64()
                        )));
                        Next::Nothing
                    }
                    Err(TryRecvError::Disconnected) => Next::Done(
                        Outcome {
                            id: String::new(),
                            deliver: false,
                            result: Err("Transcription stopped unexpectedly.".into()),
                        },
                        *started,
                    ),
                },
            }
        };
        match next {
            Next::Nothing => {}
            Next::AutoStop => self.stop(false),
            Next::Done(o, started) => {
                *self.ivars().phase.borrow_mut() = Phase::Idle;
                self.end_ui();
                self.finish(o, started);
            }
        }
    }

    fn finish(&self, o: Outcome, started: Instant) {
        let stop_to_text = started.elapsed().as_millis() as u64;
        self.refresh_history();
        match o.result {
            Ok(t) => {
                eprintln!(
                    "{} ok engine={} audio_s={:.1} auth_ms={} request_ms={} polish_model={} polish_request_ms={} stop_to_text_ms={stop_to_text} fell_back={}",
                    stamp(),
                    t.engine.model(),
                    t.audio_seconds,
                    t.auth_ms,
                    t.request_ms,
                    t.polish_model.as_deref().unwrap_or("none"),
                    t.polish_request_ms,
                    t.fell_back.is_some()
                );
                if o.deliver {
                    set_clipboard(&t.text);
                }
                *self.ivars().last_id.borrow_mut() = Some(o.id.clone());
                let prev = if o.deliver {
                    self.ivars().prev_app.borrow_mut().take()
                } else {
                    None
                };
                let paste = o.deliver
                    && !hidden_ui()
                    && self.ivars().cfg.borrow().auto_paste
                    && ax_trusted(false)
                    && prev.is_some();
                history::update(&o.id, |e| {
                    if o.deliver {
                        e.copied = true;
                    }
                    if let Some(v) = e.versions.last_mut() {
                        v.stop_to_text_ms = Some(stop_to_text);
                    }
                });
                let mut status = if o.deliver {
                    format!(
                        "{} · {:.1} s of audio · text {:.1} s after stop · copied to the clipboard",
                        t.engine.model(),
                        t.audio_seconds,
                        stop_to_text as f64 / 1000.0
                    )
                } else {
                    format!(
                        "{} · polished History version · {:.1} s",
                        t.polish_model.as_deref().unwrap_or("no polish model"),
                        stop_to_text as f64 / 1000.0
                    )
                };
                if t.fell_back.is_some() {
                    status.push_str(" · fallback engine");
                }
                if let Some(model) = t.polish_model.as_deref() {
                    status.push_str(&format!(" · polished by {model}"));
                }
                if let Some(error) = t.polish_error.as_deref() {
                    status.push_str(" · polish skipped, raw text pasted");
                    self.show_polish_notice(error);
                }
                match prev {
                    // No window when the paste lands; the window appears only if it can't be confirmed.
                    Some(app) if paste => self.begin_paste(app, &o.id, &t.text, status),
                    _ => self.show_result(Some(&o.id), &t.text, &status, true),
                }
            }
            Err(e) => {
                eprintln!(
                    "{} error after {stop_to_text} ms: {}",
                    stamp(),
                    e.lines()
                        .next()
                        .unwrap_or("")
                        .chars()
                        .take(200)
                        .collect::<String>()
                );
                if !hidden_ui() {
                    NSBeep();
                }
                let id = (!o.id.is_empty()).then_some(o.id.as_str());
                self.show_result(id, "", &e, true);
            }
        }
    }

    // ---- HUD and result window ----

    fn hud(&self, mtm: MainThreadMarker) -> &Hud {
        self.ivars().hud.get_or_init(|| {
            let (w, h) = (320.0, 74.0);
            let style = NSWindowStyleMask::Titled
                | NSWindowStyleMask::FullSizeContentView
                | NSWindowStyleMask::HUDWindow
                | NSWindowStyleMask::UtilityWindow
                | NSWindowStyleMask::NonactivatingPanel;
            let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
                NSPanel::alloc(mtm),
                rect(0.0, 0.0, w, h),
                style,
                NSBackingStoreType::Buffered,
                false,
            );
            unsafe { panel.setReleasedWhenClosed(false) };
            panel.setTitlebarAppearsTransparent(true);
            panel.setTitleVisibility(NSWindowTitleVisibility::Hidden);
            for b in [
                NSWindowButton::CloseButton,
                NSWindowButton::MiniaturizeButton,
                NSWindowButton::ZoomButton,
            ] {
                if let Some(btn) = panel.standardWindowButton(b) {
                    btn.setHidden(true);
                }
            }
            panel.setFloatingPanel(true);
            panel.setHidesOnDeactivate(false);
            panel.setLevel(NSStatusWindowLevel);
            panel.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary
                    | NSWindowCollectionBehavior::Stationary,
            );
            panel.setMovableByWindowBackground(true);
            panel.setDelegate(Some(ProtocolObject::from_ref(self)));
            let view = panel.contentView().unwrap();
            let dot = label(mtm, "●", rect(14.0, 42.0, 20.0, 22.0), 15.0, false);
            let title = label(mtm, "", rect(36.0, 42.0, w - 52.0, 22.0), 15.0, true);
            title.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
                15.0,
                unsafe { NSFontWeightSemibold },
            )));
            title.setTextColor(Some(&NSColor::whiteColor()));
            let meter = NSLevelIndicator::initWithFrame(
                NSLevelIndicator::alloc(mtm),
                rect(16.0, 26.0, w - 32.0, 12.0),
            );
            meter.setLevelIndicatorStyle(NSLevelIndicatorStyle::ContinuousCapacity);
            meter.setMinValue(0.0);
            meter.setMaxValue(1.0);
            meter.setWarningValue(0.8);
            meter.setCriticalValue(0.95);
            let hint = label(mtm, "", rect(16.0, 6.0, w - 32.0, 16.0), 11.0, false);
            hint.setTextColor(Some(&NSColor::colorWithWhite_alpha(1.0, 0.65)));
            for v in [&*dot as &NSView, &title, &meter, &hint] {
                view.addSubview(v);
            }
            Hud {
                panel,
                dot,
                title,
                meter,
                hint,
            }
        })
    }

    fn show_polish_notice(&self, error: &str) {
        if hidden_ui() {
            return;
        }
        let hud = self.hud(self.mtm());
        hud.meter.setHidden(true);
        hud.dot.setTextColor(Some(&NSColor::systemOrangeColor()));
        hud.title
            .setStringValue(ns_string!("Polish skipped · raw text used"));
        hud.hint.setStringValue(&NSString::from_str(
            &error.chars().take(90).collect::<String>(),
        ));
        self.show_hud(&hud.panel);
        unsafe {
            let _: () = msg_send![self, performSelector: sel!(hidePolishNotice:), withObject: Option::<&AnyObject>::None, afterDelay: 4.0f64];
        }
    }
    /// Records the result window's text as the entry's final text (the label that matters for fine-tuning).
    fn commit_final(&self) {
        let r = self.ivars().result.borrow();
        let Some(r) = r.as_ref() else { return };
        let Some(id) = r.entry.borrow().clone() else {
            return;
        };
        let text = r.text.string().to_string();
        history::update(&id, |e| {
            if e.raw_text.is_some() && e.final_text.as_deref() != Some(text.as_str()) {
                e.edited = e.model_text() != text;
                e.final_text = Some(text);
            }
        });
    }

    /// The last transcript of this session, or else the newest one in History.
    fn show_last(&self) {
        let id = self.ivars().last_id.borrow().clone();
        let entry = id
            .and_then(|id| history::load(&id))
            .or_else(|| history::list().into_iter().find(|e| e.raw_text.is_some()));
        match entry {
            Some(e) => self.show_result(
                Some(&e.id),
                e.text(),
                &format!(
                    "Transcript from {}.",
                    e.started_at
                        .get(..16)
                        .unwrap_or(&e.started_at)
                        .replace('T', " ")
                ),
                true,
            ),
            None => self.show_result(None, "", "No transcripts yet.", true),
        }
    }

    fn copy_result(&self) {
        self.commit_final();
        let r = self.ivars().result.borrow();
        let Some(r) = r.as_ref() else { return };
        set_clipboard(&r.text.string().to_string());
        if let Some(id) = r.entry.borrow().as_deref() {
            history::update(id, |e| e.copied = true);
        }
        r.status
            .setStringValue(ns_string!("Copied to the clipboard."));
    }

    fn build_result(&self, mtm: MainThreadMarker) -> ResultWin {
        let (w, h) = (620.0, 380.0);
        let window = window(mtm, crate::product::DISPLAY_NAME, w, h, true);
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        let view = window.contentView().unwrap();
        let (scroll, text) = text_view(mtm, rect(12.0, 52.0, w - 24.0, h - 64.0));
        scroll.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        text.setRichText(false);
        text.setFont(Some(&NSFont::systemFontOfSize(15.0)));
        text.setTextContainerInset(NSSize::new(6.0, 8.0));
        // No automatic text checking: it flags every product name as misspelled, "smart"-quotes prompts and
        // code, and loads CoreNLP and data-detector models into the process. The text is the model's output,
        // edited by hand if at all.
        text.setEnabledTextCheckingTypes(0);
        text.setContinuousSpellCheckingEnabled(false);
        text.setGrammarCheckingEnabled(false);
        text.setAutomaticQuoteSubstitutionEnabled(false);
        text.setAutomaticDashSubstitutionEnabled(false);
        text.setAutomaticTextReplacementEnabled(false);
        text.setAutomaticSpellingCorrectionEnabled(false);
        text.setAutomaticTextCompletionEnabled(false);
        text.setInlinePredictionType(NSTextInputTraitType::No);
        text.setWritingToolsBehavior(NSWritingToolsBehavior::None);
        let status = label(mtm, "", rect(14.0, 12.0, w - 250.0, 32.0), 11.0, false);
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        status.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        status.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        let copy = button(
            mtm,
            "Copy",
            sel!(copyResult:),
            rect(w - 224.0, 12.0, 100.0, 32.0),
            self.target(),
        );
        copy.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
        let close = button(
            mtm,
            "Close",
            sel!(closeResult:),
            rect(w - 116.0, 12.0, 100.0, 32.0),
            self.target(),
        );
        close.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
        close.setKeyEquivalent(ns_string!("\u{1b}"));
        for v in [&*scroll as &NSView, &status, &copy, &close] {
            view.addSubview(v);
        }
        window.center();
        ResultWin {
            window,
            text,
            status,
            entry: RefCell::new(None),
        }
    }

    /// Shows text in the result window, built on demand and released when closed.
    fn show_result(&self, entry: Option<&str>, text: &str, status: &str, activate: bool) {
        let mtm = self.mtm();
        self.commit_final();
        if self.ivars().result.borrow().is_none() {
            let r = self.build_result(mtm);
            *self.ivars().result.borrow_mut() = Some(r);
        }
        let window = {
            let r = self.ivars().result.borrow();
            let r = r.as_ref().expect("built above");
            *r.entry.borrow_mut() = entry.map(str::to_string);
            r.text.setString(&NSString::from_str(text));
            r.status.setStringValue(&NSString::from_str(status));
            r.window.clone()
        };
        stage(&window);
        if activate {
            activate_app(mtm);
            window.makeKeyAndOrderFront(None);
        } else {
            window.orderFrontRegardless();
        }
    }

    /// `verbatim ctl close`: closes the result, Settings and History windows (as their close buttons do).
    fn close_windows(&self) {
        let mut windows: Vec<Retained<NSWindow>> = Vec::new();
        windows.extend(
            self.ivars()
                .result
                .borrow()
                .as_ref()
                .map(|r| r.window.clone()),
        );
        windows.extend(
            self.ivars()
                .settings
                .borrow()
                .as_ref()
                .map(|s| s.window.clone()),
        );
        windows.extend(
            self.ivars()
                .history
                .borrow()
                .as_ref()
                .map(|h| h.window.clone()),
        );
        // Closing fires windowWillClose:, which releases Settings and History, so no borrow is held here.
        for w in windows.iter().filter(|w| w.isVisible()) {
            w.performClose(None);
        }
    }

    fn on_window_close(&self, n: &NSNotification) {
        let Some(obj) = n.object() else { return };
        let ptr = Retained::as_ptr(&obj).cast::<AnyObject>();
        let is_result = self
            .ivars()
            .result
            .borrow()
            .as_ref()
            .is_some_and(|r| std::ptr::eq(Retained::as_ptr(&r.window).cast(), ptr));
        if is_result {
            self.commit_final();
            self.ivars().result.borrow_mut().take();
        }
        let is_settings = self
            .ivars()
            .settings
            .borrow()
            .as_ref()
            .is_some_and(|s| std::ptr::eq(Retained::as_ptr(&s.window).cast(), ptr));
        if is_settings {
            self.end_capture(None);
            // Free the window; it is rebuilt on demand, so a closed Settings window costs nothing.
            self.ivars().settings.borrow_mut().take();
        }
        let is_history = self
            .ivars()
            .history
            .borrow()
            .as_ref()
            .is_some_and(|h| std::ptr::eq(Retained::as_ptr(&h.window).cast(), ptr));
        if is_history {
            self.ivars().history.borrow_mut().take();
        }
        release_memory();
    }
}

#[derive(Clone, Copy)]
enum JobKind {
    /// A new take: `streamed` audio is already in its `.part` file; otherwise it is written before upload.
    New { streamed: bool },
    /// Another transcription of audio already in history.
    Again,
}

#[derive(Clone, Copy)]
enum IconState {
    Idle,
    Recording,
    Busy,
}

// ---- entry points ----

/// `verbatim ctl <command>`: tells the running app what to do.
pub fn post_command(cmd: &str) {
    unsafe {
        NSDistributedNotificationCenter::defaultCenter()
            .postNotificationName_object_userInfo_deliverImmediately(
                &ctl_name(),
                Some(&NSString::from_str(cmd)),
                None,
                true,
            );
    }
}

fn redirect_stderr_to_log() {
    use std::io::IsTerminal;
    if std::io::stderr().is_terminal() {
        return;
    }
    unsafe extern "C" {
        fn dup2(from: i32, to: i32) -> i32;
    }
    let path = config::log_path();
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    if let Ok(f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        use std::os::fd::AsRawFd;
        unsafe { dup2(f.as_raw_fd(), 2) };
        std::mem::forget(f);
    }
}

pub fn run() {
    redirect_stderr_to_log();
    let mtm = MainThreadMarker::new().expect("main thread");
    if config::instance().is_empty()
        && NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(
            BUNDLE_ID,
        ))
        .count()
            > 1
    {
        eprintln!("{} already running", stamp());
        return;
    }
    let cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("settings: {e}; using defaults");
            Config::default()
        }
    };
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let delegate = Delegate::new(mtm, cfg);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    DELEGATE.with(|d| {
        let _ = d.set(delegate);
    });
    app.run();
}
