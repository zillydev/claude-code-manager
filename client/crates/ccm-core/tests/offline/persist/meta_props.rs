//! Randomized meta merges from fixed seeds: windows edit their own stale copies and every save lands exactly what that
//! window changed; windows saving at once from their own threads, never hearing each other, all keep their edits.

use ccm_core::persist::{MetaStore, merged};
use ccm_domain::backend::meta::{MetaDoc, SessionMeta, TagDef};

use super::meta::{alias, load, save};
use super::temp;

const IDS: [&str; 4] = ["a", "b", "c", "pending:p"];
const NAMES: [&str; 3] = ["wip", "bug", "done"];

/// xorshift64*: deterministic, so a failure replays from its seed.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let wide = u128::from(self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)) * n as u128;
        usize::try_from(wide >> 64).unwrap_or(0)
    }

    fn text(&mut self) -> Option<String> {
        let chars = [' ', '\t', 'a', 'b'];
        (self.below(3) > 0).then(|| (0..self.below(4)).map(|_| chars[self.below(chars.len())]).collect())
    }
}

/// One random edit a window makes to its copy, raw: what reaches the store is not trusted to be trimmed or pruned.
fn edited(doc: &MetaDoc, rng: &mut Rng) -> MetaDoc {
    let mut d = doc.clone();
    let id = IDS[rng.below(IDS.len())].to_owned();
    let name = NAMES[rng.below(NAMES.len())];
    match rng.below(9) {
        0 => d.sessions.entry(id).or_default().alias = rng.text(),
        7 => d.sessions.entry(id).or_default().mode = ["inputs", "everything"].get(rng.below(3)).map(|m| (*m).to_owned()),
        8 => d.sessions.entry(id).or_default().archived_at_ms = (rng.below(3) > 0).then(|| rng.below(5) as u64),
        1 => d.sessions.entry(id).or_default().note = rng.text(),
        2 => {
            let mut tags: Vec<String> = Vec::new();
            for _ in 0..rng.below(3) {
                let n = NAMES[rng.below(NAMES.len())];
                if !tags.iter().any(|t| t == n) {
                    tags.push(n.to_owned());
                }
                if !d.tags.iter().any(|t| t.name == n) {
                    d.tags.push(TagDef { name: n.to_owned(), color: "#new".to_owned(), archived: false });
                }
            }
            d.sessions.entry(id).or_default().tags = tags;
        }
        3 => {
            let marks = &mut d.sessions.entry(id).or_default().bookmarks;
            let uuid = format!("u{}", rng.below(3));
            match marks.iter().position(|b| *b == uuid) {
                Some(at) => drop(marks.remove(at)),
                None => marks.push(uuid),
            }
        }
        4 => {
            let color = format!("#{}", rng.below(3));
            match d.tags.iter_mut().find(|t| t.name == name) {
                Some(t) => t.color = color,
                None => d.tags.push(TagDef { name: name.to_owned(), color, archived: false }),
            }
        }
        5 => d.tags.iter_mut().filter(|t| t.name == name).for_each(|t| t.archived = !t.archived),
        _ => {
            d.tags.retain(|t| t.name != name);
            d.sessions.values_mut().for_each(|e| e.tags.retain(|t| t != name));
        }
    }
    d
}

fn entry(doc: &MetaDoc, id: &str) -> SessionMeta {
    doc.sessions.get(id).cloned().unwrap_or_default()
}

/// A list field the window changed has its additions and lacks its removals; one it left alone did not move.
fn check_list(what: &str, base: &[String], next: &[String], stored: &[String], before: &[String]) {
    if base == next {
        assert_eq!(stored, before, "{what} nobody changed moved");
        return;
    }
    for added in next.iter().filter(|n| !base.contains(n)) {
        assert!(stored.contains(added), "{what} lost the added {added:?}");
    }
    for removed in base.iter().filter(|b| !next.contains(b)) {
        assert!(!stored.contains(removed), "{what} kept the removed {removed:?}");
    }
}

