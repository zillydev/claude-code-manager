//! The times in a recording as those of its playing: ccm holds what the service says against its own clock, and against
//! when the programs of today started.

use std::ops::Range;
use std::time::UNIX_EPOCH;

use serde_json::Value;

/// The numbers of a recording that are times, in epoch milliseconds: the years 2017 to 2065.
pub(super) const TIMES: Range<i64> = 1_500_000_000_000..3_000_000_000_000;

#[derive(Debug, Clone, Default)]
pub(super) struct Times {
    /// By how much each time from a recorded one on is moved. It only grows, so that no two change places.
    moved: Vec<(i64, i64)>,
    /// The newest recorded time told.
    newest: i64,
}

impl Times {
    /// Those of a recording made at `began` and played from `now` on.
    pub fn new(began: i64, now: i64) -> Times {
        Times { moved: vec![(i64::MIN, now - began)], newest: began }
    }

    /// `values` are about to be told at `now`: where the playing is late, what is new in them was not over before.
    pub fn tell<'a>(&mut self, values: impl Iterator<Item = &'a Value>, now: i64) {
        let mut told = Vec::new();
        values.for_each(|value| find(value, &mut told));
        told.retain(|time| *time > self.newest);
        let (Some(first), Some(last)) = (told.iter().min(), told.iter().max()) else { return };
        if self.live(*first) < now {
            self.moved.push((*first, now - first));
        }
        self.newest = *last;
    }

    /// `number` as ccm is to hear it.
    pub fn live(&self, number: i64) -> i64 {
        let by = self.moved.iter().rev().find(|(from, _)| *from <= number).map_or(0, |(_, by)| *by);
        if TIMES.contains(&number) { number + by } else { number }
    }
}

fn find(value: &Value, times: &mut Vec<i64>) {
    match value {
        Value::Number(number) => times.extend(number.as_i64().filter(|number| TIMES.contains(number))),
        Value::Array(items) => items.iter().for_each(|item| find(item, times)),
        Value::Object(fields) => fields.values().for_each(|field| find(field, times)),
        _ => {}
    }
}

pub(super) fn now_ms() -> i64 {
    UNIX_EPOCH.elapsed().map_or(0, |now| i64::try_from(now.as_millis()).unwrap_or(i64::MAX))
}
