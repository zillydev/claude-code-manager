use std::sync::mpsc::{Receiver, sync_channel};

use ccm_domain::backend::wire::ClientFrame;
use ccm_domain::{Command, Event};

use super::{ImageKey, Replay};

fn sent(rx: &Receiver<ClientFrame>) -> Vec<String> {
    rx.try_iter()
        .filter_map(|frame| match frame {
            ClientFrame::Command { command, .. } => match command.0 {
                Command::ReadImage { path } => Some(path),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn a_read_asked_while_the_same_one_is_out_runs_again_after_its_answer() {
    let (tx, rx) = sync_channel(8);
    let mut replay = Replay::default();
    replay.read(1, ImageKey::Transcript("a.png".into()));
    replay.dispatch(&tx);
    assert_eq!(sent(&rx), ["a.png"]);

    replay.read(2, ImageKey::Transcript("a.png".into()));
    replay.read(3, ImageKey::Transcript("a.png".into()));
    replay.read(4, ImageKey::Transcript("b.png".into()));
    replay.dispatch(&tx);
    assert_eq!(sent(&rx), ["b.png"], "the same file is never read twice at once, and another one is not held behind it");

    replay.answered(&Event::ImageRead { path: "a.png".into(), read: Err("not_found".into()) });
    replay.dispatch(&tx);
    assert_eq!(sent(&rx), ["a.png"], "one follow-up read, however many were asked while it was out");
    replay.answered(&Event::ImageRead { path: "a.png".into(), read: Err("not_found".into()) });
    replay.dispatch(&tx);
    assert!(sent(&rx).is_empty(), "an answered read is not asked again");
}
