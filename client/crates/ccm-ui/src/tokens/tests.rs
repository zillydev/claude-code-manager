//! The tokens' rules: which palette a theme setting picks, how typography and density scale, and how the sidebar
//! fits a window.

use ccm_domain::Provider;
use ccm_domain::backend::settings::Config;
use rune::tok::Family;

use super::glyphs::{AGY, CLAUDE, CODEX, OPENCODE, Status, provider};
use super::layout::{LIST, LIST_DEFAULT, SIDEBAR, SIDEBAR_MAX, SIDEBAR_MIN};
use super::palette::{AA_MARK, AA_TEXT, contrast, drawn_over};
use super::typography::{mono_family, ui_family};
use super::{CHROME, Density, color_scheme, is_dark, palette, theme};
use rune::ColorScheme;

fn config(edit: impl FnOnce(&mut Config)) -> Config {
    let mut c = Config::default();
    edit(&mut c);
    c
}

#[test]
fn the_theme_setting_picks_github_dark_light_or_the_system() {
    for (setting, system_dark, dark) in
        [("github-dark", false, true), ("light", true, false), ("system", true, true), ("system", false, false), ("solarized", false, true)]
    {
        assert_eq!(is_dark(setting, system_dark), dark, "{setting} with the system dark: {system_dark}");
        let t = theme(&config(|c| c.theme = setting.into()), system_dark);
        assert_eq!(t.p.dark, dark);
        assert_eq!(*t.p, *palette(dark));
    }
    assert_ne!(palette(true).bg, palette(false).bg);
    let schemes = ["github-dark", "light", "system", "solarized"].map(color_scheme);
    assert_eq!(schemes, [ColorScheme::Dark, ColorScheme::Light, ColorScheme::System, ColorScheme::Dark], "native chrome follows the pref");
}

#[test]
fn font_size_scales_every_style_and_is_clamped() {
    let small = theme(&config(|c| c.typography.font_size = 12), true).font;
    let large = theme(&config(|c| c.typography.font_size = 18), true).font;
    assert_eq!((small.body.size, large.body.size), (12.0, 18.0));
    assert!(large.body.size > large.dialog_title.size && large.dialog_title.size > large.control.size);
    let past = theme(&config(|c| c.typography.font_size = 40), true).font;
    assert_eq!(past.body.size, 18.0, "a hand-edited size past the range draws at the range's end");
}

#[test]
fn compact_density_shrinks_spacing_and_rows() {
    let comfortable = theme(&Config::default(), true);
    let compact = theme(&config(|c| c.typography.density = "compact".into()), true);
    assert_eq!(Density::from_setting("compact"), Density::Compact);
    assert!(compact.space.md < comfortable.space.md);
    assert!(compact.row_h < comfortable.row_h && compact.tab_strip_h < comfortable.tab_strip_h);
}

#[test]
fn font_preferences_name_rune_families() {
    assert_eq!(ui_family("system"), Family::Sans);
    assert_eq!(ui_family("inter"), Family::Named("Inter"));
    assert_eq!(ui_family("Avenir Next"), Family::Named("Avenir Next"));
    assert_eq!(mono_family("system"), Family::SystemMono);
    assert_eq!(mono_family("jetbrains-mono"), Family::Named("JetBrains Mono"));
    assert_eq!(mono_family("Iosevka"), Family::Named("\"Iosevka\", Menlo"));
    let Family::Named(a) = ui_family("Avenir Next") else { panic!("a custom family is named") };
    let Family::Named(b) = ui_family("Avenir Next") else { panic!("a custom family is named") };
    assert!(std::ptr::eq(a, b), "a custom family is interned once");
}

