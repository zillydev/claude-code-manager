use super::*;

fn save_to(path: &Path, meta: &SessionMeta) -> std::io::Result<()> {
    let _guard = lock();
    write_atomic(path, meta)
}

#[test]
fn only_pending_entries_are_dropped() {
    let mut meta = SessionMeta::default();
    meta.sessions.insert("pending:abc".into(), SessionEntry::default());
    meta.sessions.insert("11111111-2222-4333-8444-555555555555".into(), SessionEntry::default());
    let meta = without_pending(meta);
    assert_eq!(meta.sessions.keys().collect::<Vec<_>>(), ["11111111-2222-4333-8444-555555555555"]);
}

/// This process's own: test runs in other worktrees share the temp dir.
fn tmp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("cm-meta-test-{name}-{}", std::process::id())).join("session-meta.json")
}

#[test]
fn roundtrip_save_load() {
    let path = tmp("roundtrip");
    let mut meta = SessionMeta::default();
    meta.tags.push(Tag { name: "wip".into(), color: "#e5534b".into(), archived: false });
    meta.sessions.insert(
        "abc".into(),
        SessionEntry {
            alias: Some("auth refactor".into()),
            tags: vec!["wip".into()],
            note: Some("blocked on X".into()),
            bookmarks: vec!["00000000-0000-0000-0000-0000000000b1".into()],
        },
    );
    save_to(&path, &meta).unwrap();
    assert_eq!(load_from(&path), meta);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn missing_file_is_default_empty() {
    let path = tmp("missing-xyz");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    assert_eq!(load_from(&path), SessionMeta::default());
}

#[test]
fn malformed_file_is_default() {
    let path = tmp("malformed");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "{ nope").unwrap();
    assert_eq!(load_from(&path), SessionMeta::default());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn partial_json_merges_defaults() {
    let path = tmp("partial");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // Only a tag registry; version + sessions default. Entry fields default too.
    // NB: r##…## because the hex color contains `"#`, which would terminate r#…#.
    std::fs::write(
        &path,
        r##"{ "tags": [{"name":"wip","color":"#e5534b"}], "sessions": { "abc": {} } }"##,
    )
    .unwrap();
    let meta = load_from(&path);
    assert_eq!(meta.version, 1);
    assert_eq!(meta.tags.len(), 1);
    let e = &meta.sessions["abc"];
    assert_eq!(e.alias, None);
    assert!(e.tags.is_empty());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn atomic_save_leaves_no_tmp() {
    let path = tmp("atomic");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    save_to(&path, &SessionMeta::default()).unwrap();
    assert_eq!(names_in(path.parent().unwrap()), ["session-meta.json"]);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn empty_entry_fields_are_skipped_in_json() {
    let json = serde_json::to_string(&SessionEntry {
        alias: None,
        tags: vec![],
        note: None,
        bookmarks: vec![],
    })
    .unwrap();
    assert_eq!(json, "{}");
}

#[test]
fn archived_tag_flag_round_trips_and_defaults_false() {
    let json = r##"{ "tags": [{"name":"old","color":"#111","archived":true},{"name":"wip","color":"#222"}] }"##;
    let meta: SessionMeta = serde_json::from_str(json).unwrap();
    assert!(meta.tags[0].archived);
    assert!(!meta.tags[1].archived, "absent ⇒ active (existing meta reads unchanged)");
    let back = serde_json::to_string(&meta).unwrap();
    assert!(back.contains("\"archived\":true"), "{back}");
    assert_eq!(back.matches("archived").count(), 1, "false is not written: {back}");
}

#[test]
fn bookmarks_survive_the_deserialize_round_trip() {
    // Regression: this struct is what set_session_meta deserializes into,
    // and a frontend field missing here is silently dropped — the write
    // "succeeds", the broadcast echoes stripped meta, and the UI watches
    // its toggle revert. Bookmarks were lost exactly this way.
    let json = r##"{ "sessions": { "abc": { "bookmarks": ["u1", "u2"] } } }"##;
    let meta: SessionMeta = serde_json::from_str(json).unwrap();
    assert_eq!(meta.sessions["abc"].bookmarks, vec!["u1", "u2"]);
    let back = serde_json::to_string(&meta).unwrap();
    assert!(back.contains("bookmarks"), "must serialize back out: {back}");
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

/// Documents of very different sizes, so a write that lands over another's leaves a torn tail.
fn sized_docs() -> Vec<SessionMeta> {
    (0..4)
        .map(|w| {
            let mut meta = SessionMeta::default();
            for i in 0..w * 40 + 1 {
                meta.sessions.insert(format!("s{i}"), SessionEntry { alias: Some("x".repeat(w * 50 + 1)), ..Default::default() });
            }
            meta
        })
        .collect()
}

/// Runs one writer per document against `path` while a reader parses the file raw; returns the unparseable reads.
fn torn_reads(path: &Path, write: impl Fn(usize, &SessionMeta) + Sync) -> usize {
    let docs = sized_docs();
    save_to(path, &docs[0]).unwrap();
    std::thread::scope(|s| {
        for (w, doc) in docs.iter().enumerate() {
            let write = &write;
            s.spawn(move || (0..100).for_each(|_| write(w, doc)));
        }
        s.spawn(|| {
            (0..3000)
                .filter(|_| std::fs::read_to_string(path).is_ok_and(|t| serde_json::from_str::<SessionMeta>(&t).is_err()))
                .count()
        })
        .join()
        .unwrap()
    })
}

#[test]
fn concurrent_saves_in_one_process_never_expose_a_torn_file() {
    let path = tmp("torn-threads");
    assert_eq!(torn_reads(&path, |_, doc| save_to(&path, doc).unwrap()), 0);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn saves_from_two_processes_never_expose_a_torn_file() {
    // Each writer stands in for its own process: its own temp name and no shared lock.
    let path = tmp("torn-processes");
    let torn = torn_reads(&path, |w, doc| {
        let json = serde_json::to_string_pretty(doc).unwrap();
        let _ = write_via(&tmp_path(&path, w as u32), &path, json.as_bytes());
    });
    assert_eq!(torn, 0);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_crashed_save_leaves_nothing_load_reads_and_startup_sweeps_it() {
    let path = tmp("stale-tmp");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let mut meta = SessionMeta::default();
    meta.sessions.insert("abc".into(), SessionEntry { alias: Some("kept".into()), ..Default::default() });
    save_to(&path, &meta).unwrap();
    let (old, young) = (tmp_path(&path, 1), tmp_path(&path, 2));
    std::fs::write(&old, "{ half").unwrap();
    std::fs::write(&young, "{ in flight").unwrap();
    let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
    std::fs::File::options().write(true).open(&old).unwrap().set_modified(hour_ago).unwrap();
    assert_eq!(load_or_create(&path).meta, meta);
    drop_pending_at(&path);
    assert_eq!(names_in(path.parent().unwrap()), ["session-meta.json", "session-meta.json.2.tmp"]);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_save_onto_a_file_that_does_not_parse_keeps_the_windows_copy_and_the_file() {
    let path = tmp("torn-save");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let mut base = SessionMeta::default();
    base.tags.push(Tag { name: "wip".into(), color: "#1".into(), archived: false });
    base.sessions.insert("a".into(), SessionEntry { alias: Some("kept".into()), tags: vec!["wip".into()], ..Default::default() });
    base.sessions.insert("b".into(), SessionEntry { note: Some("also kept".into()), ..Default::default() });
    save_to(&path, &base).unwrap();
    std::fs::write(&path, "{ half").unwrap();
    let mut next = base.clone();
    next.sessions.get_mut("a").unwrap().bookmarks.push("u1".into());

    assert_eq!(save_change_at(&path, &base, next.clone()).unwrap().meta, next, "the save kept only its own edit");
    assert_eq!(load_or_create(&path).meta, next);
    let aside: Vec<String> = names_in(path.parent().unwrap()).into_iter().filter(|n| n.ends_with(".broken")).collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(std::fs::read_to_string(path.with_file_name(&aside[0])).unwrap(), "{ half");

    // The startup sweep has no copy to heal from, so it leaves the file for the user.
    std::fs::write(&path, "{ half").unwrap();
    drop_pending_at(&path);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ half");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

fn entry_alias(meta: &SessionMeta, id: &str, alias: &str) -> SessionMeta {
    let mut meta = meta.clone();
    meta.sessions.entry(id.into()).or_default().alias = Some(alias.into());
    meta
}

#[test]
fn a_stale_window_never_reverts_another_windows_save() {
    let path = tmp("stale-window");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let both = SessionMeta::default();
    let a = entry_alias(&both, "s1", "from a");
    let mut b = both.clone();
    b.sessions.entry("s2".into()).or_default().tags = vec!["wip".into()];
    save_change_at(&path, &both, a).unwrap();
    // b still holds the copy from before a's save reached it.
    let stored = save_change_at(&path, &both, b).unwrap().meta;
    assert_eq!(stored.sessions["s1"].alias.as_deref(), Some("from a"), "b's whole document wrote over a's alias");
    assert_eq!(stored.sessions["s2"].tags, ["wip"]);
    assert_eq!(load_or_create(&path).meta, stored);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_window_whose_copy_is_current_is_stored_exactly() {
    let path = tmp("current-window");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let tags = vec![Tag { name: "a".into(), color: "#1".into(), archived: false }, Tag { name: "b".into(), color: "#2".into(), archived: false }];
    let mut first = SessionMeta { tags, ..SessionMeta::default() };
    first.sessions.insert("s".into(), SessionEntry { tags: vec!["a".into(), "b".into()], ..Default::default() });
    let stored = save_change_at(&path, &SessionMeta::default(), first.clone()).unwrap().meta;
    let mut reordered = stored.clone();
    reordered.tags.reverse();
    reordered.sessions.get_mut("s").unwrap().tags.reverse();
    assert_eq!(save_change_at(&path, &stored, reordered.clone()).unwrap().meta, reordered);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

fn tag(name: &str, color: &str, archived: bool) -> Tag {
    Tag { name: name.into(), color: color.into(), archived }
}

#[test]
fn a_tag_a_stale_window_applies_stays_registered() {
    let t = tag("t", "#1", false);
    let mut both = SessionMeta { tags: vec![t.clone()], ..SessionMeta::default() };
    both.sessions.insert("x".into(), SessionEntry { tags: vec!["t".into()], ..Default::default() });
    // A deleted t everywhere; B, still showing it, tags s with it.
    let deleted = SessionMeta::default();
    let mut tagged = both.clone();
    tagged.sessions.insert("s".into(), SessionEntry { tags: vec!["t".into()], ..Default::default() });
    let stored = merge::merged(deleted, &both, tagged);
    assert_eq!(stored.sessions["s"].tags, ["t"]);
    assert_eq!(stored.tags, std::slice::from_ref(&t), "s holds a tag the registry lost");

    // B deletes t while A, unheard, tags s with it.
    let mut applied = both.clone();
    applied.sessions.insert("s".into(), SessionEntry { tags: vec!["t".into()], ..Default::default() });
    let stored = merge::merged(applied, &both, SessionMeta::default());
    assert_eq!(stored.sessions["s"].tags, ["t"]);
    assert_eq!(stored.tags, [t]);
}

#[test]
fn two_windows_changing_different_fields_of_a_tag_both_land() {
    let both = SessionMeta { tags: vec![tag("t", "#1", false)], ..SessionMeta::default() };
    let archived = SessionMeta { tags: vec![tag("t", "#1", true)], ..SessionMeta::default() };
    let recolored = SessionMeta { tags: vec![tag("t", "#2", false)], ..SessionMeta::default() };
    assert_eq!(merge::merged(archived, &both, recolored).tags, [tag("t", "#2", true)], "the recolor undid the archive");
}

#[test]
fn blank_text_and_empty_entries_never_reach_the_file() {
    let path = tmp("normalized");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let mut next = SessionMeta::default();
    next.sessions.insert("blank".into(), SessionEntry { alias: Some(" \t".into()), note: Some("\n".into()), ..Default::default() });
    next.sessions.insert("empty".into(), SessionEntry::default());
    next.sessions.insert("kept".into(), SessionEntry { alias: Some(" padded ".into()), note: Some(" ".into()), ..Default::default() });
    let stored = save_change_at(&path, &SessionMeta::default(), next).unwrap().meta;
    assert_eq!(stored.sessions.keys().collect::<Vec<_>>(), ["kept"]);
    assert_eq!(stored.sessions["kept"], SessionEntry { alias: Some(" padded ".into()), ..Default::default() }, "a typed alias is kept as typed");
    assert_eq!(load_or_create(&path).meta, stored);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// Property tests: windows editing their own copies, and the store on disk.
mod props {
    use super::*;
    use proptest::prelude::*;

    const IDS: [&str; 4] = ["a", "b", "c", "pending:p"];
    const NAMES: [&str; 3] = ["wip", "bug", "done"];

    /// One edit a window makes to its copy, raw: what reaches the store is not trusted to be trimmed or pruned.
    #[derive(Debug, Clone)]
    enum Edit {
        Alias(usize, Option<String>),
        Note(usize, Option<String>),
        Tags(usize, Vec<usize>),
        Bookmark(usize, u8),
        Upsert(usize, u8),
        Archive(usize),
        RemoveTag(usize),
        /// The pending tab's entry moves to the conversation it bound to (the frontend's `migrateSessionIn`).
        Migrate(usize),
        Drop(usize),
    }

    fn text() -> impl Strategy<Value = Option<String>> {
        prop_oneof![Just(None), "[ \ta-b]{0,3}".prop_map(Some)]
    }

    fn edit() -> impl Strategy<Value = Edit> {
        let id = 0..IDS.len();
        let name = 0..NAMES.len();
        prop_oneof![
            (id.clone(), text()).prop_map(|(i, t)| Edit::Alias(i, t)),
            (id.clone(), text()).prop_map(|(i, t)| Edit::Note(i, t)),
            (id.clone(), proptest::collection::vec(name.clone(), 0..3)).prop_map(|(i, n)| Edit::Tags(i, n)),
            (id.clone(), 0u8..3).prop_map(|(i, u)| Edit::Bookmark(i, u)),
            (name.clone(), 0u8..3).prop_map(|(n, c)| Edit::Upsert(n, c)),
            name.clone().prop_map(Edit::Archive),
            name.prop_map(Edit::RemoveTag),
            (0..IDS.len() - 1).prop_map(Edit::Migrate),
            id.prop_map(Edit::Drop),
        ]
    }

    fn edited(meta: &SessionMeta, edit: &Edit) -> SessionMeta {
        let mut m = meta.clone();
        match edit {
            Edit::Alias(i, t) => m.sessions.entry(IDS[*i].into()).or_default().alias = t.clone(),
            Edit::Note(i, t) => m.sessions.entry(IDS[*i].into()).or_default().note = t.clone(),
            // As the tag editor does: a name the registry lacks is created with it.
            Edit::Tags(i, names) => {
                let mut tags: Vec<String> = Vec::new();
                for n in names {
                    if !tags.iter().any(|t| t == NAMES[*n]) {
                        tags.push(NAMES[*n].into());
                    }
                    if !m.tags.iter().any(|t| t.name == NAMES[*n]) {
                        m.tags.push(Tag { name: NAMES[*n].into(), color: "#new".into(), archived: false });
                    }
                }
                m.sessions.entry(IDS[*i].into()).or_default().tags = tags;
            }
            Edit::Bookmark(i, u) => {
                let marks = &mut m.sessions.entry(IDS[*i].into()).or_default().bookmarks;
                let uuid = format!("u{u}");
                match marks.iter().position(|b| *b == uuid) {
                    Some(at) => drop(marks.remove(at)),
                    None => marks.push(uuid),
                }
            }
            Edit::Upsert(n, c) => {
                let color = format!("#{c}");
                match m.tags.iter_mut().find(|t| t.name == NAMES[*n]) {
                    Some(t) => t.color = color,
                    None => m.tags.push(Tag { name: NAMES[*n].into(), color, archived: false }),
                }
            }
            Edit::Archive(n) => m.tags.iter_mut().filter(|t| t.name == NAMES[*n]).for_each(|t| t.archived = !t.archived),
            Edit::RemoveTag(n) => {
                m.tags.retain(|t| t.name != NAMES[*n]);
                m.sessions.values_mut().for_each(|e| e.tags.retain(|t| t != NAMES[*n]));
            }
            Edit::Migrate(to) => {
                if let Some(from) = m.sessions.remove("pending:p") {
                    match m.sessions.get_mut(IDS[*to]) {
                        Some(into) => from.tags.into_iter().for_each(|t| if !into.tags.contains(&t) { into.tags.push(t) }),
                        None => drop(m.sessions.insert(IDS[*to].into(), from)),
                    }
                }
            }
            Edit::Drop(i) => drop(m.sessions.remove(IDS[*i])),
        }
        m
    }

    fn entry(meta: &SessionMeta, id: &str) -> SessionEntry {
        meta.sessions.get(id).cloned().unwrap_or_default()
    }

    fn blank_is_none(t: &Option<String>) -> Option<String> {
        t.clone().filter(|t| !t.trim().is_empty())
    }

    fn tag<'a>(meta: &'a SessionMeta, name: &str) -> Option<&'a Tag> {
        meta.tags.iter().find(|t| t.name == name)
    }

    /// A list field a window changed: its additions are stored and its removals are gone.
    fn check_list(field: &str, base: &[String], next: &[String], stored: &[String], before: &[String]) -> Result<(), TestCaseError> {
        if base == next {
            prop_assert_eq!(stored, before, "{} nobody changed moved", field);
            return Ok(());
        }
        for added in next.iter().filter(|n| !base.contains(n)) {
            prop_assert!(stored.contains(added), "{} lost the added {:?}", field, added);
        }
        for removed in base.iter().filter(|b| !next.contains(b)) {
            prop_assert!(!stored.contains(removed), "{} kept the removed {:?}", field, removed);
        }
        Ok(())
    }

    fn used(meta: &SessionMeta, name: &str) -> bool {
        meta.sessions.values().any(|e| e.tags.iter().any(|t| t == name))
    }

    /// Everything the save changed is stored, everything it left alone is what was stored before, every tag a session
    /// holds is registered, and nothing blank or empty is kept.
    fn check_save(before: &SessionMeta, base: &SessionMeta, next: &SessionMeta, stored: &SessionMeta) -> Result<(), TestCaseError> {
        for (id, e) in &stored.sessions {
            prop_assert!(*e != SessionEntry::default(), "an empty entry for {} was kept", id);
            for t in [&e.alias, &e.note] {
                prop_assert!(t.as_deref().is_none_or(|t| !t.trim().is_empty()), "blank text kept on {}: {:?}", id, t);
            }
        }
        for id in IDS {
            let (b, n, s, p) = (entry(base, id), entry(next, id), entry(stored, id), entry(before, id));
            for (field, b, n, s, p) in [("alias", &b.alias, &n.alias, &s.alias, &p.alias), ("note", &b.note, &n.note, &s.note, &p.note)] {
                let want = if b != n { blank_is_none(n) } else { p.clone() };
                prop_assert_eq!(s, &want, "{}.{}", id, field);
            }
            check_list("tags", &b.tags, &n.tags, &s.tags, &p.tags)?;
            check_list("bookmarks", &b.bookmarks, &n.bookmarks, &s.bookmarks, &p.bookmarks)?;
        }
        for name in NAMES {
            let (b, n, p, s) = (tag(base, name), tag(next, name), tag(before, name), tag(stored, name));
            if used(stored, name) {
                prop_assert!(s.is_some(), "a session holds {} but the registry lost it", name);
            }
            match (b, n) {
                // The window created or changed it: each field it changed is stored, the rest keeps the stored value.
                (b, Some(n)) if b != Some(n) => {
                    let s = s.ok_or_else(|| TestCaseError::fail(format!("the window's tag {name} was lost")))?;
                    let (color, archived) = match (b, p) {
                        (Some(b), Some(p)) => (
                            if n.color != b.color { &n.color } else { &p.color },
                            if n.archived != b.archived { n.archived } else { p.archived },
                        ),
                        _ => (&n.color, n.archived),
                    };
                    prop_assert_eq!((&s.color, s.archived), (color, archived), "registry tag {}", name);
                }
                (Some(_), None) if !used(stored, name) => prop_assert_eq!(s, None, "the window removed {}", name),
                (Some(_), None) => {}
                // Left alone: what was stored, or registered again for a session that holds it.
                _ if s.is_some() && p.is_none() => prop_assert!(used(stored, name), "registry tag {} came back", name),
                _ => prop_assert_eq!(s, p, "registry tag {}", name),
            }
        }
        Ok(())
    }

    /// How windows' copies go stale: a window edits its own copy, and takes the stored document only when it hears
    /// it (how and when is `lib/metaSync.ts`'s, tested in `metaSync.props.test.ts`).
    #[derive(Debug, Clone)]
    enum Step {
        Edit(usize, Edit),
        Hear(usize),
    }

    fn step(windows: usize) -> impl Strategy<Value = Step> {
        prop_oneof![
            3 => (0..windows, edit()).prop_map(|(w, e)| Step::Edit(w, e)),
            1 => (0..windows).prop_map(Step::Hear),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        /// Three windows edit their own copies, each stale by whatever the others saved since it last heard the
        /// store: every save lands exactly what that window changed and keeps everything else.
        #[test]
        fn a_save_from_a_stale_copy_lands_exactly_its_edit(steps in proptest::collection::vec(step(3), 1..40)) {
            let mut stored = SessionMeta::default();
            let mut views: Vec<SessionMeta> = vec![SessionMeta::default(); 3];
            for s in steps {
                match s {
                    Step::Edit(w, e) => {
                        let next = edited(&views[w], &e);
                        let before = stored.clone();
                        stored = merge::merged(before.clone(), &views[w], next.clone());
                        check_save(&before, &views[w], &next, &stored)?;
                        views[w] = next;
                    }
                    Step::Hear(w) => views[w] = stored.clone(),
                }
            }
        }
    }

    #[derive(Debug, Clone)]
    enum DiskOp {
        Save(Edit),
        /// The window reloads (`get_session_meta`).
        Reload,
        DropPending,
        /// A save that crashed between writing its temp file and renaming it.
        Crash(String),
    }

    fn disk_op() -> impl Strategy<Value = DiskOp> {
        prop_oneof![
            4 => edit().prop_map(DiskOp::Save),
            1 => Just(DiskOp::Reload),
            1 => Just(DiskOp::DropPending),
            1 => "[{a-z\"]{0,12}".prop_map(DiskOp::Crash),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]

        /// The file on disk after any sequence of saves, reloads, startup drops and crashed saves always parses, holds
        /// what the model holds, and is what a reload returns.
        #[test]
        fn the_file_always_holds_the_last_whole_document(ops in proptest::collection::vec(disk_op(), 1..12)) {
            let path = tmp("props-disk");
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
            let mut view = load_or_create(&path).meta;
            let mut model = view.clone();
            for op in ops {
                match op {
                    DiskOp::Save(e) => {
                        let next = edited(&view, &e);
                        let stored = save_change_at(&path, &view, next.clone()).unwrap().meta;
                        let before = model.clone();
                        model = merge::merged(before.clone(), &view, next.clone());
                        check_save(&before, &view, &next, &model)?;
                        prop_assert_eq!(&stored, &model);
                        view = stored;
                    }
                    DiskOp::Reload => view = load_or_create(&path).meta,
                    DiskOp::DropPending => {
                        drop_pending_at(&path);
                        model = without_pending(model);
                    }
                    DiskOp::Crash(junk) => std::fs::write(tmp_path(&path, 4_000_000_000), junk).unwrap(),
                }
                let raw = std::fs::read_to_string(&path).unwrap();
                let on_disk: SessionMeta = serde_json::from_str(&raw).map_err(|e| TestCaseError::fail(format!("torn file: {e}")))?;
                prop_assert_eq!(&on_disk, &model);
                prop_assert_eq!(&load_or_create(&path).meta, &model);
            }
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }

        /// Windows saving at once from their own threads, each from a copy that never hears the others: every one's
        /// last edit to its own session is stored.
        #[test]
        fn concurrent_saves_keep_every_windows_edit(edits in proptest::collection::vec(proptest::collection::vec("[a-z]{1,4}", 1..5), 2..5)) {
            let path = tmp("props-threads");
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
            let barrier = std::sync::Barrier::new(edits.len());
            std::thread::scope(|s| {
                for (w, aliases) in edits.iter().enumerate() {
                    let (path, barrier) = (&path, &barrier);
                    s.spawn(move || {
                        let mut view = SessionMeta::default();
                        barrier.wait();
                        for a in aliases {
                            let next = entry_alias(&view, &format!("w{w}"), a);
                            save_change_at(path, &view, next.clone()).unwrap();
                            view = next;
                        }
                    });
                }
            });
            let stored = load_or_create(&path).meta;
            for (w, aliases) in edits.iter().enumerate() {
                prop_assert_eq!(stored.sessions[&format!("w{w}")].alias.as_ref(), aliases.last(), "window {}'s edit was lost", w);
            }
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
    }
}
