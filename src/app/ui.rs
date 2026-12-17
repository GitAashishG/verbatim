//! Small AppKit helpers and OS glue shared by the windows.

use crate::config::{self, BUNDLE_ID};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{AllocAnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::ffi::c_void;
use std::path::Path;

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

pub fn label(
    mtm: MainThreadMarker,
    text: &str,
    frame: NSRect,
    size: f64,
    bold: bool,
) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    l.setFont(Some(&*if bold {
        NSFont::boldSystemFontOfSize(size)
    } else {
        NSFont::systemFontOfSize(size)
    }));
    l.setFrame(frame);
    l
}

pub fn button(
    mtm: MainThreadMarker,
    title: &str,
    action: Sel,
    frame: NSRect,
    target: &AnyObject,
) -> Retained<NSButton> {
    let b = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(title),
            Some(target),
            Some(action),
            mtm,
        )
    };
    b.setFrame(frame);
    b
}

pub fn checkbox(
    mtm: MainThreadMarker,
    title: &str,
    action: Sel,
    frame: NSRect,
    target: &AnyObject,
) -> Retained<NSButton> {
    let b = unsafe {
        NSButton::checkboxWithTitle_target_action(
            &NSString::from_str(title),
            Some(target),
            Some(action),
            mtm,
        )
    };
    b.setFrame(frame);
    b
}

pub fn popup(
    mtm: MainThreadMarker,
    items: &[&str],
    action: Sel,
    frame: NSRect,
    target: &AnyObject,
) -> Retained<NSPopUpButton> {
    let p = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), frame, false);
    for i in items {
        p.addItemWithTitle(&NSString::from_str(i));
    }
    unsafe {
        p.setTarget(Some(target));
        p.setAction(Some(action));
    }
    p
}

pub fn menu_item(
    mtm: MainThreadMarker,
    title: &str,
    action: Sel,
    key: &str,
    target: &AnyObject,
) -> Retained<NSMenuItem> {
    let it = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(key),
        )
    };
    unsafe { it.setTarget(Some(target)) };
    it
}

pub fn window(
    mtm: MainThreadMarker,
    title: &str,
    w: f64,
    h: f64,
    resizable: bool,
) -> Retained<NSWindow> {
    let mut style =
        NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable;
    if resizable {
        style |= NSWindowStyleMask::Resizable;
    }
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            rect(0.0, 0.0, w, h),
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str(title));
    window.setMinSize(NSSize::new(w.min(360.0), h.min(220.0)));
    window
}

/// A scrolling, wrapping plain-text view on TextKit 1.
///
/// `NSTextView.scrollableTextView` (TextKit 2) made the first result window allocate ~225 MB of GPU memory
/// ("owned physical footprint, graphics") for about a second, in 2 of 3 launches on macOS 27. TextKit 1 renders
/// the same text without it.
pub fn text_view(
    mtm: MainThreadMarker,
    frame: NSRect,
) -> (Retained<NSScrollView>, Retained<NSTextView>) {
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setBorderType(NSBorderType::NoBorder);
    let size = scroll.contentSize();
    let text = NSTextView::initUsingTextLayoutManager(NSTextView::alloc(mtm), false);
    text.setFrame(rect(0.0, 0.0, size.width, size.height));
    text.setMinSize(NSSize::new(0.0, size.height));
    text.setMaxSize(NSSize::new(f64::MAX, f64::MAX));
    text.setVerticallyResizable(true);
    text.setHorizontallyResizable(false);
    text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    if let Some(c) = unsafe { text.textContainer() } {
        c.setWidthTracksTextView(true);
    }
    scroll.setDocumentView(Some(&text));
    (scroll, text)
}

pub fn position_hud(panel: &NSPanel, mtm: MainThreadMarker) {
    if let Some(screen) = NSScreen::mainScreen(mtm) {
        let v = screen.visibleFrame();
        let f = panel.frame();
        panel.setFrameOrigin(NSPoint::new(
            v.origin.x + (v.size.width - f.size.width) / 2.0,
            v.origin.y + v.size.height - f.size.height - 12.0,
        ));
    }
}

/// An SVG as a template image (macOS draws it in the menu bar's colour, light or dark).
pub fn template_image(svg: &str, size: f64) -> Retained<NSImage> {
    let data = NSData::with_bytes(svg.as_bytes());
    let img = NSImage::initWithData(NSImage::alloc(), &data)
        .unwrap_or_else(|| NSImage::initWithSize(NSImage::alloc(), NSSize::new(size, size)));
    img.setSize(NSSize::new(size, size));
    img.setTemplate(true);
    img
}

/// The glyph in the menu bar's text colour with a coloured dot at the bottom right. Drawn on demand, so it
/// follows light and dark menu bars like a template image does.
pub fn with_dot(glyph: &NSImage, color: &NSColor) -> Retained<NSImage> {
    let size = glyph.size();
    let glyph = glyph.copy();
    let color = color.copy();
    let block = block2::RcBlock::new(move |r: NSRect| -> Bool {
        glyph.drawInRect(r);
        NSColor::labelColor().set();
        NSRectFillUsingOperation(r, NSCompositingOperation::SourceAtop);
        let d = (r.size.width * 0.42).round();
        let dot = rect(r.size.width - d, 0.0, d, d);
        // A clear ring keeps the dot legible where it overlaps the glyph.
        if let Some(ctx) = NSGraphicsContext::currentContext() {
            ctx.setCompositingOperation(NSCompositingOperation::Clear);
            NSBezierPath::bezierPathWithOvalInRect(rect(
                dot.origin.x - 1.5,
                -1.5,
                d + 3.0,
                d + 3.0,
            ))
            .fill();
            ctx.setCompositingOperation(NSCompositingOperation::SourceOver);
        }
        color.set();
        NSBezierPath::bezierPathWithOvalInRect(dot).fill();
        Bool::YES
    });
    NSImage::imageWithSize_flipped_drawingHandler(size, false, &block)
}

