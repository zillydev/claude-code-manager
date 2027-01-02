//! The thirteen invariants of the translator, each over random interleavings of the user, another client, another
//! program's server, the model's steps, lost answers, dropped streams, crashes and stops of the service.

use std::collections::BTreeSet;

use ccm_core::http::Method;
use ccm_core::service_driver::Say;
use ccm_core::timing;
use ccm_core::wire::Wire;
use ccm_domain::backend::chat::{PromptStage, SendMode};
use ccm_domain::backend::request::RequestAnswer;
use proptest::prelude::*;
use serde_json::json;

use super::model::{From, Power, Step};
use super::ops::*;
use super::rig::{Rig, spec};

/// Each prompt is answered if and only if the service ran it, else its text is in the box again, once.
pub fn prompts_end_once(ops: &[Op], auto: bool) -> Result<(), TestCaseError> {
    let mut rig = Rig::opened(spec(auto));
    rig.run(ops);
    rig.wind_up();
    rig.check();
    let commands: BTreeSet<&str> =
        rig.said.iter().filter_map(|s| if let Say::Call(c) = s { c.path.ends_with("/command").then_some("") } else { None }).collect();
    for (prompt, fates) in rig.fates() {
        prop_assert_eq!(fates.len(), 1, "{} ended {:?}: {:#?}", prompt, fates, rig.events);
        let ran = rig.service.ran(&prompt);
        let returned = rig.returned.iter().filter(|p| p.0 == prompt).count();
        prop_assert_eq!(returned, usize::from(fates[0] == PromptStage::Cancelled), "{} in the box", prompt);
        if fates[0] == PromptStage::Completed {
            // A command's prompt and a compaction are not signed.
            prop_assert!(ran.is_some() || !commands.is_empty() || rig.compacted(), "{} never ran", prompt);
        } else if let Some(turn) = ran {
            // Let go while the service was stopped: `a_stop_survives_a_restart` has what becomes of those.
            prop_assert!(rig.watch.returned_stopped.contains(&prompt), "{} went back to the box and ran: {:?}", prompt, turn);
        }
    }
    prop_assert!(rig.queue.prompts().is_empty(), "{:?}", rig.queue.prompts());
    Ok(())
}

/// Every turn ccm opened ends once, as the service ended it, and none is open that the service does not run.
pub fn turns_end_once(ops: &[Op], auto: bool) -> Result<(), TestCaseError> {
    let mut rig = Rig::opened(spec(auto));
    rig.run(ops);
    rig.settle();
    rig.check();
    let root = rig.root();
    let runs = rig.service.power == Power::On && rig.service.open_turn(&root).is_some();
    prop_assert!(!runs || rig.wire.in_turn(), "a turn runs that ccm does not know of");
    prop_assert!(runs || !rig.wire.in_turn() || rig.service.power != Power::On, "ccm says a turn runs");
    rig.wind_up();
    rig.check();
    prop_assert!(!rig.wire.in_turn(), "{:#?}", rig.events);
    for (prompts, ok, interrupted) in rig.turns() {
        for turn in prompts.iter().filter_map(|p| rig.service.ran(&p.0)) {
            let told = if interrupted {
                "interrupted"
            } else if ok {
                "succeeded"
            } else {
                "failed"
            };
            prop_assert!(turn.outcome == Some(told) || (interrupted && rig.watch.stopped), "{:?} was said to be {}", turn, told);
        }
    }
    Ok(())
}

/// No prompt of ours is left in an idle session, where whatever wakes it next would run it.
pub fn nothing_waits(ops: &[Op], auto: bool) -> Result<(), TestCaseError> {
    let mut rig = Rig::opened(spec(auto));
    rig.run(ops);
    rig.settle();
    let root = rig.root();
    if rig.service.power == Power::On && rig.service.is_idle(&root) {
        prop_assert_eq!(rig.waiting(), Vec::<String>::new());
        prop_assert!(!rig.queue.turn_active(), "the host waits for a turn that never comes: {:?}", rig.queue);
    }
    rig.check();
    Ok(())
}

