//! Where the recording HUD appears: top-centre by default, or where the user last dragged it on that display.
//! Positions are kept per display (by its UUID) in the app's user defaults, as offsets from the top-left of
//! the display's visible frame, and clamped back on screen if the layout changed.

use super::*;
use std::ffi::c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayCreateUUIDFromDisplayID(display: u32) -> *mut c_void;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFUUIDCreateString(alloc: *const c_void, uuid: *const c_void) -> *mut c_void;
    fn CFRelease(cf: *const c_void);
}

const PREFIX: &str = "HUDPosition.";

fn display_uuid(screen: &NSScreen) -> Option<String> {
    let desc = screen.deviceDescription();
    let number = desc
        .objectForKey(ns_string!("NSScreenNumber"))?
        .downcast::<NSNumber>()
        .ok()?;
    unsafe {
        let uuid = CGDisplayCreateUUIDFromDisplayID(number.unsignedIntValue());
        if uuid.is_null() {
            return None;
        }
        let s = CFUUIDCreateString(std::ptr::null(), uuid);
        CFRelease(uuid);
        let s: Retained<NSString> = Retained::from_raw(s.cast())?;
        Some(s.to_string())
    }
}

/// Top-left offset of `frame` inside `visible`, and back.
fn offset_of(frame: NSRect, visible: NSRect) -> (f64, f64) {
    (
        frame.origin.x - visible.origin.x,
        visible.origin.y + visible.size.height - frame.origin.y - frame.size.height,
    )
}

fn origin_for(offset: (f64, f64), size: NSSize, visible: NSRect) -> NSPoint {
    let x = (visible.origin.x + offset.0).clamp(
        visible.origin.x,
        visible.origin.x + (visible.size.width - size.width).max(0.0),
    );
    let top = visible.origin.y + visible.size.height - offset.1;
    let y = (top - size.height).clamp(
        visible.origin.y,
        visible.origin.y + (visible.size.height - size.height).max(0.0),
    );
    NSPoint::new(x, y)
}

impl Delegate {
    /// Places the HUD on the main display (saved spot or top-centre) and shows it without taking focus.
    pub(super) fn show_hud(&self, panel: &NSPanel) {
        let mtm = self.mtm();
        if let Some(screen) = NSScreen::mainScreen(mtm) {
            let visible = screen.visibleFrame();
            let saved = display_uuid(&screen)
                .and_then(|u| {
                    NSUserDefaults::standardUserDefaults()
                        .stringForKey(&NSString::from_str(&format!("{PREFIX}{u}")))
                })
                .and_then(|s| {
                    let (x, y) = s
                        .to_string()
                        .split_once(',')
                        .map(|(a, b)| (a.parse().ok(), b.parse().ok()))?;
                    Some((x?, y?))
                });
            self.ivars().positioning_hud.set(true);
            match saved {
                Some(offset) => {
                    panel.setFrameOrigin(origin_for(offset, panel.frame().size, visible))
                }
                None => position_hud(panel, mtm),
            }
            self.ivars().positioning_hud.set(false);
        }
        stage(panel);
        panel.orderFrontRegardless();
    }

    /// windowDidMove: remembers user drags of the HUD for the display it ended up on.
    pub(super) fn hud_moved(&self, n: &NSNotification) {
        if self.ivars().positioning_hud.get() {
            return;
        }
        let Some(hud) = self.ivars().hud.get() else {
            return;
        };
        let is_hud = n.object().is_some_and(|o| {
            std::ptr::eq(
                Retained::as_ptr(&o).cast::<AnyObject>(),
                Retained::as_ptr(&hud.panel).cast(),
            )
        });
        if !is_hud {
            return;
        }
        let Some(screen) = hud.panel.screen() else {
            return;
        };
        let Some(uuid) = display_uuid(&screen) else {
            return;
        };
        let (x, y) = offset_of(hud.panel.frame(), screen.visibleFrame());
        unsafe {
            NSUserDefaults::standardUserDefaults().setObject_forKey(
                Some(&NSString::from_str(&format!("{x:.0},{y:.0}"))),
                &NSString::from_str(&format!("{PREFIX}{uuid}")),
            )
        };
    }

    pub(super) fn reset_hud_position(&self) {
        let defaults = NSUserDefaults::standardUserDefaults();
        let keys: Vec<String> = defaults
            .dictionaryRepresentation()
            .allKeys()
            .iter()
            .map(|k| k.to_string())
            .filter(|k| k.starts_with(PREFIX))
            .collect();
        for k in &keys {
            defaults.removeObjectForKey(&NSString::from_str(k));
        }
        self.set_message(
            &format!(
                "The HUD will appear at the top centre again ({} saved position(s) cleared).",
                keys.len()
            ),
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_offsets_round_trip_and_clamp_on_screen() {
        let visible = rect(0.0, 0.0, 1440.0, 875.0);
        let frame = rect(100.0, 600.0, 320.0, 74.0);
        let off = offset_of(frame, visible);
        let p = origin_for(off, frame.size, visible);
        assert_eq!((p.x, p.y), (100.0, 600.0));
        // The same offset on a smaller display stays fully visible.
        let small = rect(0.0, 0.0, 300.0, 500.0);
        let p = origin_for((1300.0, 900.0), frame.size, small);
        assert_eq!((p.x, p.y), (0.0, 0.0));
        let p = origin_for((-50.0, -20.0), frame.size, visible);
        assert_eq!((p.x, p.y), (0.0, 875.0 - 74.0));
    }
}
