use ccm_domain::appearance::{self, Mode};
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::transcript::{Turn, TurnKind};
use rune::{Cx, El, Env, Runtime};

use crate::state::transcript::live::LiveRow;
use crate::state::transcript::{Gap, Part, Row, RowKind, Slot};
use crate::views::transcript::ctx::RowCtx;
use crate::views::transcript::embed::Embed;
use crate::views::transcript::row;

/// A row drawn without the window: no diffs, no hover actions.
struct Drawn {
    row: Row,
    turn: Turn,
    cx: RowCtx,
}

impl Embed for Drawn {
    fn diff(&self, _: &str, head: El, _: &RowCtx) -> El {
        head
    }

    fn actions(&self, _: &Row, _: &RowCtx) -> Option<El> {
        None
    }
}

/// The texts a live standalone output of `text` draws in `mode`, lifted or not.
fn drawn(text: &str, lifted: Vec<Slot>, mode: &'static Mode) -> Vec<String> {
    let kind = RowKind::Live(LiveRow::Output { text: text.to_owned(), lifted });
    let row = Row { key: "live:out:o1".into(), id: "live:out:o1".into(), turn: usize::MAX, kind, gap: Gap::Row, rev: 0, tables: false };
    let turn = Turn {
        uuid: String::new(),
        uuids: Vec::new(),
        sent_as: None,
        merged_uuids: Vec::new(),
        message_ids: Vec::new(),
        fork_uuid: None,
        at_ms: None,
        kind: TurnKind::System { text: String::new() },
    };
    let theme = crate::tokens::theme(&Config::default(), true);
    let cx = RowCtx::new(&theme, mode, Some(600.0), Default::default(), &[]);
    let view = |s: &Drawn, _: &mut Cx<Drawn>| row::build(&s.row, &s.turn, &s.cx, s);
    let mut rt = Runtime::new(Drawn { row, turn, cx }, view, (640.0, 4000.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt.elements().into_iter().filter_map(|e| e.text).collect()
}

/// Output a slash command printed with no prompt in the tail draws as terminal text, every kind of escape stripped,
/// clamped in Truncated until the reader lifts it.
#[test]
fn a_live_standalone_output_draws_as_terminal_text_and_shows_all_once_lifted() {
    let line = "\u{1b}]0;title\u{7}\u{1b}[1mContext\u{1b}[0m \u{1b}_apc\u{1b}\\\u{1b}P$qm\u{1b}\\usage\n";
    let raw = line.repeat(40);
    let mode = appearance::by_id("truncated");
    let lines = |texts: &[String]| texts.iter().map(|t| t.matches("Context usage\n").count()).max().unwrap_or(0);
    let clamped = drawn(&raw, Vec::new(), mode);
    assert!(clamped.iter().all(|t| !t.contains('\u{1b}')), "no escape reaches the page: {clamped:?}");
    assert!((1..40).contains(&lines(&clamped)), "clamped: {clamped:?}");
    let osc_only = drawn(&"\u{1b}]8;;https://x\u{1b}\\link\u{1b}]8;;\u{1b}\\\n".repeat(3), Vec::new(), mode);
    assert!(osc_only.iter().any(|t| t.starts_with("link\nlink\n")) && osc_only.iter().all(|t| !t.contains('\u{1b}')), "{osc_only:?}");
    let lifted = drawn(&raw, vec![(None, Part::Body)], mode);
    assert_eq!(lines(&lifted), 40, "lifted, it shows every line: {lifted:?}");
}
