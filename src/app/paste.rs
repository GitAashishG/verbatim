//! Auto-paste. The transcript is already on the clipboard (and stays there). This brings back the app that
//! was in front when recording started and sends it ⌘V, the way FluidVoice does; it does not require
//! Accessibility to find a text field first, because Chromium/Edge/Electron apps and terminals often expose
//! none. Afterwards it checks, best effort, whether the focused element visibly changed. The result window
//! appears only when the paste is known to have failed: the app didn't come to the front, secure input was
//! on, or the ⌘V event couldn't be created. When the app can't be read (web views, terminals), the paste
//! counts as sent but unconfirmed, with no window.

use super::*;
use std::ffi::c_void;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> *mut c_void;
    fn AXUIElementCreateSystemWide() -> *mut c_void;
    fn AXUIElementGetPid(element: *const c_void, pid: *mut i32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: *const c_void,
        attribute: *const c_void,
        value: *mut *mut c_void,
    ) -> i32;
    fn AXUIElementSetAttributeValue(
        element: *const c_void,
        attribute: *const c_void,
        value: *const c_void,
    ) -> i32;
    fn AXValueGetValue(value: *const c_void, kind: u32, out: *mut c_void) -> u8;
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

const AX_VALUE_CFRANGE: u32 = 4;

#[repr(C)]
#[derive(Default, Clone, Copy, PartialEq, Debug)]
struct CfRange {
    location: isize,
    length: isize,
}

/// What can be observed about the focused element, before and after the paste.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FieldState {
    chars: Option<i64>,
    caret: Option<CfRange>,
    value_hash: Option<u64>,
}

pub struct PasteJob {
    id: String,
    text: String,
    status: String,
    pid: i32,
    app: String,
    element: Option<Retained<AnyObject>>,
    before: Option<FieldState>,
    looked_again: bool,
}

/// Why the paste can't be sent at all. Only these cases show the result window.
fn blocked(front_pid: Option<i32>, target: i32, secure_input: bool) -> Option<&'static str> {
    if front_pid != Some(target) {
        Some("it didn't come to the front")
    } else if secure_input {
        Some("secure input is on (a password field, or an app that blocks typed input)")
    } else {
        None
    }
}

