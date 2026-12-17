//! `verbatim install-check`: whether replacing or relaunching the installed app now would interrupt its user.
//! `make install` and `make uninstall` run it first. Busy means the running app has any window on screen
//! (HUD, result, Settings, History) or its log moved in the last minute (a dictation just finished, or one
//! is starting). Uses no UI and sends nothing to the app.

use crate::config::{self, BUNDLE_ID};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
use std::ffi::c_void;
use std::time::Duration;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> *mut c_void;
}
const ON_SCREEN_ONLY: u32 = 1 << 0;
const EXCLUDE_DESKTOP: u32 = 1 << 4;

/// Quiet time required after the last logged activity.
const QUIET: Duration = Duration::from_secs(60);

/// Exit status 0 when it is safe, 1 (with the reason on stderr) when it isn't.
pub fn install_check() -> i32 {
    match busy_reason() {
        None => 0,
        Some(why) => {
            eprintln!(
                "{} is in use: {why}. Try again later (FORCE=1 skips this check).",
                crate::product::DISPLAY_NAME
            );
            1
        }
    }
}

fn busy_reason() -> Option<String> {
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(
        &NSString::from_str(BUNDLE_ID),
    );
    let pids: Vec<i32> = running.iter().map(|a| a.processIdentifier()).collect();
    if pids.is_empty() {
        return None;
    }
    let windows = on_screen_windows(&pids);
    if windows > 0 {
        return Some(format!(
            "{windows} window(s) on screen (HUD, result, Settings or History)"
        ));
    }
    let age = std::fs::metadata(config::log_path())
        .and_then(|m| m.modified())
        .ok()?
        .elapsed()
        .unwrap_or_default();
    (age < QUIET).then(|| {
        format!(
            "last activity {} s ago (needs {} s of quiet)",
            age.as_secs(),
            QUIET.as_secs()
        )
    })
}

/// On-screen windows owned by any of `pids`. The menu-bar icon isn't one of them (the system draws it).
fn on_screen_windows(pids: &[i32]) -> usize {
    let raw = unsafe { CGWindowListCopyWindowInfo(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, 0) };
    // CFArray of CFDictionary, toll-free bridged; the copy is ours to release.
    let Some(list) =
        (unsafe { Retained::<NSArray<NSDictionary<NSString, AnyObject>>>::from_raw(raw.cast()) })
    else {
        return 0;
    };
    let key = NSString::from_str("kCGWindowOwnerPID");
    list.iter()
        .filter(|w| {
            w.objectForKey(&key)
                .and_then(|p| p.downcast::<NSNumber>().ok())
                .is_some_and(|p| pids.contains(&p.intValue()))
        })
        .count()
}