/// Puts text on the general pasteboard. Hidden test instances never touch it (it is shared with the live session).
pub fn set_clipboard(text: &str) {
    if hidden_ui() {
        return;
    }
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    pb.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
}

pub fn open_text(path: &Path) {
    let _ = std::process::Command::new("/usr/bin/open")
        .arg("-t")
        .arg(path)
        .spawn();
}

pub fn open_url(url: &str) {
    let _ = std::process::Command::new("/usr/bin/open").arg(url).spawn();
}

pub fn reveal(path: &Path) {
    let _ = std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .spawn();
}

pub fn stamp() -> String {
    format!("[{}]", crate::history::now_iso())
}

pub fn human_bytes(n: u64) -> String {
    match n {
        n if n >= 1 << 30 => format!("{:.1} GB", n as f64 / (1u64 << 30) as f64),
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / (1u64 << 20) as f64),
        n => format!("{} KB", n / 1024),
    }
}

pub fn tilde(p: &Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    p.to_string_lossy().replacen(&home, "~", 1)
}

pub fn set_login_item(on: bool) -> Result<(), String> {
    if !config::instance().is_empty() {
        return Err("not available in a VERBATIM_INSTANCE build".into());
    }
    let path = config::launch_agent_path();
    if !on {
        return std::fs::remove_file(&path)
            .or_else(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    Ok(())
                } else {
                    Err(e)
                }
            })
            .map_err(|e| e.to_string());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\"><dict>\n<key>Label</key><string>{BUNDLE_ID}</string>\n<key>ProgramArguments</key><array><string>{}</string></array>\n\
<key>RunAtLoad</key><true/>\n<key>ProcessType</key><string>Interactive</string>\n</dict></plist>\n",
        exe.display()
    );
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&path, plist).map_err(|e| e.to_string())
}

// ---- Accessibility and synthetic paste (only used when auto-paste is on) ----

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *mut c_void);
    fn CFRelease(cf: *const c_void);
}

pub fn ax_trusted(prompt: bool) -> bool {
    let key = NSString::from_str("AXTrustedCheckOptionPrompt");
    let val = NSNumber::new_bool(prompt);
    let dict = NSDictionary::<NSString, NSNumber>::from_slices(&[&*key], &[&*val]);
    unsafe { AXIsProcessTrustedWithOptions(Retained::as_ptr(&dict).cast()) != 0 }
}

/// Sends ⌘V to the frontmost app. False if the key event couldn't be created.
pub fn post_cmd_v() -> bool {
    const V: u16 = 9;
    const CMD: u64 = 0x0010_0000;
    unsafe {
        for down in [true, false] {
            let e = CGEventCreateKeyboardEvent(std::ptr::null(), V, down);
            if e.is_null() {
                return false;
            }
            CGEventSetFlags(e, CMD);
            CGEventPost(0, e);
            CFRelease(e);
        }
    }
    true
}

#[link(name = "System")]
unsafe extern "C" {
    fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
}

/// Hands freed malloc pages back to the system (after a job or a closed window), so the footprint drops back
/// instead of staying at its high-water mark.
pub fn release_memory() {
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
}

/// Brings Verbatim to the front, except in a `VERBATIM_INSTANCE` build (profiling and tests must never take
/// focus from the live session).
pub fn activate_app(mtm: MainThreadMarker) {
    if crate::config::instance().is_empty() {
        NSApplication::sharedApplication(mtm).activate();
    }
}

/// A `VERBATIM_INSTANCE` build (profiling, tests) is invisible by default: no status item, no global hotkeys or
/// key monitoring, no focus change, no sound, and windows that are built and ordered in (their memory is what
/// is being measured) but fully transparent and click-through. Only set `VERBATIM_VISIBLE_UI=1` when nobody
/// is using this Mac: a visible test instance takes focus, Esc presses and the clipboard. The installed app is never hidden.
pub fn hidden_ui() -> bool {
    hidden_for(
        &crate::config::instance(),
        std::env::var(crate::product::VISIBLE_UI_ENV)
            .ok()
            .as_deref(),
    )
}

fn hidden_for(instance: &str, visible: Option<&str>) -> bool {
    !instance.is_empty() && visible != Some("1")
}

/// Makes a window invisible and click-through in hidden-UI runs (it is still ordered in and drawn, which is
/// what is being measured); no-op otherwise. Moving it off-screen doesn't work: AppKit constrains titled
/// windows back onto a display.
pub fn stage(window: &NSWindow) {
    if hidden_ui() {
        window.setAlphaValue(0.0);
        window.setIgnoresMouseEvents(true);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_instances_are_hidden_unless_explicitly_visible() {
        assert!(
            !super::hidden_for("", None),
            "the installed app shows its UI"
        );
        assert!(!super::hidden_for("", Some("0")));
        assert!(
            super::hidden_for("-dev", None),
            "a test instance is hidden by default"
        );
        assert!(super::hidden_for("-dev", Some("0")));
        assert!(
            super::hidden_for("-dev", Some("yes")),
            "only the exact opt-in shows it"
        );
        assert!(!super::hidden_for("-dev", Some("1")));
    }
}