/// The cards shown are the open requests of the session, its subagents and, while a turn runs, its folder.
pub fn cards_agree(ops: &[Op], auto: bool) -> Result<(), TestCaseError> {
    let mut rig = Rig::opened(spec(auto));
    rig.run(ops);
    rig.settle();
    rig.check();
    let shown: BTreeSet<String> = rig.cards.keys().cloned().collect();
    let folder = rig.wire.in_turn();
    let open = rig.service.cards.iter().filter(|c| c.session != "global" || folder).map(|c| c.id.clone());
    prop_assert_eq!(shown, open.collect::<BTreeSet<String>>());
    prop_assert!(rig.watch.answered.is_empty() || rig.service.power != Power::On, "an answer nobody heard back of");
    Ok(())
}

/// Neither before the chat closes nor `after` does ccm answer or stop anything in a turn another client is in.
pub fn left_to_the_terminal(ops: &[Op], after: &[Op]) {
    let mut rig = Rig::opened(spec(true));
    rig.run(ops);
    rig.check();
    rig.close();
    rig.run(after);
    rig.check();
}

/// Nothing of ours goes out beside another program's turn, and no turn opens for it.
pub fn left_alone(ops: &[Op]) {
    let mut rig = Rig::opened(spec(true));
    rig.run(ops);
    rig.flow(4);
    rig.service.private_end(false);
    rig.settle();
    rig.check();
}

/// After a clean close no prompt, turn, job or rule of ours is left. `after`: what else happens as the chat closes.
pub fn nothing_left(ops: &[Op], auto: bool, after: &[Op]) -> Result<(), TestCaseError> {
    let mut rig = Rig::opened(spec(auto));
    rig.run(ops);
    rig.quiet();
    rig.op(Op::Close);
    rig.run(after);
    // The host waits so long for a clean close.
    for _ in 0..8 {
        rig.quiet();
        if rig.wire.closed_clean() {
            break;
        }
        let root = rig.root();
        if rig.service.power == Power::On {
            rig.service.step(&root, Step::End);
        }
    }
    rig.check();
    if !rig.wire.closed_clean() {
        // Only somebody else's part in it keeps ccm from saying it left clean.
        return Ok(());
    }
    let root = rig.root();
    prop_assert_eq!(rig.waiting(), Vec::<String>::new());
    if let Some(open) = rig.service.open_turn(&root) {
        let stopped = rig.service.session(&root).running.as_ref().is_none_or(|r| r.interrupted);
        prop_assert!(stopped || rig.service.is_shared(open), "{:?} runs on", rig.service.truth[open]);
    }
    prop_assert_eq!(rig.service.session(&root).permissions.clone(), Vec::<serde_json::Value>::new());
    let ours: Vec<_> = rig.service.jobs.iter().filter(|j| rig.watch.jobs_of_ours(&rig.service, &j.id)).collect();
    prop_assert!(ours.is_empty(), "{:?}", ours);
    Ok(())
}

fn cases() -> ProptestConfig {
    ProptestConfig { max_shrink_iters: 20_000, ..ProptestConfig::default() }
}

proptest! {
    #![proptest_config(cases())]

    #[test]
    fn each_prompt_is_answered_or_returned_once(ops in life(send()), auto in any::<bool>()) {
        prompts_end_once(&ops, auto)?;
    }

    #[test]
    fn every_turn_ends_once(ops in life(send()), auto in any::<bool>()) {
        turns_end_once(&ops, auto)?;
    }

    #[test]
    fn nothing_of_ours_waits_in_an_idle_session(ops in life(send()), auto in any::<bool>()) {
        nothing_waits(&ops, auto)?;
    }

    #[test]
    fn open_cards_are_the_services(ops in life(send()), auto in any::<bool>()) {
        cards_agree(&ops, auto)?;
    }

    #[test]
    fn a_terminals_turn_is_never_ours(
        ops in proptest::collection::vec(prop_oneof![8 => talk(), 2 => signed(), 3 => foreign(), 7 => work(), 1 => fault()], 1..90),
        after in proptest::collection::vec(prop_oneof![8 => talk(), 2 => foreign(), 4 => work()], 0..30),
    ) {
        left_to_the_terminal(&ops, &after);
    }

    #[test]
    fn another_programs_turn_is_left_alone(
        ops in proptest::collection::vec(prop_oneof![8 => talk(), 4 => user(signed()), 1 => foreign(), 4 => work(), 1 => fault(), 4 => private()], 1..90),
    ) {
        left_alone(&ops);
    }
}

