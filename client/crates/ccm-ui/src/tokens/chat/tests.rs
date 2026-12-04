//! The chat tokens' rules: the dock lines up with the reading column, the box and cards keep the transcript its share,
//! the menus never shrink past four rows, and the chat colours match the Tauri app's in both appearances.

use ccm_domain::backend::settings::Config;

use super::*;
use crate::tokens::glyphs::SQUARE;
use crate::tokens::glyphs::chat::{ARROW_UP_BOLD, CORNER_DOWN_LEFT, GIT_BRANCH, PAPERCLIP, PEN_LINE_THIN, PENCIL, SPINNER, SQUARE_FILLED};
use crate::tokens::{palette, theme};

fn config(edit: impl FnOnce(&mut Config)) -> Config {
    let mut c = Config::default();
    edit(&mut c);
    c
}

#[test]
fn the_dock_is_the_reading_column_plus_its_padding() {
    let t = theme(&Config::default(), true);
    let (Some(w), Some(dock)) = (t.reading_w, t.dock_max_w()) else { panic!("a centred column by default") };
    assert_eq!(dock - 2.0 * t.dock_pad_x(), w, "the dock's content is exactly the column");
    assert_eq!((t.dock_pad_x(), t.dock_pad_top(), t.dock_pad_bottom(), t.dock_gap()), (16.0, 4.0, 8.0, 4.0));
    let wide = theme(&config(|c| c.ui.reading_column = "wide".into()), true);
    assert_eq!(wide.dock_max_w(), None, "the whole pane when Settings asks for it");
    let compact = theme(&config(|c| c.typography.density = "compact".into()), true);
    assert!(compact.dock_pad_x() < t.dock_pad_x());
}

#[test]
fn the_box_and_a_card_leave_the_transcript_its_share() {
    let t = theme(&Config::default(), true);
    // At 14 pt: 8 em is 112, a quarter of 800 is 200.
    assert_eq!(t.dock_max_h(800.0), 600.0);
    assert_eq!(t.dock_max_h(420.0), 420.0 - 112.0, "a short pane keeps 8 em");
    assert_eq!(t.dock_max_h(50.0), 0.0);
    assert_eq!(t.request_max_h(800.0), 400.0);
    assert_eq!(t.composer_max_h(800.0), 15.5 * 14.0);
    assert_eq!(t.composer_max_h(420.0), 0.4 * 420.0);
    assert!(t.chat_narrow(419.0) && !t.chat_narrow(420.0), "30 em at 14 pt");
    assert_eq!(t.pill_pad(), 10.0);
    assert_eq!(t.queue_pad_y(), 6.0);
}

#[test]
fn dock_menus_fit_their_room_but_keep_four_rows() {
    let t = theme(&Config::default(), true);
    assert_eq!(t.dock_menu_h(1000.0), DOCK_MENU_MAX_H);
    assert_eq!(t.dock_menu_h(208.0), 200.0);
    assert_eq!(t.dock_menu_h(40.0), DOCK_MENU_ROW_H * 4.0);
    assert_eq!((t.model_menu_h(1000.0), t.model_menu_h(40.0)), (992.0, DOCK_MENU_ROW_H * 4.0), "the model menu has no 256 cap");
    assert_eq!((t.dock_menu_w(), t.command_name_max_w()), (448.0, 168.0));
}

#[test]
fn the_start_screens_title_is_text_lg() {
    let t = theme(&Config::default(), true);
    let title = t.chat_title();
    assert_eq!((title.size, title.line_height, title.weight), (15.75, 24.5, t.font.body.weight));
    let large = theme(&config(|c| c.typography.font_size = 18), true).chat_title();
    assert!(large.size > title.size, "it scales with the font size");
}

#[test]
fn chat_colours_follow_the_tauri_app() {
    for dark in [true, false] {
        let p = palette(dark);
        let sel = p.composer_selection;
        assert_eq!((sel.r, sel.g, sel.b), (p.accent.r, p.accent.g, p.accent.b), "dark: {dark}: the accent");
        assert!((sel.a - 0.35).abs() < 0.01, "dark: {dark}: at 35%: {}", sel.a);
        assert_ne!(sel, p.text_selection);
        assert!((p.scrim_faint.a - 0.3).abs() < 0.01 && p.scrim_faint.r == 0.0);
        // CSS `brightness(110%)` scales each sRGB channel and clips at 255.
        let srgb = |c: rune::Color| {
            let h = c.hex();
            [1, 3, 5].map(|i| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).map_or(0.0, f32::from))
        };
        for (base, hover) in srgb(p.accent_emphasis).into_iter().zip(srgb(p.accent_emphasis_hover)) {
            assert!((hover - (base * 1.1).min(255.0)).abs() <= 1.0, "dark: {dark}: {hover} is not 110% of {base}");
        }
    }
}

#[test]
fn clocks() {
    assert_eq!(CLOCK_TICK.as_millis(), 1000);
    assert_eq!(SPIN_PERIOD, 1.0, "animate-spin turns once a second");
}

#[test]
fn every_chat_glyph_draws_and_stop_is_filled() {
    const PX: u32 = 24;
    let covered = |icon| rune::text::icon_coverage(icon, PX).iter().filter(|c| **c > 0).count();
    for (name, icon) in [
        ("spinner", &SPINNER),
        ("arrow", &ARROW_UP_BOLD),
        ("stop", &SQUARE_FILLED),
        ("return", &CORNER_DOWN_LEFT),
        ("paperclip", &PAPERCLIP),
        ("pencil", &PENCIL),
        ("pen", &PEN_LINE_THIN),
        ("branch", &GIT_BRANCH),
    ] {
        assert!(covered(icon) > 0, "{name} draws nothing");
    }
    let centre = |icon| rune::text::icon_coverage(icon, PX)[(PX * PX / 2 + PX / 2) as usize];
    assert!(centre(&SQUARE_FILLED) > 0 && centre(&SQUARE) == 0, "Stop's square is solid, a card's tick box is not");
}
