//! The step reader against a hand-built `conversations/<id>.db`: baselines and the error text each row kind carries.

use ccm_core::agy::steps;
use ccm_domain::backend::chat::AgyStep;
use rusqlite::Connection;

use crate::field;

/// idx, step_type, status, error_details, step_payload.
type Row = (i64, i64, i64, Option<Vec<u8>>, Option<Vec<u8>>);

#[test]
fn each_error_row_reads_its_text_from_where_agy_puts_it() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let root = steps::root_in(home.path());
    let db = steps::conversation_db(&root, "s-1");
    std::fs::create_dir_all(db.parent().unwrap_or(&root)).unwrap_or_else(|e| panic!("{e}"));
    let conn = Connection::open(&db).unwrap_or_else(|e| panic!("{e}"));
    conn.execute_batch(
        "CREATE TABLE steps (idx integer PRIMARY KEY, step_type integer, status integer, error_details blob, step_payload blob)",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let error17 = field(24, &field(3, &[field(2, b"API error (attempt 1): tcp read timeout"), field(6, b"s-1-4")].concat()));
    let rows: [Row; 5] = [
        (0, 14, 3, None, None),
        (1, 15, 7, Some(field(2, b"only in 2")), None),
        (2, 15, 7, Some(field(3, b"only in 3")), None),
        (3, 15, 3, None, Some(field(20, &field(3, b"thinking")))),
        (4, AgyStep::ERROR_MESSAGE, 3, None, Some(error17)),
    ];
    for row in rows {
        conn.execute("INSERT INTO steps VALUES (?1, ?2, ?3, ?4, ?5)", rusqlite::params![row.0, row.1, row.2, row.3, row.4])
            .unwrap_or_else(|e| panic!("{e}"));
    }
    drop(conn);
    assert_eq!(steps::baseline(&db).unwrap_or_else(|e| panic!("{e}")), Some(4));
    let read = steps::steps_after(&db, Some(0)).unwrap_or_else(|e| panic!("{e}"));
    let errors: Vec<_> = read.iter().map(|s| (s.idx, s.error.as_deref())).collect();
    assert_eq!(errors, [(1, Some("only in 2")), (2, Some("only in 3")), (3, None), (4, Some("API error (attempt 1): tcp read timeout"))]);
    assert!(steps::baseline(&home.path().join("missing.db")).is_err(), "a missing database is an error, never a fresh one");
    assert!(!home.path().join("missing.db").exists());
}
