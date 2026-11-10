//! Parser contract tests.
//!
//! These are byte-level fixtures, not git invocations: the parser is the part
//! most likely to break on an upstream format change, and it must be testable
//! without a repository on disk.

use git_diff::git::status::{self, Head, Kind};

const TRICKY_PATHS: &[u8] = b"# branch.oid abc\0\
# branch.head main\0\
1 .M N... 100644 100644 100644 aaaa bbbb dir with space/file.rs\0\
? leading-dash.txt\0\
? a\nb.txt\0";

#[test]
fn paths_with_spaces_and_newlines_survive_z_mode() {
    let snapshot = status::parse(TRICKY_PATHS).expect("should parse");
    let paths: Vec<&str> = snapshot.entries.iter().map(|e| e.path.as_str()).collect();
    assert!(paths.contains(&"dir with space/file.rs"));
    assert!(paths.contains(&"leading-dash.txt"));
    assert!(
        paths.contains(&"a\nb.txt"),
        "embedded newline must be kept verbatim"
    );
}

#[test]
fn non_utf8_paths_do_not_panic() {
    let mut raw = b"# branch.head main\0? ".to_vec();
    raw.extend_from_slice(&[0xff, 0xfe, b'.', b't', b'x', b't']);
    raw.push(0);
    let snapshot = status::parse(&raw).expect("lossy decoding must succeed");
    assert_eq!(snapshot.entries.len(), 1);
    // Replacement characters, not a crash and not a dropped entry.
    assert!(snapshot.entries[0].path.contains('\u{fffd}'));
}

#[test]
fn detached_head_keeps_the_oid() {
    let raw = b"# branch.oid 0123456789abcdef0123456789abcdef01234567\0\
# branch.head (detached)\0";
    let snapshot = status::parse(raw).expect("should parse");
    match &snapshot.head {
        Head::Detached(oid) => assert!(oid.starts_with("0123456")),
        other => panic!("expected detached head, got {other:?}"),
    }
    assert_eq!(snapshot.head.to_string(), "detached at 0123456");
}

#[test]
fn upstream_absent_means_no_tracking() {
    let raw = b"# branch.oid abc\0# branch.head feature/x\0";
    let snapshot = status::parse(raw).unwrap();
    assert_eq!(snapshot.head, Head::Branch("feature/x".to_owned()));
    assert!(snapshot.upstream.is_none());
    assert_eq!((snapshot.ahead, snapshot.behind), (0, 0));
}

#[test]
fn unknown_header_keys_are_ignored() {
    // git grows `# branch.*` keys over time; a new one must not break the view.
    let raw = b"# branch.oid abc\0# branch.head main\0# branch.future-key whatever\0\
? a.txt\0";
    assert!(status::parse(raw).is_ok());
}

#[test]
fn unmerged_and_ignored_records() {
    let raw = b"# branch.head main\0\
u UU N... 100644 100644 100644 100644 aaaa bbbb cccc both.txt\0\
! build/output.o\0";
    let snapshot = status::parse(raw).unwrap();
    assert_eq!(snapshot.entries[0].kind, Kind::Unmerged);
    assert_eq!(snapshot.entries[0].indicator(), 'U');
    assert_eq!(snapshot.entries[1].kind, Kind::Ignored);
    let counts = snapshot.counts();
    assert_eq!(counts.conflicts, 1);
    // Ignored files are not "changes": showing them as such would make the
    // counters disagree with `git status`.
    assert_eq!(counts.untracked, 0);
    assert_eq!(counts.changes, 0);
}

#[test]
fn malformed_rename_record_is_an_error_not_a_panic() {
    // A rename record with no following origin field: the parser must report an
    // error rather than panic on the missing record.
    let raw = b"# branch.head main\0\
2 R. N... 100644 100644 100644 aaaa bbbb R100 new.rs\0";
    assert!(status::parse(raw).is_err());
}