#[test]
fn the_sidebar_fits_the_window_shrinking_before_the_main_pane() {
    assert_eq!(SIDEBAR.room(None), SIDEBAR_MAX);
    assert_eq!(SIDEBAR.drawn(320, Some(1280.0)), 320);
    // 820 wide leaves 820 - 420 - 6 = 394 for the sidebar.
    assert_eq!(SIDEBAR.room(Some(820.0)), 394);
    assert_eq!(SIDEBAR.drawn(560, Some(820.0)), 394);
    // Below the sum of the minimums the sidebar holds its minimum and the main pane gives way.
    assert_eq!(SIDEBAR.drawn(320, Some(560.0)), SIDEBAR_MIN);
    assert_eq!(SIDEBAR.dragged(320, -500.0, Some(1280.0)), SIDEBAR_MIN);
    assert_eq!(SIDEBAR.dragged(320, 500.0, Some(1280.0)), SIDEBAR_MAX);
    assert_eq!(SIDEBAR.dragged(320, 40.4, Some(1280.0)), 360);
    assert_eq!(LIST.drawn(LIST_DEFAULT, Some(1040.0)), 400);
    assert_eq!(LIST.drawn(LIST_DEFAULT, Some(820.0)), 394, "the todo keeps its 420");
    assert!(LIST.splits(766.0) && !LIST.splits(765.9), "one pane under 766");
}

#[test]
fn a_tag_takes_its_stored_colour_else_one_picked_by_its_name() {
    let p = palette(true);
    assert_eq!(p.tag("#f85149", "bug"), p.tags[0]);
    let picked = p.tag("not a colour", "docs");
    assert!(p.tags.contains(&picked));
    assert_eq!(picked, p.tag("", "docs"), "the same name always picks the same colour");
}

#[test]
fn each_provider_has_its_own_mark_and_name() {
    let marks = [(Provider::Claude, &CLAUDE), (Provider::Agy, &AGY), (Provider::Codex, &CODEX), (Provider::OpenCode, &OPENCODE)];
    for (cli, mark) in marks {
        let (drawn, name) = provider(cli);
        assert!(std::ptr::eq(drawn, mark), "{cli:?}");
        assert_eq!(name, cli.as_str());
    }
}

#[test]
fn status_dots_run_green_wait_amber_and_read_unread_in_the_accent() {
    let p = palette(true);
    let colors = [Status::Running, Status::Waiting, Status::Unread, Status::Idle].map(|s| s.color(p));
    assert_eq!(colors, [Some(p.working), Some(p.warning), Some(p.accent), None]);
}

#[test]
fn text_on_a_filled_button_reads_at_aa_contrast_and_hover_steps_off_the_surface() {
    for dark in [true, false] {
        let p = palette(dark);
        for fill in [p.accent_emphasis, p.danger_emphasis] {
            assert!(contrast(p.on_accent, fill) >= 4.5, "dark: {dark}: {:.2}", contrast(p.on_accent, fill));
        }
        // The hover fill steps away from the surface toward the text, in either appearance.
        let toward_text = (p.hover.luminance() > p.surface.luminance()) == dark;
        assert!(toward_text && contrast(p.hover, p.surface) >= 1.05, "dark: {dark}: {:.3}", contrast(p.hover, p.surface));
    }
}

/// A selected todo's title is at full strength and its facts still read, on the pill, under the pointer and at rest.
#[test]
fn a_todos_row_reads_at_aa_contrast_selected_or_not() {
    for dark in [true, false] {
        let p = palette(dark);
        for (ground, lit, what) in
            [(p.surface, false, "at rest"), (drawn_over(p.picked, p.surface), true, "selected"), (p.highlight, true, "under the keys")]
        {
            let (title, facts) = (contrast(p.text, ground), contrast(p.muted_on(lit), ground));
            assert!(facts >= AA_TEXT, "dark: {dark}: a row's facts {what} read at {facts:.2}: draw them in muted_on(lit)");
            let link = contrast(if lit { p.accent_soft } else { p.accent }, ground);
            assert!(link >= AA_TEXT, "dark: {dark}: a settled row's Undo {what} reads at {link:.2}: draw it in accent_soft");
            assert!(title > facts, "dark: {dark}: the title {what} is the loudest thing in its row: {title:.2} over {facts:.2}");
        }
    }
}