/// Everything the save changed is stored, everything it left alone is what was stored before, every tag a session
/// holds is registered, and nothing blank or empty is kept.
fn check_save(before: &MetaDoc, base: &MetaDoc, next: &MetaDoc, stored: &MetaDoc, seed: u64) {
    for (id, e) in &stored.sessions {
        assert!(*e != SessionMeta::default(), "seed {seed}: an empty entry for {id} was kept");
        for t in [&e.alias, &e.note] {
            assert!(t.as_deref().is_none_or(|t| !t.trim().is_empty()), "seed {seed}: blank text kept on {id}: {t:?}");
        }
        for name in &e.tags {
            assert!(stored.tags.iter().any(|t| t.name == *name), "seed {seed}: {id} holds {name} but the registry lost it");
        }
    }
    for id in IDS {
        let (b, n, s, p) = (entry(base, id), entry(next, id), entry(stored, id), entry(before, id));
        for (field, b, n, s, p) in [("alias", &b.alias, &n.alias, &s.alias, &p.alias), ("note", &b.note, &n.note, &s.note, &p.note)] {
            let want = if b != n { n.clone().filter(|t| !t.trim().is_empty()) } else { p.clone() };
            assert_eq!(s, &want, "seed {seed}: {id}.{field}");
        }
        assert_eq!(s.mode, if b.mode != n.mode { n.mode.clone() } else { p.mode.clone() }, "seed {seed}: {id}.mode");
        let want = if b.archived_at_ms != n.archived_at_ms { n.archived_at_ms } else { p.archived_at_ms };
        assert_eq!(s.archived_at_ms, want, "seed {seed}: {id}.archived_at_ms");
        check_list(&format!("seed {seed}: {id}.tags"), &b.tags, &n.tags, &s.tags, &p.tags);
        check_list(&format!("seed {seed}: {id}.bookmarks"), &b.bookmarks, &n.bookmarks, &s.bookmarks, &p.bookmarks);
    }
}

#[test]
fn a_save_from_a_stale_copy_lands_exactly_its_edit() {
    for seed in 1..=400u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut stored = MetaDoc::default();
        let mut views = vec![MetaDoc::default(); 3];
        for _ in 0..30 {
            let w = rng.below(views.len());
            if rng.below(4) == 0 {
                views[w] = stored.clone();
                continue;
            }
            let next = edited(&views[w], &mut rng);
            let before = stored.clone();
            stored = merged(before.clone(), &views[w], next.clone());
            check_save(&before, &views[w], &next, &stored, seed);
            views[w] = next;
        }
    }
}

#[test]
fn concurrent_windows_that_never_hear_each_other_all_keep_their_edits() {
    for seed in 1..=4u64 {
        let dir = temp();
        let store = MetaStore::new(dir.path().join("session-meta.json"));
        let mut rng = Rng(seed);
        let plans: Vec<Vec<String>> = (0..4).map(|_| (0..1 + rng.below(4)).map(|i| format!("v{i}-{}", rng.below(99))).collect()).collect();
        let barrier = std::sync::Barrier::new(plans.len());
        std::thread::scope(|s| {
            for (w, aliases) in plans.iter().enumerate() {
                let (store, barrier) = (&store, &barrier);
                s.spawn(move || {
                    let mut view = MetaDoc::default();
                    barrier.wait();
                    for a in aliases {
                        let mut next = alias(&view, &format!("w{w}"), a);
                        next.sessions.entry("shared".to_owned()).or_default().tags.push(format!("{a}@{w}"));
                        save(store, &view, next.clone());
                        view = next;
                    }
                });
            }
        });
        let stored = load(&store).doc;
        for (w, aliases) in plans.iter().enumerate() {
            assert_eq!(stored.sessions[&format!("w{w}")].alias.as_ref(), aliases.last(), "seed {seed}: window {w}'s alias was lost");
            for a in aliases {
                assert!(stored.sessions["shared"].tags.contains(&format!("{a}@{w}")), "seed {seed}: window {w}'s tag {a} was lost");
            }
        }
    }
}