/// A run in step, with what happens in the middle unheard, beside the same run heard throughout.
#[derive(Clone, Debug)]
struct Drop {
    before: Vec<Op>,
    unheard: Vec<Op>,
    after: Vec<Op>,
}

fn in_step(rig: &mut Rig, ops: &[Op]) {
    for op in ops {
        rig.op(*op);
        rig.quiet();
    }
}

fn a_drop() -> impl Strategy<Value = Drop> {
    // Nothing waits in the host, which would send it at a turn's end that it hears of later.
    let first = prop_oneof![Just(Text::Plain), Just(Text::Compact), Just(Text::Command)].prop_map(|text| Op::Send(text, SendMode::Steer));
    let before = proptest::collection::vec(prop_oneof![2 => first, 1 => foreign(), 8 => work()], 0..25);
    let after = proptest::collection::vec(prop_oneof![2 => send(), 1 => foreign(), 8 => work()], 0..25);
    // Only what needs nothing of ccm: what it would have done at once must wait for the stream.
    let alone = prop_oneof![2 => Just(Op::Foreign), 1 => Just(Op::ForeignStop), 1 => Just(Op::ForeignAnswer(true)), 1 => (0..3u8).prop_map(Op::ForeignModel), 9 => work()];
    (before, proptest::collection::vec(alone, 1..20), after).prop_map(|(before, mut unheard, mut after)| {
        // A question no card shows is one that ccm sends back at once.
        unheard.retain(|op| !matches!(op, Op::Step(Step::Question { drawn: false }) | Op::Child(Step::Question { drawn: false })));
        // One that makes no prompt is waited for by the clock, which the two runs share only while both hear.
        after.retain(|op| !matches!(op, Op::Send(Text::Quiet | Text::Subagent, _)));
        let commands = has_command(&after);
        without_mix_up(&mut after, commands);
        Drop { before, unheard, after }
    })
}

impl Drop {
    /// The chat after the drop, and the turns that began and ended in it, by their place in `truth`.
    fn run(&self, heard: bool) -> (Rig, Vec<usize>) {
        let mut rig = Rig::opened(spec(false));
        in_step(&mut rig, &self.before);
        if !heard {
            rig.drop_stream();
        }
        let first = rig.service.truth.len();
        for op in &self.unheard {
            // A stop that leaves a prompt of ours waiting makes ccm take it back, which it cannot do unheard.
            let root = &rig.service.sessions[&rig.root()];
            let stops = root.running.as_ref().is_some_and(|r| r.interrupted) || matches!(op, Op::ForeignStop | Op::ForeignAnswer(false));
            if stops && !root.inbox.is_empty() {
                continue;
            }
            rig.op(*op);
            if heard {
                rig.quiet();
            }
        }
        let inside = (first..rig.service.truth.len()).filter(|t| rig.service.truth[*t].outcome.is_some()).collect();
        // An ended job is shown until the turn it wakes has begun.
        rig.wake();
        rig.quiet();
        // A stop can keep that turn from beginning, and then only the clock ends the wait for it.
        if rig.service.is_idle(&rig.root()) {
            rig.flow_for(timing::OPENCODE_LOOK.as_millis() as i64);
        }
        (rig, inside)
    }
}

