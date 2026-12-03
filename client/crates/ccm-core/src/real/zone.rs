//! The OS's local time: the UTC offset in effect at a local wall-clock minute, daylight saving included, which global
//! find's `before:`/`after:` dates convert with.

use std::sync::Arc;

use ccm_domain::find::query::LocalDateTime;

/// The UTC offset (minutes, local minus UTC) in effect at a local minute.
pub type OffsetAt = Arc<dyn Fn(LocalDateTime) -> i32 + Send + Sync>;

/// Offsets from the OS's time zone (`localtime_r`), read at each call so a zone change applies to the next find.
pub fn os_offset_at() -> OffsetAt {
    Arc::new(|at| offset_at(at, os_offset))
}

const DAY_SECS: i64 = 86_400;

/// The offset at local minute `at` in the zone whose offset at each epoch second `offset_of` gives, resolved as
/// JavaScript's `new Date(y, m, d, h, mi)` does: a minute that occurs twice takes the earlier instant, and one a
/// spring-forward skips takes the offset from before the change.
pub fn offset_at(at: LocalDateTime, offset_of: impl Fn(i64) -> i32) -> i32 {
    let wall = at.to_epoch_secs(0);
    let before = offset_of(wall - DAY_SECS);
    let holds = |offset: i32| offset_of(wall - i64::from(offset) * 60) == offset;
    [before, offset_of(wall + DAY_SECS)].into_iter().find(|o| holds(*o)).unwrap_or(before)
}

/// The offset in effect at the instant `epoch_secs`, from a zone that answers per local minute: the UTC minute's offset
/// names the local minute, whose own offset is the answer. In the hour an autumn change repeats it reads the earlier.
pub fn offset_at_instant(epoch_secs: i64, offset_at: &dyn Fn(LocalDateTime) -> i32) -> i32 {
    let Some(utc) = LocalDateTime::from_epoch_secs(epoch_secs, 0) else { return 0 };
    let guess = offset_at(utc);
    LocalDateTime::from_epoch_secs(epoch_secs, guess).map_or(guess, offset_at)
}

/// The OS zone's offset at `epoch_secs`; UTC when the OS cannot say.
fn os_offset(epoch_secs: i64) -> i32 {
    local_tm(epoch_secs).and_then(|tm| i32::try_from(tm.tm_gmtoff / 60).ok()).unwrap_or(0)
}

fn local_tm(epoch_secs: i64) -> Option<libc::tm> {
    let t = epoch_secs as libc::time_t;
    // SAFETY: an all-zero `tm` is valid (its one pointer, `tm_zone`, null); `localtime_r` writes only into it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to live locals for the call's length.
    let filled = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
    filled.then_some(tm)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los Angeles in 2026: PST (-08:00) until 2026-03-08 10:00 UTC, PDT (-07:00) until 2026-11-01 09:00 UTC.
    fn los_angeles(epoch_secs: i64) -> i32 {
        if (1_772_964_000..1_793_523_600).contains(&epoch_secs) { -420 } else { -480 }
    }

    fn la(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> i32 {
        let at = LocalDateTime::new(year, month, day, hour, minute).unwrap_or_else(|| panic!("a valid minute"));
        offset_at(at, los_angeles)
    }

    #[test]
    fn each_minute_takes_the_offset_in_effect_on_its_own_date() {
        assert_eq!(la(2026, 1, 10, 0, 0), -480);
        assert_eq!(la(2026, 7, 1, 0, 0), -420, "summer, whatever the offset today");
        assert_eq!(la(2026, 12, 3, 0, 0), -480);
        assert_eq!(la(2026, 3, 8, 1, 59), -480);
        assert_eq!(la(2026, 3, 8, 3, 0), -420);
    }

    #[test]
    fn a_skipped_minute_takes_the_old_offset_and_a_repeated_one_the_earlier_instant() {
        assert_eq!(la(2026, 3, 8, 2, 30), -480, "02:30 never happens: 10:30 UTC, as JavaScript reads it");
        assert_eq!(la(2026, 11, 1, 1, 30), -420, "01:30 happens twice: the first, in PDT");
        assert_eq!(la(2026, 11, 1, 2, 0), -480);
    }

    #[test]
    fn an_instant_takes_the_offset_its_local_minute_has() {
        let at = |secs: i64| offset_at_instant(secs, &|local| offset_at(local, los_angeles));
        assert_eq!(at(1_772_963_999), -480, "a second before the spring change");
        assert_eq!(at(1_772_964_000), -420);
        assert_eq!(at(1_793_523_599), -420, "a second before the autumn change");
        assert_eq!(at(1_793_527_200), -480, "past the hour it repeats");
        assert_eq!(at(1_796_731_200), -480);
    }

    #[test]
    fn the_os_offset_is_what_localtime_shows() {
        // Noon UTC on dates across the year, away from any zone's night-time change.
        for t in [1_767_268_800, 1_775_044_800, 1_782_907_200, 1_790_856_000, 1_796_731_200] {
            let tm = local_tm(t).unwrap_or_else(|| panic!("localtime_r at {t}"));
            let offset = os_offset(t);
            let local = LocalDateTime::from_epoch_secs(t, offset).unwrap_or_else(|| panic!("a minute"));
            let shown = (tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min);
            let want = (local.year, i32::from(local.month), i32::from(local.day), i32::from(local.hour), i32::from(local.minute));
            assert_eq!(shown, want, "at {t}");
            assert_eq!(offset_at(local, os_offset), offset, "{local:?} resolves back");
        }
    }
}