/// The best-effort check after ⌘V.
#[derive(Debug, PartialEq)]
enum Check {
    Verified,
    LookAgain,
    /// Sent, but the app gives no way to see it landed (web views, Electron, terminals).
    Unconfirmed(&'static str),
}

fn check(before: Option<&FieldState>, after: Option<&FieldState>, looked_again: bool) -> Check {
    let (Some(b), Some(a)) = (before, after) else {
        return Check::Unconfirmed("the app exposes no focused element");
    };
    match changed(b, a) {
        Some(true) => Check::Verified,
        Some(false) if !looked_again => Check::LookAgain,
        Some(false) => Check::Unconfirmed("the focused element didn't report a change"),
        None => Check::Unconfirmed("the app doesn't report its text"),
    }
}

/// A change is any observable difference. With nothing observable there is no verdict.
fn changed(before: &FieldState, after: &FieldState) -> Option<bool> {
    let observable =
        before.chars.is_some() || before.caret.is_some() || before.value_hash.is_some();
    observable.then(|| before != after)
}

fn attr(el: &AnyObject, name: &str) -> Option<Retained<AnyObject>> {
    let key = NSString::from_str(name);
    let mut out: *mut c_void = std::ptr::null_mut();
    let err = unsafe {
        AXUIElementCopyAttributeValue(
            (el as *const AnyObject).cast(),
            Retained::as_ptr(&key).cast(),
            &mut out,
        )
    };
    if err != 0 || out.is_null() {
        return None;
    }
    // The Copy rule: we own the +1 reference.
    unsafe { Retained::from_raw(out.cast::<AnyObject>()) }
}

fn app_element(pid: i32) -> Option<Retained<AnyObject>> {
    unsafe { Retained::from_raw(AXUIElementCreateApplication(pid).cast::<AnyObject>()) }
}

/// The app that owns keyboard focus, system-wide. For an Edge/Chrome web app this is the browser process:
/// the web app's own process is a launcher shim whose window and fields belong to the browser.
fn focused_app() -> Option<Retained<AnyObject>> {
    let sys = unsafe { Retained::from_raw(AXUIElementCreateSystemWide().cast::<AnyObject>()) }?;
    attr(&sys, "AXFocusedApplication")
}

/// The focused element, from the focus owner first and the target app's own tree second.
fn focused_element(pid: i32) -> Option<Retained<AnyObject>> {
    focused_app()
        .and_then(|app| attr(&app, "AXFocusedUIElement"))
        .or_else(|| app_element(pid).and_then(|app| attr(&app, "AXFocusedUIElement")))
}

/// Chromium (Chrome, Edge and their PWAs) and Electron build their accessibility tree only when asked;
/// `AXManualAccessibility` asks without the side effects of `AXEnhancedUserInterface` (which makes some apps
/// animate and reposition windows). Other apps reject the attribute, which is harmless.
fn wake_accessibility(app: &AnyObject) {
    let key = NSString::from_str("AXManualAccessibility");
    let yes = NSNumber::new_bool(true);
    unsafe {
        AXUIElementSetAttributeValue(
            (app as *const AnyObject).cast(),
            Retained::as_ptr(&key).cast(),
            Retained::as_ptr(&yes).cast(),
        )
    };
}

/// Asks the paste target and the current focus owner to build their accessibility trees. Called when recording
/// starts, so Chromium (which drops its tree again after a while without assistive clients) has the whole
/// take to build it, and again just before the paste.
pub(super) fn wake_paste_target(pid: i32) {
    for el in [app_element(pid), focused_app()].into_iter().flatten() {
        wake_accessibility(&el);
    }
}

fn pid_of(el: &AnyObject) -> Option<i32> {
    let mut pid = 0;
    (unsafe { AXUIElementGetPid((el as *const AnyObject).cast(), &mut pid) } == 0).then_some(pid)
}

fn state(el: &AnyObject) -> FieldState {
    let chars = attr(el, "AXNumberOfCharacters")
        .and_then(|n| n.downcast::<NSNumber>().ok())
        .map(|n| n.longLongValue());
    let caret = attr(el, "AXSelectedTextRange").and_then(|v| {
        let mut r = CfRange::default();
        (unsafe {
            AXValueGetValue(
                Retained::as_ptr(&v).cast(),
                AX_VALUE_CFRANGE,
                (&mut r as *mut CfRange).cast(),
            )
        } != 0)
            .then_some(r)
    });
    // Reading the whole value can be expensive in big documents; only fall back to it when nothing else exists.
    let value_hash = if chars.is_none() && caret.is_none() {
        attr(el, "AXValue")
            .and_then(|v| v.downcast::<NSString>().ok())
            .map(|s| {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                s.to_string().hash(&mut h);
                h.finish()
            })
    } else {
        None
    };
    FieldState {
        chars,
        caret,
        value_hash,
    }
}

impl Delegate {
    /// Starts an auto-paste of a finished transcript into `app` (already copied to the clipboard).
    pub(super) fn begin_paste(
        &self,
        app: Retained<NSRunningApplication>,
        id: &str,
        text: &str,
        status: String,
    ) {
        let name = app
            .localizedName()
            .map(|n| n.to_string())
            .unwrap_or_else(|| "the previous app".into());
        let pid = app.processIdentifier();
        // Verbatim never takes focus, so the focus owner is still the target (or, for a web app, its browser).
        wake_paste_target(pid);
        *self.ivars().paste.borrow_mut() = Some(PasteJob {
            id: id.into(),
            text: text.into(),
            status,
            pid,
            app: name,
            element: None,
            before: None,
            looked_again: false,
        });
        app.activateWithOptions(NSApplicationActivationOptions::empty());
        self.after(0.2, sel!(pasteFocus:));
    }

    fn after(&self, seconds: f64, action: objc2::runtime::Sel) {
        unsafe {
            let _: () = msg_send![self, performSelector: action, withObject: Option::<&AnyObject>::None, afterDelay: seconds];
        }
    }

    /// Step 2: the app must be in front and accept typed input; note what can be seen of its focus, then ⌘V.
    pub(super) fn paste_focus(&self) {
        let pid = match self.ivars().paste.borrow().as_ref() {
            Some(j) => j.pid,
            None => return,
        };
        let front = NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .map(|a| a.processIdentifier());
        if let Some(why) = blocked(front, pid, unsafe { IsSecureEventInputEnabled() } != 0) {
            return self.paste_failed(why);
        }
        let element = focused_element(pid);
        if element.is_none() {
            // Diagnostics for unconfirmable pastes: which process owns focus (pids only, never text).
            eprintln!(
                "{} paste: no focused element (target pid {pid}, focus owner pid {:?})",
                stamp(),
                focused_app().as_deref().and_then(pid_of)
            );
        }
        let before = element.as_deref().map(state);
        if let Some(j) = self.ivars().paste.borrow_mut().as_mut() {
            j.element = element;
            j.before = before;
        }
        if !post_cmd_v() {
            return self.paste_failed("the ⌘V key event couldn't be created");
        }
        self.after(0.3, sel!(pasteVerify:));
    }