#[test]
fn a_rows_soft_accent_and_the_running_badge_read_at_aa_contrast() {
    for dark in [true, false] {
        let p = palette(dark);
        let tint = |c: rune::Color| drawn_over(c, p.surface);
        for (ground, what) in [(p.surface, "surface"), (p.hover, "hover"), (tint(p.selection), "open row"), (tint(p.picked), "picked row")]
        {
            let ratio = contrast(p.accent_soft, ground);
            assert!(ratio >= 4.5, "dark: {dark}: a fork count on the {what} reads at {ratio:.2}, under AA's 4.5: darken accent_soft");
        }
        let badge = contrast(p.on_working, p.working);
        assert!(badge >= 4.5, "dark: {dark}: the running badge's count reads at {badge:.2}, under AA's 4.5");
    }
}

#[test]
fn a_count_of_running_workers_reads_at_aa_contrast_on_every_ground_it_sits_on() {
    for dark in [true, false] {
        let p = palette(dark);
        let row = |tint: rune::Color| drawn_over(tint, p.surface);
        let grounds = [
            (p.raised, "popover"),
            (p.surface, "surface"),
            (row(p.selection), "open row"),
            (row(p.picked), "picked row"),
            (p.hover, "hover"),
            (p.highlight, "highlight"),
        ];
        for (ground, what) in grounds {
            let ratio = contrast(p.at_work(false), ground);
            assert!(ratio >= AA_TEXT, "dark: {dark}: a running count on the {what} reads at {ratio:.2}: darken working_text");
        }
    }
}

#[test]
fn tag_names_details_labels_and_find_ruler_ticks_read_at_aa_contrast() {
    // The palette's tags, every team colour and colours users store (GitHub Dark's and Light's own).
    let stored = ["#f85149", "#3fb950", "#58a6ff", "#d29922", "#a371f7", "#ffffff", "#000000", "#ffff00", "#0d1117"];
    for dark in [true, false] {
        let p = palette(dark);
        let tags = p.tags.into_iter().chain(stored.iter().map(|s| p.tag(s, "")));
        for tag in tags {
            let ink = p.tag_ink(tag);
            for ground in [p.surface, p.raised, drawn_over(p.selection, p.surface)].map(|g| drawn_over(p.tag_fill(tag), g)) {
                let ratio = contrast(ink, ground);
                assert!(ratio >= AA_TEXT, "dark: {dark}: tag {} reads at {ratio:.2} on its chip: tag_ink stops short", tag.hex());
            }
        }
        let label = contrast(p.muted, p.raised);
        assert!(label >= AA_TEXT, "dark: {dark}: a Details label reads at {label:.2}: draw it in muted at full strength");
        // A tick's ring is what lies next to it, over the canvas or the scroll thumb alike.
        let (tick, current) = (contrast(p.ruler_tick(), p.ruler_ring()), contrast(p.ruler_current, p.ruler_ring()));
        assert!(tick >= AA_MARK && current >= AA_MARK, "dark: {dark}: ruler ticks read at {tick:.2} and {current:.2}, under 3:1");
    }
}

#[test]
fn a_row_draws_as_many_tag_chips_as_its_width_leaves_room_for() {
    let t = theme(&Config::default(), true);
    assert!((1..super::ROW_TAGS).contains(&t.row_tags(SIDEBAR_MIN as f32)), "the narrowest sidebar shows some, not all");
    assert_eq!(t.row_tags(Config::default().ui.sidebar_width as f32), super::ROW_TAGS);
    let counts: Vec<usize> = (SIDEBAR_MIN..=SIDEBAR_MAX).map(|w| t.row_tags(w as f32)).collect();
    assert!(counts.windows(2).all(|w| w[0] <= w[1]), "a wider sidebar never shows fewer");
    let large = theme(&config(|c| c.typography.font_size = 18), true);
    assert!(large.row_tags(320.0) <= t.row_tags(320.0), "larger type fits fewer");
}