proptest! {
    #![proptest_config(cases())]

    #[test]
    fn a_drop_changes_nothing(drop in a_drop()) {
        let ((mut heard, _), (mut dropped, unheard)) = (drop.run(true), drop.run(false));
        prop_assert_eq!(dropped.seen(), heard.seen());
        let mut told = Vec::new();
        for rig in [&mut heard, &mut dropped] {
            in_step(rig, &drop.after);
            rig.wind_up();
            rig.check();
            told.push((rig.fates(), rig.turns(), rig.blocks()));
        }
        let [(fates, turns, texts), (their_fates, their_turns, their_texts)] = &told[..] else { unreachable!() };
        prop_assert_eq!(their_fates, fates);
        // A terminal's turn that began and ended unheard is left to the transcript.
        let root = heard.root();
        let inside = |n: usize| {
            let turn = heard.service.truth.iter().enumerate().filter(|(_, t)| t.session == root).nth(n);
            turn.is_some_and(|(at, _)| unheard.contains(&at))
        };
        let expected: Vec<_> = turns.iter().enumerate().filter(|(n, (prompts, ..))| !inside(*n) || !prompts.is_empty()).map(|(_, t)| t.clone()).collect();
        prop_assert_eq!(their_turns, &expected);
        for (block, text) in their_texts {
            prop_assert_eq!(Some(text), texts.get(block), "{:?}", block);
        }
    }

    #[test]
    fn a_restart_is_not_a_stop(
        before in proptest::collection::vec(prop_oneof![6 => talk(), 2 => waiting(), 8 => work()], 0..40),
        after in proptest::collection::vec(prop_oneof![6 => talk(), 6 => work()], 0..30),
        stopped in any::<bool>(),
        again in any::<bool>(),
    ) {
        let mut rig = Rig::opened(spec(true));
        rig.send("go", SendMode::Steer);
        rig.quiet();
        rig.op(Op::Step(Step::Text));
        rig.run(&before);
        for _ in 0..=usize::from(again) {
            if stopped { rig.stop_service() } else { rig.crash() }
            rig.op(Op::Connect);
            rig.service.start();
            rig.run(&after);
        }
        rig.wind_up();
        rig.check();
        // Told as many ends as there were, and each prompt answered: no resumed turn counts as another.
        let root = rig.root();
        let turns = rig.turns().iter().filter(|(prompts, ..)| !prompts.is_empty()).count();
        let ours = rig.service.turns_of(&root).filter(|t| t.items.iter().any(|i| matches!(i, From::Ours(_)))).count();
        prop_assert!(turns >= ours, "{} turns told of {}", turns, ours);
        for (prompt, fates) in rig.fates() {
            prop_assert_eq!(fates, vec![PromptStage::Completed], "{}", prompt);
        }
        for (run, first) in &rig.watch.ups {
            prop_assert_ne!(first, &Some(false), "run {} of the service was not given the environment first", run);
        }
        prop_assert_eq!(rig.service.sessions[&root].environment, Some(rig.service.run));
    }

    #[test]
    fn a_stop_survives_a_restart(
        work in proptest::collection::vec(step(), 0..6),
        talk in proptest::collection::vec(talk(), 0..12),
        stopped in any::<bool>(),
        steer in any::<bool>(),
        next in any::<bool>(),
    ) {
        let mut rig = Rig::opened(spec(true));
        let first = rig.send("go", SendMode::Steer);
        rig.quiet();
        for step in work {
            rig.op(Op::Step(step));
            rig.quiet();
        }
        let root = rig.root();
        let ran = rig.service.open_turn(&root).is_some();
        if steer {
            rig.send("and this", SendMode::Steer);
        }
        rig.stop();
        rig.run(&talk);
        let cut = rig.service.open_turn(&root).filter(|_| ran);
        if stopped { rig.stop_service() } else { rig.crash() }
        rig.quiet();
        let second = next.then(|| rig.send("then this", SendMode::Queue));
        rig.quiet();
        rig.service.start();
        rig.quiet();
        // The service works no faster than ccm hears of it, as a step takes a model call.
        while cut.is_some_and(|c| rig.service.truth[c].outcome.is_none()) {
            prop_assert!(rig.service.truth[cut.unwrap()].steps <= 1, "a stopped turn went on: {:?}", rig.service.truth);
            for step in [Step::Text, Step::End] {
                rig.service.step(&root, step);
                rig.quiet();
            }
        }
        rig.wind_up();
        rig.check();
        if let Some(cut) = cut {
            prop_assert_eq!(rig.service.truth[cut].outcome, Some("interrupted"));
            prop_assert_eq!(&rig.fates()[&first.0], &vec![PromptStage::Completed]);
        }
        for (prompt, fates) in rig.fates() {
            let ran = rig.service.ran(&prompt);
            prop_assert_eq!(fates.len(), 1, "{}", prompt);
            prop_assert!(fates[0] == PromptStage::Completed || ran.is_none_or(|t| t.outcome == Some("interrupted")), "{} ran on: {:?}", prompt, ran);
        }
        if let Some(second) = second {
            prop_assert_eq!(&rig.fates()[&second.0], &vec![PromptStage::Completed], "what was sent after the Stop runs");
            prop_assert_eq!(rig.service.ran(&second.0).and_then(|t| t.outcome), Some("succeeded"));
        }
    }

    #[test]
    fn a_lost_answer_changes_nothing(
        ops in proptest::collection::vec(prop_oneof![
            4 => unhurried(), 2 => work(), 1 => (0..3u8).prop_map(Op::Model), 1 => (0..3u8).prop_map(Op::Effort), 1 => (0..2u8).prop_map(Op::Agent), 1 => reply(),
        ], 1..14),
        nth in 0..60usize,
        seen in any::<bool>(),
        drop in any::<bool>(),
    ) {
        let run = |lose: Option<usize>| {
            let mut rig = Rig::opened(spec(false));
            let mut lost = None;
            let from = rig.served;
            for op in &ops {
                rig.op(*op);
                while rig.flow_until(|r| lose.is_some_and(|n| r.served - from == n) && lost.is_none()) {
                    lost = rig.lose_next(seen);
                    if drop {
                        rig.drop_stream();
                    }
                }
                // Time enough to say it again, which the run without a loss takes too.
                rig.op(Op::Pass);
            }
            rig.wind_up();
            rig.check();
            (rig, lost)
        };
        let ((once, _), (again, lost)) = (run(None), run(Some(nth)));
        let command = lost.as_ref().is_some_and(|c| c.path.ends_with("/command"));
        for rig in [&once, &again] {
            let sent = rig.sent_commands();
            let said = rig.said.iter().filter(|s| matches!(s, Say::Call(c) if c.path.ends_with("/command"))).count();
            prop_assert!(said <= sent, "{} commands of {} sent", said, sent);
        }
        if !command {
            prop_assert_eq!(again.left_behind(), once.left_behind(), "{:?} was lost", lost);
            prop_assert_eq!(again.fates(), once.fates());
        }
    }

    #[test]
    fn a_childs_card_outlives_its_parents_turn(
        ops in proptest::collection::vec(prop_oneof![6 => talk(), 2 => send(), 5 => step().prop_map(Op::Step), 1 => Just(Op::Drop), 1 => Just(Op::Stop)], 0..40),
        allow in any::<bool>(),
    ) {
        let mut rig = Rig::opened(spec(false));
        rig.send("count them", SendMode::Steer);
        rig.quiet();
        for op in [Op::Step(Step::Text), Op::Step(Step::Call), Op::Step(Step::Subagent), Op::Child(Step::Call), Op::Child(Step::Call), Op::Child(Step::Ask { save: true })] {
            rig.op(op);
        }
        rig.quiet();
        let (child, _) = rig.service.starters[0].clone();
        let id = rig.service.cards[0].id.clone();
        prop_assert_eq!(rig.cards.get(&id).map(|c| (c.detached, c.agent.clone())), Some((true, Some(child.clone()))));
        rig.run(&ops);
        rig.settle();
        prop_assert!(rig.cards.contains_key(&id), "the card went with its parent's turn");
        prop_assert!(rig.service.is_idle(&rig.root()) || !rig.service.cards.is_empty());
        rig.answer(&id, RequestAnswer::Permit { option: if allow { "once" } else { "reject" }.into(), reason: None });
        rig.settle();
        rig.check();
        let path = format!("/api/session/{child}/permission/{id}/reply");
        let decision = json!(if allow { "once" } else { "reject" });
        prop_assert!(rig.service.done.iter().any(|d| d.path == path && d.body["decision"] == decision));
        prop_assert!(!rig.cards.contains_key(&id));
    }

    #[test]
    fn close_leaves_nothing_of_ours(
        mut ops in life(prop_oneof![5 => signed(), 1 => mode().prop_map(|mode| Op::Send(Text::Subagent, mode))]),
        auto in any::<bool>(),
        mut after in proptest::collection::vec(prop_oneof![8 => talk(), 1 => foreign(), 3 => work()], 0..20),
    ) {
        let commands = has_command(&ops);
        without_mix_up(&mut ops, commands);
        without_mix_up(&mut after, commands);
        if commands {
            // Whose a subagent was that came and went unheard, its result does not say.
            ops.retain(|op| !matches!(op, Op::Drop | Op::Crash | Op::StopService));
        }
        nothing_left(&ops, auto, &after)?;
    }

    #[test]
    fn only_listed_settings_are_sent(
        ops in proptest::collection::vec(prop_oneof![
            4 => talk(), 2 => (0..5u8).prop_map(Op::Model), 2 => (0..6u8).prop_map(Op::Effort), 2 => (0..4u8).prop_map(Op::Agent), 1 => (0..3u8).prop_map(Op::ForeignModel), 1 => fault(),
        ], 0..50),
        model in proptest::option::of(0..5usize),
        effort in proptest::option::of(0..5usize),
        agent in proptest::option::of(0..4usize),
        resume in any::<bool>(),
    ) {
        let mut spec = spec(true);
        spec.model = model.map(|n| MODELS[n].to_owned());
        spec.effort = effort.map(|n| EFFORTS[n].to_owned());
        spec.mode = agent.map(|n| MODES[n].to_owned());
        let known = super::model::MODELS;
        // Neither the new session nor the resumed one runs on another model than the default.
        let on = spec.model.clone().unwrap_or_else(|| "stub/m".to_owned());
        let levels = known.iter().find(|(id, _)| on == format!("stub/{id}")).map(|(_, efforts)| *efforts);
        let level = spec.effort.clone().filter(|e| e != "default");
        let takes = (spec.model.is_none() && level.is_none())
            || levels.is_some_and(|levels| level.is_none_or(|e| levels.contains(&e.as_str())));
        let takes = takes && spec.mode.as_deref().is_none_or(|mode| super::model::AGENTS.contains(&mode));
        let mut rig = if resume { Rig::resumed(spec) } else { Rig::new(spec) };
        rig.quiet();
        prop_assert_eq!(rig.is_live(), takes, "{:?}", rig.events);
        if !takes {
            prop_assert!(!rig.said.iter().any(|s| matches!(s, Say::Call(c) if c.method != Method::Get)), "{:?}", rig.said);
            return Ok(());
        }
        rig.run(&ops);
        rig.settle();
        for call in rig.said.iter().filter_map(|s| if let Say::Call(c) = s { c.body.as_ref().filter(|_| c.method == Method::Post) } else { None }) {
            if let Some(model) = call.get("model") {
                let listed = known.iter().find(|(id, _)| model["id"] == *id && model["providerID"] == "stub");
                let (_, efforts) = listed.ok_or_else(|| TestCaseError::fail(format!("{model} is not listed")))?;
                prop_assert!(model["variant"].is_null() || efforts.iter().any(|e| model["variant"] == *e), "{}", model);
            }
            if let Some(agent) = call.get("agent") {
                prop_assert!(super::model::AGENTS.iter().any(|a| agent == a), "{}", agent);
            }
        }
        prop_assert!(rig.is_live(), "{:?}", rig.events);
    }
}