    /// Step 3, best effort: did the focused element change? Slow apps get one more look.
    pub(super) fn paste_verify(&self) {
        let (el, before, looked_again) = match self.ivars().paste.borrow().as_ref() {
            Some(j) => (j.element.clone(), j.before, j.looked_again),
            None => return,
        };
        let after = el.as_deref().map(state);
        match check(before.as_ref(), after.as_ref(), looked_again) {
            Check::Verified => self.paste_done(None),
            Check::LookAgain => {
                if let Some(j) = self.ivars().paste.borrow_mut().as_mut() {
                    j.looked_again = true;
                }
                self.after(0.5, sel!(pasteVerify:));
            }
            Check::Unconfirmed(why) => self.paste_done(Some(why)),
        }
    }

    /// ⌘V went to the app: verified, or sent without a way to confirm it. No window either way.
    fn paste_done(&self, unconfirmed: Option<&str>) {
        let Some(j) = self.ivars().paste.borrow_mut().take() else {
            return;
        };
        history::update(&j.id, |e| e.pasted = true);
        match unconfirmed {
            None => eprintln!("{} pasted into {} (verified)", stamp(), j.app),
            Some(why) => eprintln!(
                "{} pasted into {} (sent; not confirmed: {why})",
                stamp(),
                j.app
            ),
        }
    }

    fn paste_failed(&self, why: &str) {
        let Some(j) = self.ivars().paste.borrow_mut().take() else {
            return;
        };
        eprintln!("{} paste into {} failed: {why}", stamp(), j.app);
        let status = format!(
            "Not pasted into {}: {why}. The text is on the clipboard. {}",
            j.app, j.status
        );
        self.show_result(Some(&j.id), &j.text, &status, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARET: fn(isize) -> Option<CfRange> = |l| {
        Some(CfRange {
            location: l,
            length: 0,
        })
    };

    #[test]
    fn paste_counts_only_observed_changes() {
        let a = FieldState {
            chars: Some(10),
            caret: CARET(10),
            value_hash: None,
        };
        assert_eq!(
            changed(
                &a,
                &FieldState {
                    chars: Some(42),
                    caret: CARET(42),
                    value_hash: None
                }
            ),
            Some(true)
        );
        // Replacing a selection of the same length keeps the count but moves the caret.
        assert_eq!(
            changed(
                &a,
                &FieldState {
                    chars: Some(10),
                    caret: CARET(3),
                    value_hash: None
                }
            ),
            Some(true)
        );
        assert_eq!(changed(&a, &a), Some(false));
        let blind = FieldState {
            chars: None,
            caret: None,
            value_hash: None,
        };
        assert_eq!(changed(&blind, &blind), None);
    }

    #[test]
    fn only_known_failures_block_the_paste() {
        assert_eq!(blocked(Some(7), 7, false), None);
        assert!(blocked(Some(8), 7, false).is_some(), "another app in front");
        assert!(blocked(None, 7, false).is_some(), "no app in front");
        assert!(blocked(Some(7), 7, true).is_some(), "secure input");
    }

    #[test]
    fn unreadable_targets_count_as_sent_not_failed() {
        let field = FieldState {
            chars: Some(10),
            caret: CARET(10),
            value_hash: None,
        };
        let grown = FieldState {
            chars: Some(30),
            caret: CARET(30),
            value_hash: None,
        };
        let blind = FieldState {
            chars: None,
            caret: None,
            value_hash: None,
        };
        assert_eq!(check(Some(&field), Some(&grown), false), Check::Verified);
        // A slow app gets a second look before the verdict.
        assert_eq!(check(Some(&field), Some(&field), false), Check::LookAgain);
        assert!(
            matches!(
                check(Some(&field), Some(&field), true),
                Check::Unconfirmed(_)
            ),
            "terminal: AX field unchanged"
        );
        assert!(
            matches!(check(None, None, false), Check::Unconfirmed(_)),
            "Chromium without an AX tree"
        );
        assert!(
            matches!(
                check(Some(&blind), Some(&blind), false),
                Check::Unconfirmed(_)
            ),
            "element without text attributes"
        );
        assert!(
            matches!(check(Some(&field), None, false), Check::Unconfirmed(_)),
            "focus went away"
        );
    }
}
