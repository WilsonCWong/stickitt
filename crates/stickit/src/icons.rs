//! Menu icons: 28 Lucide icons (ISC licence, see assets/fonts/LICENSE-lucide.txt), cut down to a
//! 10 KB font and drawn as text, so they take the text's colour and size like any label.

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping};

const FAMILY: &str = "lucide";
const DATA: &[u8] = include_bytes!("../../../assets/fonts/lucide-subset.ttf");

pub const CHECK: &str = "\u{e06c}";
pub const TRASH: &str = "\u{e18e}";
pub const LINK: &str = "\u{e102}";
pub const NOTE: &str = "\u{e0cc}";
pub const NONE: &str = "\u{e051}";
pub const CHEVRON_DOWN: &str = "\u{e06d}";
pub const BACK: &str = "\u{e06e}";
pub const FORWARD: &str = "\u{e06f}";
pub const TEXT: &str = "\u{e198}";
pub const TODO: &str = "\u{e16a}";
pub const H1: &str = "\u{e385}";
pub const H2: &str = "\u{e386}";
pub const H3: &str = "\u{e387}";
pub const BULLETS: &str = "\u{e106}";
pub const NUMBERS: &str = "\u{e1d1}";
pub const QUOTE: &str = "\u{e239}";
pub const TABLE: &str = "\u{e17d}";
pub const CALLOUT: &str = "\u{e1c2}";
pub const CODE: &str = "\u{e093}";
pub const DIVIDER: &str = "\u{e11c}";
pub const REMINDER: &str = "\u{e059}";
pub const SMILE: &str = "\u{e164}";
pub const COMPACT: &str = "\u{e11b}";
pub const HISTORY: &str = "\u{e1f5}";
pub const EXPORT: &str = "\u{e0b2}";
pub const PLUS: &str = "\u{e13d}";
pub const SETTINGS: &str = "\u{e154}";
pub const QUIT: &str = "\u{e140}";

/// Makes the icons available to `fonts` (once, at startup).
pub fn load(fonts: &mut FontSystem) {
    fonts.db_mut().load_font_data(DATA.to_vec());
}

/// One icon, laid out at `size` px.
pub fn label(fonts: &mut FontSystem, icon: &str, size: f32) -> Buffer {
    let mut b = Buffer::new_empty(Metrics::new(size, size));
    b.set_text(icon, &Attrs::new().family(Family::Name(FAMILY)), Shaping::Advanced, None);
    b.shape_until_scroll(fonts, false);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_come_from_the_icon_font() {
        let mut fonts = FontSystem::new_with_locale_and_db("en-US".into(), cosmic_text::fontdb::Database::new());
        load(&mut fonts);
        for icon in
            [CHECK, TRASH, LINK, NOTE, NONE, CHEVRON_DOWN, BACK, FORWARD, TEXT, TODO, H1, H2, H3, BULLETS, NUMBERS]
                .into_iter()
                .chain([
                    QUOTE, TABLE, CALLOUT, CODE, DIVIDER, REMINDER, SMILE, COMPACT, HISTORY, EXPORT, PLUS, SETTINGS,
                ])
                .chain([QUIT])
        {
            let b = label(&mut fonts, icon, 16.0);
            let run = b.layout_runs().next().expect("laid out");
            assert!(run.line_w > 4.0, "{icon:?} has a glyph");
            assert!(run.glyphs.iter().all(|g| g.glyph_id != 0), "{icon:?} is in the font");
        }
    }
}
