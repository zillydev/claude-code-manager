use std::fs;
use std::path::Path;

use super::proc_stat_field;

fn memory_bytes(contents: &str, field: &str) -> Option<u64> {
    let mut fields = contents.lines().find_map(|line| line.strip_prefix(field))?.split_ascii_whitespace();
    let kb = fields.next()?.parse::<u64>().ok()?;
    if fields.next()? != "kB" || fields.next().is_some() {
        return None;
    }
    kb.checked_mul(1024)
}

pub(super) fn footprint(dir: &Path) -> Option<u64> {
    let read = |file: &str, field: &str| {
        let contents = fs::read(dir.join(file)).ok()?;
        memory_bytes(&String::from_utf8_lossy(&contents), field)
    };
    read("smaps_rollup", "Pss:").or_else(|| read("status", "VmRSS:"))
}

pub(super) fn group_footprint(root: &Path, pgid: i32) -> Option<u64> {
    // A member can disappear between any two reads. Keep the other samples, even if the leader has exited.
    fs::read_dir(root)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
            let dir = entry.path();
            if pid == 0 || proc_stat_field::<i32>(&dir, 5)? != pgid {
                return None;
            }
            footprint(&dir)
        })
        .reduce(u64::saturating_add)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::stat_field;

    #[test]
    fn stat_counts_from_the_end_of_the_command() {
        let stat = b"123 (sh ) \xff (a b)\n) S 42 71 90 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 9876 0";
        assert_eq!(stat_field(stat, 4), Some("42"));
        assert_eq!(stat_field(stat, 5), Some("71"), "pgrp is neither ppid nor session id");
        assert_eq!(stat_field(stat, 22), Some("9876"));
        assert_eq!(stat_field(b"123 (gone) Z 1", 5), None);
        assert_eq!(stat_field(b"123 (gone", 5), None);
    }

    #[test]
    fn only_the_exact_kibibyte_field_counts() {
        let rollup = "Rss: 90 kB\nPss_Anon: 5 kB\nSwapPss: 1 kB\nPss:    17 kB\n";
        assert_eq!(memory_bytes(rollup, "Pss:"), Some(17 * 1024));
        assert_eq!(memory_bytes("VmRSS:\t0 kB\n", "VmRSS:"), Some(0));
        for bad in ["Pss_Anon: 1 kB", "Pss:", "Pss: x kB", "Pss: -2 kB", "Pss: 4", "Pss: 4 B", "Pss: 18014398509481984 kB"] {
            assert_eq!(memory_bytes(bad, "Pss:"), None, "{bad}");
        }
    }

    #[test]
    fn prefer_pss_and_fall_back_per_process() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        assert_eq!(footprint(dir), None);
        fs::write(dir.join("status"), b"Name:\tbad\xff\nVmRSS:\t55 kB\n").unwrap();
        assert_eq!(footprint(dir), Some(55 * 1024));
        fs::write(dir.join("smaps_rollup"), "Pss: ? kB").unwrap();
        assert_eq!(footprint(dir), Some(55 * 1024));
        fs::write(dir.join("smaps_rollup"), "Pss: 0 kB").unwrap();
        assert_eq!(footprint(dir), Some(0), "zero PSS is a measurement");
    }

    #[test]
    fn group_sums_only_readable_members_even_without_its_leader() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let member = |pid: &str, group: &str| {
            let dir = root.join(pid);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("stat"), format!("{pid} (test) S 7 {group} 7")).unwrap();
            dir
        };
        fs::create_dir(root.join("7")).unwrap();
        member("8", "7");
        for (pid, group) in [("self", "7"), ("9", "71"), ("10", "bad")] {
            fs::write(member(pid, group).join("status"), "VmRSS: 100 kB").unwrap();
        }
        assert_eq!(group_footprint(root, 7), None, "missing samples must leave the RSS column empty");
        let first = member("11", "7");
        fs::write(first.join("smaps_rollup"), "Pss: 12 kB").unwrap();
        fs::write(first.join("status"), "VmRSS: 99 kB").unwrap();
        fs::write(member("12", "7").join("status"), "VmRSS: 20 kB").unwrap();
        assert_eq!(group_footprint(root, 7), Some(32 * 1024));
        assert_eq!(group_footprint(root, 71), Some(100 * 1024));
        assert_eq!(group_footprint(root, 99), None);
    }
}
