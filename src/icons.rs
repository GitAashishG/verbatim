//! Menu-bar glyphs: 22×22 monochrome SVGs, used as template images (macOS tints them for light and dark).

/// (name, label, SVG). The first is the default.
pub const ICONS: &[(&str, &str, &str)] = &[
    (
        "keycap",
        "Keycap",
        include_str!("../packaging/icons/keycap.svg"),
    ),
    ("wave", "Wave", include_str!("../packaging/icons/wave.svg")),
    (
        "quote",
        "Quote",
        include_str!("../packaging/icons/quote.svg"),
    ),
    ("nib", "Nib", include_str!("../packaging/icons/nib.svg")),
    (
        "cursor",
        "Cursor",
        include_str!("../packaging/icons/cursor.svg"),
    ),
    (
        "monogram",
        "Monogram",
        include_str!("../packaging/icons/monogram.svg"),
    ),
    (
        "quotes",
        "Quotes",
        include_str!("../packaging/icons/quotes.svg"),
    ),
    (
        "wave-to-text",
        "Wave to text",
        include_str!("../packaging/icons/wave-to-text.svg"),
    ),
    (
        "quill",
        "Quill",
        include_str!("../packaging/icons/quill.svg"),
    ),
    (
        "Aa-arcs",
        "Aa arcs",
        include_str!("../packaging/icons/Aa-arcs.svg"),
    ),
];

/// SVG text for a configured icon: a built-in name, or a path to an SVG file. Unknown names fall back to the default.
pub fn svg(name: &str) -> std::borrow::Cow<'static, str> {
    if let Some(i) = ICONS.iter().find(|i| i.0 == name) {
        return i.2.into();
    }
    if name.ends_with(".svg") {
        if let Ok(s) = std::fs::read_to_string(name) {
            return s.into();
        }
    }
    ICONS[0].2.into()
}
