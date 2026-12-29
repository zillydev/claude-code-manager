//! Runs that once went wrong, each shrunk to what it takes: the properties draw the like of them only now and then.

use ccm_domain::backend::chat::PromptStage::Completed;
use ccm_domain::backend::chat::SendMode::{Interrupt, Queue, Steer};

use super::model::Step::{Ask, Background, Call, End, Subagent, Text};
use super::ops::Op::{self, *};
use super::ops::Reply::Allow;
use super::ops::Text::{Command, Compact, Plain, Quiet as Silent, Subagent as Subtask};
use super::props::{cards_agree, left_alone, left_to_the_terminal, nothing_left, nothing_waits, prompts_end_once, turns_end_once};
use super::rig::{Rig, spec};

fn holds(name: &str, auto: bool, ops: &[Op]) {
    let checks = [prompts_end_once(ops, auto), turns_end_once(ops, auto), nothing_waits(ops, auto), cards_agree(ops, auto)];
    for check in checks {
        check.unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

#[test]
fn an_editors_turn_that_ends_during_a_resync_is_not_the_one_the_service_starts() {
    holds("starts", true, &[Drop, PrivateStart, Quiet, Foreign, PrivateEnd(false), Wait(1), Step(Text), Quiet, Drop]);
    let tick = [Drop, Step(Text), PrivateStart, Quiet, Foreign, PrivateEnd(false), Tick, Serve, Reply, Host, Stop];
    holds("is listed as running a second later", true, &tick);
    holds("in the same millisecond", true, &[PrivateStart, Drop, Quiet, PrivateEnd(false), Foreign, Step(Text), Quiet, Drop]);
}

#[test]
fn a_prompt_behind_a_turn_nobody_runs_comes_back() {
    holds("killed", true, &[Send(Plain, Steer), Serve, Quiet, ForeignStop, PrivateStart, PrivateEnd(true)]);
}

#[test]
fn a_read_whose_prompt_was_stopped_is_not_made_again_for_nobody() {
    let mut rig = Rig::opened(spec(true));
    rig.run(&[Send(Plain, Steer), Lose(false), Stop, Host, Foreign, Step(Text), Listen(2), Step(End), Tick, PrivateStart]);
    rig.run(&[Serve, Reply, Send(Plain, Steer)]);
    rig.settle();
    rig.check();
}

#[test]
fn a_stop_during_a_resync_leaves_the_resync_its_question() {
    holds("send now", false, &[ForeignCompact, Serve, Step(Text), Crash, Send(Plain, Steer), Send(Plain, Queue), Quiet, SendNow]);
}

#[test]
fn a_command_without_a_word_ends_whatever_comes_between() {
    holds("a drop", false, &[Send(Silent, Steer), Quiet, Drop]);
    holds(
        "a loss under a Stop",
        false,
        &[Send(Plain, Steer), Serve, Foreign, Quiet, Step(Text), Quiet, Send(Command, Steer), Lose(false), Stop, Serve],
    );
    holds(
        "somebody else's prompt",
        false,
        &[Send(Silent, Steer), Quiet, Send(Plain, Interrupt), Serve, Foreign, Step(Text), Step(Call), Step(Ask { save: false })],
    );
}

#[test]
fn an_answer_the_service_died_over_is_told_of_once() {
    let asked = [Send(Plain, Steer), Quiet, Step(Text), Step(Call), Step(Ask { save: false }), Quiet];
    holds("under way", false, &[&asked[..], &[Answer(Allow), Crash]].concat());
    holds("not sent yet", false, &[&asked[..], &[Drop, Answer(Allow), ForeignAnswer(false)]].concat());
    holds("never to be sent", false, &[&asked[..], &[Drop, Answer(Allow), StopService]].concat());
}

#[test]
fn a_request_heard_of_after_its_turn_was_read_to_have_ended_is_no_card() {
    let ops = [
        ForeignCompact,
        Send(Plain, Steer),
        Serve,
        Step(Text),
        Reply,
        Step(Call),
        Step(Ask { save: false }),
        Stop,
        ForeignStop,
        Step(Text),
    ];
    holds("late", false, &ops);
    let read = [Foreign, Step(Text), Serve, Drop, Connect, Step(Call), Step(Ask { save: false }), Connect, Lose(false), ForeignStop];
    holds("read before the turn's end was", false, &read);
    let next = [Drop, Connect, Connect, Foreign, Serve, Reply, Step(Text), Serve, Step(End), Foreign, Step(Text), Step(Call)];
    holds("of the turn after the one that was read", false, &[&next[..], &[Step(Ask { save: false })]].concat());
}

#[test]
fn a_turn_stopped_while_the_service_was_down_never_shows_again() {
    let down = [ForeignCompact, Step(Text), Quiet, StopService, Send(Plain, Interrupt), Quiet];
    holds("another window stops it too", true, &[&down[..], &[Foreign, Step(Text), Step(End), Tick, ForeignStop, Serve, Quiet]].concat());
    let after = [PrivateStart, Serve, PrivateEnd(false), Send(Plain, Steer), Quiet, Step(Text), Quiet, StopService, Send(Plain, Interrupt)];
    holds("an editor's turn before it", true, &after);
    let early = [Foreign, Send(Plain, Steer), Step(Text), Listen(2), Step(Text), Stop, Send(Plain, Steer), StopService, Quiet, Tick];
    let killed = [Foreign, Listen(1), Step(Text), Listen(1), StopService, Send(Plain, Steer), Stop, Send(Plain, Steer), Quiet, Step(Text)];
    let resumed = [Quiet, Crash, Quiet, Drop, Step(Text), Step(Call), Step(Ask { save: false })];
    holds("killed after it was interrupted", false, &[&killed[..], &resumed].concat());
    holds("a prompt sent beside the Stop", false, &[&early[..], &[Serve, Reply, Serve, Step(End)]].concat());
}

#[test]
fn what_was_sent_before_a_stop_and_lost_is_in_neither_place_twice() {
    holds(
        "the post",
        false,
        &[
            Send(Plain, Steer),
            Quiet,
            Send(Plain, Steer),
            Step(Text),
            Lose(true),
            Tick,
            Serve,
            Stop,
            Serve,
            Quiet,
            Send(Plain, Steer),
            Serve,
        ],
    );
    let read =
        [Foreign, Step(Text), Listen(2), Send(Plain, Steer), Lose(true), Drop, Send(Plain, Interrupt), Connect, Connect, Lose(false)];
    holds("the inbox", false, &read);
}

#[test]
fn a_lost_post_is_left_alone_until_the_inbox_was_read() {
    let stopped = [ForeignCompact, Step(Text), Quiet, Send(Plain, Steer), Lose(true), Crash, Connect, Stop];
    let read = [Connect, Lose(false), Tick, Send(Plain, Steer)];
    holds("stopped meanwhile", false, &[&stopped[..], &read].concat());
    let mut rig = Rig::opened(spec(false));
    rig.run(&[Send(Command, Steer), Serve, Reply, Lose(true), Crash, Connect, Connect, Lose(false), Tick]);
    rig.wind_up();
    rig.check();
    assert_eq!(rig.fates()["p1"], [Completed], "a command, which the service has: {:?}", rig.service.truth);
}

#[test]
fn a_prompt_a_turn_takes_between_two_reads_of_a_look_is_not_lost() {
    holds("from the inbox to the messages", false, &[Send(Plain, Steer), Quiet, ForeignStop, Tick, Serve, Foreign, Step(Text)]);
}

#[test]
fn what_was_read_of_a_turn_that_ended_since_is_not_the_next_ones() {
    let read = [Send(Plain, Steer), Quiet, Tick, Serve, Serve, Reply, Serve, Listen(2), ForeignStop, Foreign];
    left_to_the_terminal(&read, &[Step(Text), Step(Text), Listen(3), Quiet]);
}

#[test]
fn a_steer_waits_to_know_whose_a_newer_turn_is_than_the_one_it_was_for() {
    let resync = [Send(Plain, Steer), Quiet, Drop, Connect, Step(Text), Connect, Serve, Send(Plain, Steer), Reply, Serve];
    left_alone(&[&resync[..], &[Step(End), PrivateStart]].concat());
    let resumed = [Send(Plain, Steer), Quiet, Step(Text), Crash, Quiet, Send(Plain, Steer), Step(Text), Crash];
    holds("lost with the service again", false, &resumed);
}

#[test]
fn a_prompt_its_turn_did_not_get_to_is_not_put_down_to_another_window() {
    holds("heard", false, &[Doom, Send(Plain, Steer), Quiet, Tick]);
    holds("posted again meanwhile", false, &[Doom, Send(Plain, Steer), Serve, Reply, Lose(true), Tick, Drop]);
}

#[test]
fn a_subagent_a_command_started_is_ours_however_late_it_is_heard_of() {
    let ends = |name: &str, ops: &[Op], after: &[Op]| nothing_left(ops, false, after).unwrap_or_else(|e| panic!("{name}: {e}"));
    ends("a second later", &[Send(Subtask, Steer), Serve, Reply, Serve, Reply, Tick], &[]);
    let lost = [Send(Subtask, Steer), Serve, Reply, Lose(true), StopService, Serve, Send(Plain, Interrupt)];
    ends("given back with the service stopped", &lost, &[]);
    let two = [Send(Plain, Steer), Quiet, Step(Text), Listen(1), Send(Subtask, Steer), Lose(true), Tick];
    ends("and another after it", &[&two[..], &[Send(Subtask, Steer), Serve, Reply, Tick]].concat(), &[Quiet, Child(Text)]);
    let woken = [Send(Subtask, Steer), Serve, Doom, Reply, Serve, Serve, Child(Text), Step(Text), Step(Call), Reply, Tick];
    ends("and what its result set going", &[&woken[..], &[Step(Background), Connect]].concat(), &[]);
    let read = [Send(Subtask, Steer), Quiet, StopTask, Quiet, Step(Text), Step(Call), Step(Background), Send(Plain, Interrupt)];
    ends("or read to have set going", &[&read[..], &[Serve, Step(Text)]].concat(), &[Tick]);
}

#[test]
fn two_compactions_are_one_to_the_service_and_two_prompts_here() {
    holds("both run", false, &[Send(Compact, Steer), Send(Compact, Steer), Quiet, Step(Text)]);
    holds("a terminal's", false, &[ForeignCompact, Quiet, Send(Compact, Steer), Quiet, ForeignStop]);
    holds("stopped before it is known", true, &[ForeignCompact, Step(Text), Quiet, ForeignCompact, Send(Compact, Steer), Stop]);
    let posted = [Send(Compact, Steer), Foreign, Step(Text), Step(Text), ForeignStop, Listen(2), Tick, Step(Text), Serve, Reply, Serve];
    nothing_left(&[&posted[..], &[Lose(false), Tick]].concat(), false, &[]).unwrap_or_else(|e| panic!("posted again: {e}"));
    holds("handed back", false, &[Send(Compact, Steer), Quiet, StopService, Stop, Quiet, Send(Plain, Steer), Serve, Connect, Step(Text)]);
}

#[test]
fn a_job_of_a_turn_that_ran_unheard_is_ours_to_end() {
    let ops = [
        Send(Plain, Steer),
        Quiet,
        StopService,
        Quiet,
        Send(Plain, Interrupt),
        Host,
        Serve,
        Connect,
        Step(Text),
        Step(Call),
        Step(Background),
        ForeignStop,
    ];
    nothing_left(&[&ops[..], &[Step(Text)]].concat(), false, &[]).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_turn_that_went_on_and_ended_while_it_was_asked_whose_it_is_is_still_ours() {
    let stopped = [Send(Plain, Steer), Quiet, Tick, Send(Plain, Interrupt), StopService, Quiet];
    let resumed = [Step(Text), Step(Call), Step(Background), Step(End), Step(End)];
    nothing_left(&[&stopped[..], &resumed].concat(), false, &[Tick]).unwrap_or_else(|e| panic!("{e}"));
    let sent = [Send(Plain, Steer), Serve, Reply, Serve, Send(Plain, Interrupt), Serve, Step(Text), Serve, StopService, Quiet, Serve];
    let unheard = [Tick, Step(Call), Step(Subagent), ForeignStop, Step(Text), Connect];
    nothing_left(&[&sent[..], &unheard].concat(), false, &[]).unwrap_or_else(|e| panic!("heard of late: {e}"));
}

#[test]
fn a_result_read_in_the_rows_and_heard_of_later_is_one() {
    let first = [Send(Plain, Steer), Quiet, Step(Text), Step(Call), Step(Background), Step(End), Quiet, Step(Text), EndJob];
    let second = [Step(Call), Step(Background), Listen(2), Step(End), Listen(2), Stop, Serve, Serve, Serve];
    let ops = [&first[..], &second].concat();
    nothing_left(&ops, false, &[]).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_chat_that_closes_waits_for_the_stop_it_still_owes() {
    let ops = [Send(Plain, Steer), Quiet, Step(Text), Listen(1), StopService, Send(Plain, Interrupt), Quiet, Step(Text), Listen(1)];
    nothing_left(&[&ops[..], &[Lose(false)]].concat(), false, &[]).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_result_read_before_its_turn_is_heard_of_is_still_ours() {
    let ops = [
        Send(Plain, Steer),
        Quiet,
        Step(Text),
        Step(Call),
        Step(Background),
        Crash,
        StartService,
        Step(Text),
        Send(Plain, Interrupt),
        Quiet,
    ];
    nothing_left(&[&ops[..], &[Step(Text)]].concat(), false, &[Serve, Tick]).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn whose_a_turn_is_counts_what_came_before_our_prompt_too() {
    holds(
        "read after a drop",
        true,
        &[Foreign, Send(Plain, Steer), Quiet, Step(Text), Step(Call), Drop, Serve, Step(Ask { save: true }), Serve],
    );
    holds(
        "resumed",
        true,
        &[Foreign, Step(Text), Crash, Send(Plain, Steer), Quiet, Step(Text), Quiet, Step(Call), Step(Ask { save: true })],
    );
}