#[test]
fn a_rows_model_yields_only_where_its_floor_and_the_rest_of_the_line_would_not_fit() {
    let (min, max) = (SIDEBAR_MIN as f32, Config::default().ui.sidebar_width as f32);
    let (normal, large) = (theme(&Config::default(), true), theme(&config(|c| c.typography.font_size = 18), true));
    let compact = theme(&config(|c| (c.typography.font_size, c.typography.density) = (18, "compact".into())), true);
    assert!(normal.row_model(min, true, true, 0), "default type keeps it at the narrowest beside a fork count and a note");
    assert!(compact.row_model(min, true, true, 0), "so does the largest type, compact: a note costs only its glyph");
    assert!(!large.row_model(min, true, true, 0), "the largest type at the default density drops it there");
    for t in [&normal, &large, &compact] {
        assert!(t.row_model(min, true, false, 0) && t.row_model(min, false, true, 0), "one mark never drops it");
        assert!(t.row_model(max, true, true, 5), "the default width holds every fact");
        let widths: Vec<bool> = (SIDEBAR_MIN..=SIDEBAR_MAX).map(|w| t.row_model(w as f32, true, true, 5)).collect();
        assert!(widths.windows(2).all(|w| w[0] <= w[1]), "a wider sidebar never drops it");
        assert!(t.row_forks(min, true, 0), "with no workers a fork count always shows");
        assert!(t.row_forks(max, true, 9), "the default width holds it beside `1 waiting`");
        assert!(!t.row_forks(min, true, 9), "the narrowest gives the room to the workers");
    }
}

#[test]
fn the_sidebar_and_header_bands_sit_on_the_surface_apart_from_the_canvas() {
    for dark in [true, false] {
        let p = palette(dark);
        assert_ne!(p.surface, p.bg, "dark: {dark}: the sidebar reads apart from the main pane");
        assert!(contrast(p.border, p.surface) > contrast(p.hover, p.surface), "dark: {dark}: a hairline outranks a hover");
        for role in [p.user, p.assistant, p.accent, p.muted] {
            assert!(contrast(role, p.bg) >= 3.0, "dark: {dark}: a role colour reads on the canvas");
        }
    }
}

#[test]
fn a_terminal_run_takes_its_theme_slot_and_inverse_swaps_and_dim_fades() {
    use ccm_domain::ansi::{Ink, Run, Style};
    let p = palette(true);
    let run = |style: Style| p.term_span(&Run { start: 0, end: 1, style }, p.muted);
    let red = run(Style { fg: Some(Ink::Slot(1)), bold: true, ..Style::default() });
    assert_eq!((red.color, red.bg, red.weight), (Some(p.ansi(1)), None, Some(600.0)));
    let plain = run(Style { underline: true, ..Style::default() });
    assert_eq!((plain.color, plain.underline), (Some(p.muted), Some(p.muted)), "no colour set reads as the text's");
    let inverse = run(Style { inverse: true, ..Style::default() });
    assert_eq!((inverse.color, inverse.bg), (Some(p.tool_body), Some(p.muted)), "inverse paints the text colour behind the body's");
    let dim = run(Style { fg: Some(Ink::Rgb([255, 0, 0])), dim: true, ..Style::default() });
    assert_eq!(dim.color.map(|c| c.a), Some(super::opacity::ANSI_DIM));
}

/// Every window is a standard titled one: AppKit draws the traffic lights in its own titlebar, above the content.
#[test]
fn windows_keep_the_standard_macos_titlebar() {
    assert_eq!(
        (CHROME.full_size_content, CHROME.traffic_lights),
        (false, None),
        "content under a transparent titlebar puts the traffic lights over the tab strip"
    );
    assert_eq!(CHROME.traffic_light_rects(), None);
    assert_eq!(CHROME.titlebar_inset(), 0.0);
}

#[test]
fn a_usage_bars_figure_reads_on_the_popover_and_its_fill_stands_off_the_track() {
    for dark in [true, false] {
        let p = palette(dark);
        for (name, figure, fill) in [("normal", p.text, p.accent), ("warning", p.warning, p.warning), ("critical", p.danger, p.danger)] {
            let read = contrast(figure, p.raised);
            assert!(read >= AA_TEXT, "dark: {dark}: a {name} % reads at {read:.2} on the popover");
            // The track is the border's line: a fill must show against it as a mark does.
            let mark = contrast(fill, p.border);
            assert!(mark >= AA_MARK, "dark: {dark}: a {name} bar's fill shows at {mark:.2} on its track");
        }
    }
}
