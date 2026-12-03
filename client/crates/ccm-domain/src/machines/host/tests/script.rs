//! A scripted Claude: randomized conversations (prompts sent idle or behind, merges at a turn's start, multi-block
//! messages, mid-turn takes, withdrawals, interrupts, exits) streamed into a `LiveTurn` while the session file it
//! writes is revealed to the view a random prefix at a time. `check` holds the reconciliation invariants after every
//! step.

mod sim;

use proptest::prelude::*;

pub(super) use sim::{Line, render};
use sim::{Op, Sim};

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => Just(Op::Send),
        1 => any::<usize>().prop_map(Op::Withdraw),
        2 => Just(Op::StartTurn),
        3 => prop::sample::select(vec![0u8, 1, 2]).prop_map(Op::BlockStart),
        6 => Just(Op::Delta),
        2 => Just(Op::Line),
        3 => Just(Op::Stop),
        1 => Just(Op::NewMessage),
        1 => Just(Op::TakeMidTurn),
        1 => Just(Op::Interrupt),
        2 => Just(Op::EndTurn),
        1 => Just(Op::Exit),
        4 => (1usize..4).prop_map(Op::Settle),
        1 => Just(Op::HandOver),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn the_live_turn_joins_the_file_one_to_one_without_jumps(ops in prop::collection::vec(op(), 0..80)) {
        let mut sim = Sim::default();
        let mut keys = sim.check();
        for op in ops {
            sim.step(op);
            keys = sim.check_against(&keys);
        }
        sim.finish();
        sim.check_against(&keys);
        let turns = render(&sim.file);
        prop_assert_eq!(sim.live.view(&turns).len(), turns.len(), "after the full settle nothing draws live");
    }
}
