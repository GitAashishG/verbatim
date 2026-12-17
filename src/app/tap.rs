//! Modifier-tap shortcuts: a listen-only Quartz event tap (needs Input Monitoring, not Accessibility).
//! It only observes flagsChanged, key-down and mouse-down events; it never consumes or alters them.
//! Installed only while a tap shortcut is configured, so a key-combination shortcut costs no wake-ups.

use super::*;
use crate::shortcut::TapDetector;
use std::ffi::c_void;

type MachPort = *mut c_void;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        mask: u64,
        callback: extern "C" fn(*mut c_void, u32, *mut c_void, *mut c_void) -> *mut c_void,
        user: *mut c_void,
    ) -> MachPort;
    fn CGEventTapEnable(tap: MachPort, enable: bool);
    fn CGEventGetIntegerValueField(event: *mut c_void, field: u32) -> i64;
    fn CGEventGetFlags(event: *mut c_void) -> u64;
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFMachPortCreateRunLoopSource(
        alloc: *const c_void,
        port: MachPort,
        order: isize,
    ) -> *mut c_void;
    fn CFMachPortInvalidate(port: MachPort);
    fn CFRunLoopGetMain() -> *mut c_void;
    fn CFRunLoopAddSource(rl: *mut c_void, source: *mut c_void, mode: *const c_void);
    fn CFRunLoopRemoveSource(rl: *mut c_void, source: *mut c_void, mode: *const c_void);
    fn CFRelease(cf: *const c_void);
    static kCFRunLoopCommonModes: *const c_void;
}

const SESSION_TAP: u32 = 1;
const HEAD_INSERT: u32 = 0;
const LISTEN_ONLY: u32 = 1;
const KEY_DOWN: u32 = 10;
const FLAGS_CHANGED: u32 = 12;
const KEYCODE_FIELD: u32 = 9;
const DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const DISABLED_BY_USER: u32 = 0xFFFF_FFFF;
const MASK: u64 = 1 << KEY_DOWN | 1 << FLAGS_CHANGED | 1 << 1 | 1 << 3 | 1 << 25; // + left/right/other mouse down

struct Tap {
    port: MachPort,
    source: *mut c_void,
    detectors: Vec<(TapDetector, bool)>,
}

thread_local! {
    static TAP: RefCell<Option<Tap>> = const { RefCell::new(None) };
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

extern "C" fn callback(
    _proxy: *mut c_void,
    kind: u32,
    event: *mut c_void,
    _user: *mut c_void,
) -> *mut c_void {
    let mut fired = None;
    TAP.with(|t| {
        let mut t = t.borrow_mut();
        let Some(tap) = t.as_mut() else { return };
        match kind {
            DISABLED_BY_TIMEOUT | DISABLED_BY_USER => unsafe { CGEventTapEnable(tap.port, true) },
            FLAGS_CHANGED => {
                let key = unsafe { CGEventGetIntegerValueField(event, KEYCODE_FIELD) } as u16;
                let flags = unsafe { CGEventGetFlags(event) };
                for (detector, polish) in &mut tap.detectors {
                    if detector.on_flags(key, flags, now_ms()) {
                        fired = Some(*polish);
                        break;
                    }
                }
            }
            _ => {
                for (detector, _) in &mut tap.detectors {
                    detector.on_other_input();
                }
            }
        }
    });
    if let Some(polish) = fired {
        // Act after returning: event-tap callbacks must stay short.
        with_delegate(|d| unsafe {
            let selector = if polish {
                sel!(togglePolishRecording:)
            } else {
                sel!(toggleRecording:)
            };
            let _: () = msg_send![d, performSelector: selector, withObject: Option::<&AnyObject>::None, afterDelay: 0.0f64];
        });
    }
    event // listen-only: the event passes through untouched
}

/// Whether Input Monitoring is granted (no prompt).
pub fn allowed() -> bool {
    unsafe { CGPreflightListenEventAccess() }
}

/// Shows the system prompt the first time; afterwards macOS only offers System Settings.
pub fn request() -> bool {
    unsafe { CGRequestListenEventAccess() }
}

/// Starts listening for any configured tap. The bool in each item selects polish on stop.
pub fn install(shortcuts: &[(u16, bool, bool)]) -> Result<(), String> {
    uninstall();
    let port = unsafe {
        CGEventTapCreate(
            SESSION_TAP,
            HEAD_INSERT,
            LISTEN_ONLY,
            MASK,
            callback,
            std::ptr::null_mut(),
        )
    };
    if port.is_null() {
        return Err("Input Monitoring permission is needed for modifier-tap shortcuts.".into());
    }
    unsafe {
        let source = CFMachPortCreateRunLoopSource(std::ptr::null(), port, 0);
        CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
        CGEventTapEnable(port, true);
        let detectors = shortcuts
            .iter()
            .map(|(key, double, polish)| {
                (
                    TapDetector::new(*key, *double, crate::shortcut::TAP_MS),
                    *polish,
                )
            })
            .collect();
        TAP.with(|t| {
            *t.borrow_mut() = Some(Tap {
                port,
                source,
                detectors,
            })
        });
    }
    Ok(())
}

pub fn uninstall() {
    TAP.with(|t| {
        if let Some(tap) = t.borrow_mut().take() {
            unsafe {
                CGEventTapEnable(tap.port, false);
                CFRunLoopRemoveSource(CFRunLoopGetMain(), tap.source, kCFRunLoopCommonModes);
                CFMachPortInvalidate(tap.port);
                CFRelease(tap.source);
                CFRelease(tap.port);
            }
        }
    });
}

pub fn installed() -> bool {
    TAP.with(|t| t.borrow().is_some())
}
