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

#[test]
fn only_advertised_claims_follow_the_latest_local_home_and_canonical_id() -> Result<(), Box<dyn std::error::Error>> {
    use ccm_domain::{
        SessionId,
        backend::{SessionActivity, wire::CLAIM_HOSTS},
    };
    let mut replay = Replay::default();
    let first = Command::WindowOpened { key: "main#1".into(), window_number: Some(8) };
    let other = Command::WindowOpened { key: "other#2".into(), window_number: Some(9) };
    replay.observe(&first);
    replay.observe(&other);
    let id = SessionId::new("launch")?;
    let canonical = SessionId::new("thread")?;
    let activity = |session: &SessionId, window: Option<&str>| SessionActivity {
        session: session.clone(),
        state: Default::default(),
        phase: Default::default(),
        window: window.map(str::to_owned),
    };
    replay.activity(&[activity(&id, Some("other#2"))]);
    replay.activity(&[activity(&id, Some("main#1")), activity(&SessionId::new("external")?, None)]);
    replay.rekey(&id, &canonical);
    let caps = [CLAIM_HOSTS.to_owned()];
    let claim = Command::ClaimHosts { key: "main#1".into(), sessions: vec![canonical.clone()] };
    assert_eq!(replay.commands(&caps), [first.clone(), claim.clone(), other.clone()], "claim only the host's latest home after opening it");
    assert_eq!(replay.commands(&[]), [first.clone(), other.clone()], "an older peer cannot decode ClaimHosts");
    replay.activity(&[]);
    assert_eq!(
        replay.commands(&caps),
        [first.clone(), claim.clone(), other.clone()],
        "an ended host stays remembered on its last window across reconnects"
    );
    replay.deleted(std::slice::from_ref(&canonical));
    assert_eq!(replay.commands(&caps), [first, other.clone()], "a deleted session is forgotten");
    replay.activity(&[activity(&canonical, Some("main#1"))]);
    replay.observe(&Command::WindowClosed { key: "main#1".into() });
    assert_eq!(replay.commands(&caps), [other], "a closed window cannot reclaim a host");
    Ok(())
}
