use super::super::Data;
use ccm_domain::{Event, SessionId, backend::MetaCommand};

#[test]
fn manual_titles_follow_rekeys_and_ignore_superseded_or_cancelled_answers() {
    let id = |s: &str| SessionId::new(s).unwrap_or_else(|e| panic!("{e}"));
    let (f, g) = (id("fork"), id("new"));
    let mut data = Data::default();
    data.asking_title(&f, 1);
    data.absorb(Event::SessionRekeyed { from: f, to: g.clone() });
    assert!(data.retitling(&g));
    let answer = |ask| Event::TitleRegenerated { session: g.clone(), ask, title: Ok("manual".into()) };
    data.asking_title(&g, 2);
    data.absorb(answer(1));
    assert!(data.take_named().is_empty());
    data.absorb(answer(2));
    assert_eq!(data.take_named(), [(g.clone(), "manual".into())]);
    data.asking_title(&g, 3);
    data.sending_meta(MetaCommand::SetAlias { session: g.clone(), alias: Some("Mine".into()) });
    data.absorb(answer(3));
    assert!(data.take_named().is_empty());
}
