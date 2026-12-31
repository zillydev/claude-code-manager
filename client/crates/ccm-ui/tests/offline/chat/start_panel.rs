//! The model panel over a new session's start screen hangs from the box's left edge, so it covers the title and the
//! folder's and branch's icons whole on every provider's tab, never leaving slivers of them beside it.

use ccm_domain::Provider;
use ccm_ui::state::chat::reveal::MODEL_MENU;
use rune::{Key, Mods};

use super::start_tabs::every_cached;
use crate::support::{NARROW, SCALE, click, elements, press, rect, settle};

#[test]
fn no_sliver_of_the_start_screens_text_shows_left_of_the_panel() {
    let mut app = every_cached().start();
    let cwd = app.listed("inbox/login").cwd.unwrap_or_default();
    app.rt.update(|s, _| s.session_mut().new_session(&cwd));
    app.pump_until("the start screen", |rt| elements(rt).has("start-title"));
    app.pump_until("every provider's models", |rt| rt.state.session().data().infos.len() == Provider::ALL.len());
    click(&mut app.rt, "composer");
    press(&mut app.rt, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
    for size in [ccm_ui::tokens::MIN_WINDOW, NARROW, ccm_ui::tokens::WINDOW] {
        app.rt.set_viewport(size, SCALE);
        for _ in Provider::ALL {
            settle(&mut app.rt);
            let tab = app.rt.state.session().start_tab();
            let ([bx, _, bw, _], [px, py, pw, ph]) = (rect(&app.rt, "composer-box"), rect(&app.rt, MODEL_MENU));
            assert!((px - bx).abs() <= 1.0 && px + pw <= bx + bw + 0.5, "{tab:?} at {size:?}: the panel {px}+{pw} on the box {bx}+{bw}");
            let heading: Vec<_> = app.rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("/start-facts-col/")).collect();
            assert!(!heading.is_empty());
            let right = px + pw;
            assert!(bx + bw - right < 0.5 || bx + bw - right >= 40.0, "{tab:?} at {size:?}: a strip {} wide beside it", bx + bw - right);
            let chip = rect(&app.rt, "model-chip")[1];
            assert!((chip - (py + ph) - ccm_ui::tokens::size::MENU_GAP).abs() < 0.5, "{tab:?} at {size:?}: right over the chip");
            for e in heading {
                let [x, y, w, h] = e.rect;
                let beside = w > 0.0 && x < px && y < py + ph && y + h > py;
                assert!(!beside, "{tab:?} at {size:?}: {} starts at {x}, left of the panel's {px}", e.path);
            }
            press(&mut app.rt, Key::Tab, Mods::default());
        }
    }
}
