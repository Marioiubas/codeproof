//! v1.0.0-rc.9: a command that reports success has the record in a log that
//! verifies, and one that fails has not logged it, or says what the file
//! holds now. And: a reader that leaves changes no verdict.

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, Subject, SubjectKind,
};
use codeproof::accept::translog::{self, Disk};
use serde_json::{Value, json};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn codeproof() -> Command {
    Command::new(env!("CARGO_BIN_EXE_codeproof"))
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// The writing end of a pipe that nobody reads.
fn unread() -> Stdio {
    std::io::pipe().unwrap().1.into()
}

/// Entries, if the log verifies.
fn valid(log: &Path) -> usize {
    let v = translog::verify(log, None).unwrap();
    assert!(v.valid, "{:?}", v.reason);
    v.entries
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A log of two entries in a directory of its own.
fn small_log() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("audit.jsonl");
    for n in 0..2 {
        translog::append(&log, "policy", format!("{{\"n\":{n}}}").as_bytes()).unwrap();
    }
    (dir, log)
}

/// A gate that accepts, blocks or escalates.
struct Gate {
    dir: tempfile::TempDir,
    log: PathBuf,
}

impl Gate {
    fn new(verdict: CheckVerdict) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut report = AcceptanceReport::new(
            Subject {
                kind: SubjectKind::Software,
                name: "svc".into(),
                version: None,
                digest: None,
            },
            vec![Check::new("c", "check", EvidenceKind::Observed).verdict(verdict)],
        );
        report.seal(None).unwrap();
        std::fs::create_dir(dir.path().join("repo")).unwrap();
        std::fs::write(dir.path().join("r.json"), report.to_json().unwrap()).unwrap();
        std::fs::write(
            dir.path().join("p.toml"),
            "[policy]\nname = \"p\"\nrequire_all_checks_pass = true\n",
        )
        .unwrap();
        let log = dir.path().join("audit.jsonl");
        Self { dir, log }
    }

    fn command(&self, out: Option<&Path>) -> Command {
        let mut c = codeproof();
        c.current_dir(self.dir.path().join("repo"))
            .args(["gate", "--policy", "../p.toml", "--report", "../r.json"])
            .args(["--repo", ".", "--log", "../audit.jsonl"]);
        if let Some(out) = out {
            c.arg("--decision-out").arg(out);
        }
        c
    }

    fn last_record(&self) -> String {
        translog::read(&self.log).unwrap().pop().unwrap().record
    }
}

/// A public key that belongs to nobody.
const PUBLIC: &str = "-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
-----END PUBLIC KEY-----
";

const VERDICTS: [(CheckVerdict, i32); 3] = [
    (CheckVerdict::Pass, 0),
    (CheckVerdict::Fail, 1),
    (CheckVerdict::Inconclusive, 3),
];

// When the disk confirmed nothing, the message said that the entry could not
// be taken back although it had been; and when it could not be, that the
// record was not logged although it was.
// @req(CP-76)
#[test]
fn a_failing_disk_is_reported_as_what_the_log_holds_then() {
    fn err() -> std::io::Error {
        std::io::Error::other("disk trouble")
    }
    let real = Disk::REAL;
    fn nothing(_: &mut File, _: &[u8]) -> std::io::Result<()> {
        Err(err())
    }
    fn half(f: &mut File, b: &[u8]) -> std::io::Result<()> {
        f.write_all(&b[..100])?;
        Err(err())
    }
    fn no_newline(f: &mut File, b: &[u8]) -> std::io::Result<()> {
        f.write_all(&b[..b.len() - 1])?;
        Err(err())
    }
    fn foreign(mut f: &File) -> std::io::Result<()> {
        f.write_all(b"something\n")?;
        Err(err())
    }
    fn sync_fails(_: &File) -> std::io::Result<()> {
        Err(err())
    }
    fn cut_fails(_: &File, _: u64) -> std::io::Result<()> {
        Err(err())
    }
    fn fails(
        write: fn(&mut File, &[u8]) -> std::io::Result<()>,
        sync: fn(&File) -> std::io::Result<()>,
        cut: fn(&File, u64) -> std::io::Result<()>,
    ) -> Disk {
        Disk { write, sync, cut }
    }
    let not = "the record was not logged";
    let there = "the record is in";
    // What fails, what is said, and what is in the log: the entry, nothing,
    // or something that makes every later append fail.
    for (n, (disk, said, unsaid, entries)) in [
        (
            fails(nothing, real.sync, real.cut),
            not,
            "taken back",
            Some(2),
        ),
        (
            fails(nothing, sync_fails, cut_fails),
            not,
            "taken back",
            Some(2),
        ),
        (fails(half, real.sync, real.cut), not, "taken back", Some(2)),
        (
            fails(no_newline, real.sync, real.cut),
            not,
            "taken back",
            Some(2),
        ),
        (
            fails(real.write, sync_fails, real.cut),
            "was taken back, but",
            there,
            Some(2),
        ),
        (
            fails(half, sync_fails, real.cut),
            "was taken back, but",
            there,
            Some(2),
        ),
        (
            fails(real.write, sync_fails, cut_fails),
            there,
            not,
            Some(3),
        ),
        (fails(no_newline, real.sync, cut_fails), there, not, Some(3)),
        (
            fails(half, real.sync, cut_fails),
            "The first 100 bytes",
            there,
            None,
        ),
        (fails(real.write, foreign, real.cut), "may be in", not, None),
    ]
    .into_iter()
    .enumerate()
    {
        let (dir, log) = small_log();
        let before = std::fs::read(&log).unwrap();
        let r = translog::append_then(
            &disk,
            &log,
            "policy",
            b"{\"n\":2}",
            |_| Ok(()),
            |_, ()| panic!("{n}: not logged"),
        );
        let e = format!("{:#}", r.unwrap_err());
        assert!(e.contains(said) && !e.contains(unsaid), "{n}: {e}");
        assert!(e.contains("disk trouble"), "{n}: {e}");
        let now = std::fs::read(&log).unwrap();
        assert!(now.starts_with(&before), "{n}");
        assert_eq!(now.len() == before.len(), entries == Some(2), "{n}");
        assert_eq!(names(dir.path()), ["audit.jsonl"], "{n}");
        let next = translog::append(&log, "policy", b"{\"n\":3}");
        match entries {
            Some(entries) => {
                assert_eq!(next.unwrap().seq, entries, "{n}");
                assert_eq!(valid(&log) as u64, entries + 1, "{n}");
            }
            None => assert!(next.is_err(), "{n}"),
        }
    }
}

// The newline that the last writer died before is written with the next
// entry. Alone it does no harm, and it is no part of an entry either.
// @req(CP-76)
#[test]
fn a_newline_that_cannot_be_taken_back_is_no_entry() {
    let (_dir, log) = small_log();
    let whole = std::fs::read(&log).unwrap();
    std::fs::write(&log, &whole[..whole.len() - 1]).unwrap();
    let disk = Disk {
        write: |f, b| {
            f.write_all(&b[..1])?;
            Err(std::io::Error::other("full"))
        },
        cut: |_, _| Err(std::io::Error::other("no")),
        ..Disk::REAL
    };
    let r = translog::append_then(&disk, &log, "policy", b"{}", |_| Ok(()), |_, ()| ());
    let e = format!("{:#}", r.unwrap_err());
    assert!(e.contains("was not logged"), "{e}");
    assert_eq!(valid(&log), 2);
}

// Only the ids in the fields that are read are revoked. A record that named
// a key elsewhere, or in a form that is not read, was logged, and the key
// went on being accepted.
// @req(CP-76)
#[test]
fn a_revocation_record_of_which_a_part_has_no_effect_is_refused() {
    let (a, b) = ("aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb");
    let refused = [
        ("revocation", json!({"revoked_key_ids": [a, {"key_id": b}]})),
        ("revocation", json!({"revoked_key_ids": [a, [b]]})),
        ("revocation", json!({"revoked_key_ids": [a, null]})),
        (
            "revocation",
            json!({"revoked_key_ids": [a, 1234567890123456u64]}),
        ),
        (
            "revocation",
            json!({"revoked_key_ids": [a, "bbbbbbbbbbbbbbb"]}),
        ),
        ("revocation", json!({"revoked_key_ids": [a, ""]})),
        ("revocation", json!({"revoked_key_ids": b, "key_id": a})),
        (
            "revocation",
            json!({"revoked_key_ids": {"0": b}, "key_id": a}),
        ),
        ("revocation", json!({"revoked_key_ids": [], "key_id": a})),
        ("revocation", json!({"revoked_key_ids": [a], "key_id": b})),
        ("revocation", json!({"revoked_key_ids": [a], "key_id": [b]})),
        (
            "revocation",
            json!({"revoked_key_ids": [a], "revoked_key_id": b}),
        ),
        (
            "revocation",
            json!({"revoked_key_ids": [a], "Revoked_Key_Ids": [b]}),
        ),
        (
            "revocation",
            json!({"revoked_key_ids": [a], "revoked-key-ids": [b]}),
        ),
        (
            "revocation",
            json!({"revoked_key_ids": [a], "revokedKeys": [{"id": b}]}),
        ),
        (
            "revocation",
            json!({"revoked_key_ids": [a], "revoked": {b: "lost"}}),
        ),
        (
            "revocation",
            json!({"revoked_key_ids": [a], "revokd_key_ids": ["bbbb"]}),
        ),
        (
            "revocation",
            json!({"revoked_key_ids": [a], "key_ids": [b]}),
        ),
        ("revocation", json!({"key_id": a, "keys": [b]})),
        (
            "revocation",
            json!({"key_id": a, "also": {"revoked_key_ids": [b]}}),
        ),
        ("revocation", json!({"key_id": [a]})),
        (
            "revocation",
            json!({"revocation": {"revoked_key_ids": [a]}}),
        ),
        ("revocation", json!([a])),
        ("revocation", json!({"reason": "lost"})),
        ("policy", json!({"revoked_key_ids": [a]})),
        ("policy", json!({"revoked_key_id": a, "reason": "lost"})),
        ("approval", json!({"version": 2, "revoked_key_ids": [a]})),
    ];
    let mut refused: Vec<(&str, String)> = refused
        .into_iter()
        .map(|(k, r)| (k, r.to_string()))
        .collect();
    refused.extend([
        (
            "revocation",
            format!("{{\"revoked_key_ids\":[\"{b}\"],\"revoked_key_ids\":[\"{a}\"]}}"),
        ),
        (
            "revocation",
            format!("{{\"revoked_key_ids\":[\"{b}\"],\"revoked\\u005fkey_ids\":[\"{a}\"]}}"),
        ),
    ]);
    let (_dir, log) = small_log();
    let before = std::fs::read(&log).unwrap();
    for (kind, record) in &refused {
        let r = translog::append(&log, kind, record.as_bytes());
        assert!(r.is_err(), "{kind} {record}");
        assert_eq!(std::fs::read(&log).unwrap(), before);
    }
    // What says something else is free, and so is how an id is written.
    for (record, ids) in [
        (json!({"key_id": a}), vec![a]),
        (json!({"key_id": a, "revoked_key_ids": null}), vec![a]),
        (json!({"revoked_key_ids": [a, b, a]}), vec![a, b, a]),
        (json!({"revoked_key_ids": [a, b], "key_id": b}), vec![a, b]),
        (json!({"revoked_key_ids": [" AAAAAAAAAAAAAAAA "]}), vec![a]),
        (
            json!({"revoked_key_ids": [a], "reason": "lost", "ticket": "SEC-12", "at": 7,
                "revoked_by": "sam", "revoked_at": "2026-12-24", "revocation_id": "cccccccccccccccc",
                "id": "SEC-12", "replaced_by": b, "revoked_key": a,
                "revoked_key_owner": {"name": "sam"}, "signature": {"key_id": b}}),
            vec![a],
        ),
    ] {
        let e = translog::append(&log, "revocation", record.to_string().as_bytes()).unwrap();
        let logged: Value = serde_json::from_str(&e.record).unwrap();
        assert_eq!(translog::revoked_ids(&logged), ids, "{record}");
    }
    translog::append(&log, "policy", b"{\"revoked_key_ids\":[],\"key_id\":\"x\"}").unwrap();
    valid(&log);
}

// A field that says `revoked` was searched only for a text that is an id and
// nothing else: `B (alice)` or an id cut short was logged and not revoked. And
// records were refused that name another key for another reason, or a number.
// @req(CP-76)
#[test]
fn a_key_that_is_said_to_be_revoked_is_revoked_however_it_is_written() {
    let (a, b) = ("aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbb0");
    let pairs = "BB:BB:BB:BB:BB:BB:BB:B0";
    let with = |more: Value| {
        let mut record = json!({"revoked_key_ids": [a]});
        let fields = record.as_object_mut().unwrap();
        fields.extend(more.as_object().unwrap().clone());
        record
    };
    // What is refused, and beside it what differs only in that no key is left
    // out, or that nothing says it were revoked.
    for (refused, free) in [
        (
            json!({"revoked_keys": [format!("{b} (alice)")]}),
            json!({"revoked_keys": [format!("{a} (alice)")]}),
        ),
        (
            json!({"revoked_keys": format!("{a}, {b}")}),
            json!({"revoked_keys": format!("{a}, {a}")}),
        ),
        (
            json!({"revoked_keys": [pairs]}),
            json!({"revoked_keys": ["AA:AA:AA:AA:AA:AA:AA:AA"]}),
        ),
        (
            json!({"revoked_keys": [&pairs[..20]]}),
            json!({"rotated_keys": [&pairs[..14]]}),
        ),
        (
            json!({"revoked_keys": ["bbbb bbbb bbbb bbb0"]}),
            json!({"revoked_keys": []}),
        ),
        (
            json!({"revoked_keys": [&b[..15]]}),
            json!({"revoked_keys": [""]}),
        ),
        (
            json!({"revoked_keys": format!("{a}, {}", &b[..15])}),
            json!({"revoked_keys": format!("{a}, 2026-12-24")}),
        ),
        (
            json!({"revoked_keys": [format!("0x{b}")]}),
            json!({"revoked_keys": 1}),
        ),
        (
            json!({"revoked_keys": [1234567890123456u64]}),
            json!({"revoked_keys_at": 1234567890123456u64}),
        ),
        (
            json!({"revoked_keys": ["the old one of alice"]}),
            json!({"revoked_keys_note": "the old one of alice"}),
        ),
        (
            json!({"revoked_keys": {"alice": [b]}}),
            json!({"revoked_keys": {"alice": [a]}}),
        ),
        (
            json!({"revoked_keys": [{"owner": "alice", "key": &b[..15]}]}),
            json!({"revoked_keys": [{"owner": "alice", "key": a}]}),
        ),
        (
            json!({"revoked_keys": {a: b}}),
            json!({"revoked_keys": {a: "alice"}}),
        ),
        (json!({"revokedKeyIDs": b}), json!({"revokedKeyIDs": a})),
        (json!({"also_revoked": b}), json!({"also_revoked": "no"})),
        (
            json!({"revoked_signing_keys": [b]}),
            json!({"revoked_signing_keys": [a]}),
        ),
        (
            json!({"revoked_keys_by_owner": {"alice": b}}),
            json!({"revoked_by": b}),
        ),
        (json!({"new_revoked_keys": [b]}), json!({"new_key_id": b})),
        (
            json!({"keys": [{"key_id": b, "owner": "alice", "replaced_by": a}]}),
            json!({"keys": [{"key_id": a, "owner": "alice", "replaced_by": b}]}),
        ),
        (
            json!({"revoked": [{"key_id": b, "replaced_by": a}]}),
            json!({"revoked": [{"key_id": a, "replaced_by": b}]}),
        ),
        (
            json!({"keys": {b: {"new_key_id": a}}}),
            json!({"keys": {a: {"new_key_id": b}}}),
        ),
        (
            json!({"revocation": {"key_id": b}}),
            json!({"revocation": {"approved_by": b}}),
        ),
        (
            json!({"revocation": {"keys": [b]}}),
            json!({"revocation": {"request_id": "4711471147114711"}}),
        ),
        (
            json!({"revoked": {"by": "sam", "key": b}}),
            json!({"revoked": {"by": "sam", "at_us": 1766620800000000u64}}),
        ),
        (
            json!({"revoke_ids": [b]}),
            json!({"revocation_id": "4711471147114711"}),
        ),
        (
            json!({"revoked": ["4711471147114711"]}),
            json!({"revoked": 1766620800000000u64}),
        ),
        (
            json!({"revoked_kid": b}),
            json!({"revoked_at": "1766620800000000", "kid": "alice-2025"}),
        ),
        (
            json!({"key": {"owner": "alice", "id": b}}),
            json!({"key": {"owner": "alice", "replaced_by": b}}),
        ),
        // Without an id nothing is said to be left out.
        (
            json!({"revoked": format!("yes, with {b}")}),
            json!({"revoked": "yes, on 2026-12-24", "revoked_key_owner": "alice"}),
        ),
    ] {
        let (_dir, log) = small_log();
        let append = |record: &Value| {
            let record = with(record.clone()).to_string();
            translog::append(&log, "revocation", record.as_bytes())
        };
        assert!(append(&refused).is_err(), "{refused}");
        assert_eq!(valid(&log), 2);
        append(&free).unwrap_or_else(|e| panic!("{free}: {e:#}"));
        assert_eq!(valid(&log), 3);
    }
    // The message says what to write instead.
    let (_dir, log) = small_log();
    let free = with(json!({"note": "alice's laptop"})).to_string();
    let named = free.replace("note", "revoked_key");
    let e = translog::append(&log, "revocation", named.as_bytes()).unwrap_err();
    let e = format!("{e:#}");
    assert!(e.contains("into the list \"revoked_key_ids\""), "{e}");
    assert!(e.contains("anything else into \"note\""), "{e}");
    translog::append(&log, "revocation", free.as_bytes()).unwrap();
    // In a record of another kind it is an error to name one at all.
    let (_dir, log) = small_log();
    for (record, logged) in [
        (json!({"revoked_keys": [format!("{b} (alice)")]}), false),
        (json!({"revoked_keys": "see revoked.txt"}), true),
        (json!({"revocation": {"list": "revoked.txt"}}), true),
        (json!({"revoked_keys": 2, "keys": [b]}), true),
    ] {
        let r = translog::append(&log, "policy", record.to_string().as_bytes());
        assert_eq!(r.is_ok(), logged, "{record}");
    }
}

// Which fields of a revocation record could name a key was known, not which
// could not: `revoked_standby_key` was taken for one that says by whom, and an
// id that lacked a character went by without a word. Now whatever looks like a
// key is in the list, or in a field that is known to say something else.
// @req(CP-76)
#[test]
fn what_looks_like_a_key_is_revoked_or_in_a_field_for_something_else() {
    let (a, b) = ("3095abbcefcde69c", "8b56d0f53c4d9a3a");
    let print = format!("{b}{}", "1".repeat(48));
    let append = |more: &Value| {
        let mut record = json!({"revoked_key_ids": [a]});
        let fields = record.as_object_mut().unwrap();
        fields.extend(more.as_object().unwrap().clone());
        let (_dir, log) = small_log();
        translog::append(&log, "revocation", record.to_string().as_bytes()).map(|_| ())
    };
    for record in [
        json!({"revoked_standby_key": b}),
        json!({"revoked_replacement_key": b}),
        json!({"revoked_successor_key": b}),
        json!({"revoked_reason_keys": [b]}),
        json!({"revoked_note_signing_key": b}),
        json!({"revked_keys": [b]}),
        json!({"r\u{435}voked_key_ids": [b]}),
        json!({"crl": [b]}),
        json!({"revoked": [{"key_id": a, "second_key_id": b}]}),
        json!({"revoked": {"key_id": a, "others": [b]}}),
        json!({"revoked": {a: {"also": b}}}),
        json!({"revocations": [{"id": a}, {"id": b}]}),
        json!({"revocation": {"key": {"id": b}}}),
        json!({"id": b}),
        json!({"details": [[{"which": [b]}]]}),
        json!({"details": {b: "lost"}}),
        // One character short, or too many; most of one; a fingerprint.
        json!({"also": &b[..15]}),
        json!({"also": &b[..12]}),
        json!({"also": format!("{b}e")}),
        json!({"also": format!("{b}{a}")}),
        json!({"also": print}),
        json!({"also": format!("SHA256:{print}")}),
        json!({"also": format!("0x{b}_alice")}),
        json!({"also": "8B:56:D0:F5:3C:4D:9A:3A"}),
        json!({"also": "8b56 d0f5 3c4d 9a3a"}),
        json!({"revoked_public_key": "MCowBQYDK2VwAyEA"}),
        // In a field for something else, one that says `revoked`.
        json!({"reason": {"revoked_keys": [b]}}),
        // The names are exact, and those for a time are for digits.
        json!({"revoked_byKey": b}),
        json!({"ticket_key": b}),
        json!({"revoked_at": b}),
        json!({"sequence": "1766620800000000"}),
    ] {
        let e = append(&record).expect_err(&record.to_string());
        assert!(format!("{e:#}").contains("\"note\""), "{e:#}");
    }
    // The list in docs/OPERATIONS.md.
    let docs = include_str!("../docs/OPERATIONS.md");
    let mut free = vec![
        json!({"reason": {"replaced_by": {"key_id": b}, "all": [&b[..15], print]}}),
        json!({"revoked": [{"key_id": a, "owner": "alice", "replaced_by": b}]}),
        json!({"fingerprint": format!("SHA256:{a}{}", "0".repeat(48))}),
        json!({"also": format!("{a} (alice, a decade facade)")}),
        json!({"key_owner": "alice", "count": 1766620800000000u64}),
        json!({"event": "3f2b8c1e-9d4a-4c6b-8a1f-0e2d4c6b8a1f"}),
        json!({"seen": "2026-12-25T01:02:03Z", "phone": "1234 5678 9012"}),
        json!({"short": &b[..11]}),
    ];
    for name in [
        "approved_by",
        "comment",
        "commit",
        "new_key_id",
        "note",
        "notes",
        "reason",
        "replaced_by",
        "request_id",
        "revocation_id",
        "revoked_by",
        "signature",
        "signed_by",
        "ticket",
        "url",
    ] {
        assert!(docs.contains(&format!("`{name}`")), "{name}");
        free.push(json!({name: format!("see {b}")}));
        free.push(json!({format!("revocation_{name}"): {"at": [b]}}));
    }
    for name in ["at", "at_us", "date", "revoked_at", "time", "time_us"] {
        assert!(docs.contains(&format!("`{name}`")), "{name}");
        free.push(json!({name: "1766620800000000"}));
        free.push(json!({format!("revocation_{name}"): "1766620800000000"}));
    }
    for record in free {
        append(&record).unwrap_or_else(|e| panic!("{record}: {e:#}"));
    }
}

// The search for ids goes over each text once.
// @req(CP-76)
#[test]
fn a_long_revocation_record_is_searched_in_time() {
    let (_dir, log) = small_log();
    for part in ["a ", "aa:", "aaaaaaaaaaaaaaaa ", "aaaaaaaaaaaaaaaa(", "x"] {
        let text = part.repeat(2_000_000 / part.len());
        let record = json!({"revoked_key_ids": ["aaaaaaaaaaaaaaaa"], "revoked": text});
        let start = std::time::Instant::now();
        let logged = translog::append(&log, "revocation", record.to_string().as_bytes());
        // One long fingerprint, as far as anybody can tell.
        assert_eq!(logged.is_ok(), part != "aa:", "{part}");
        assert!(start.elapsed().as_secs() < 20, "{part}");
        std::fs::write(&log, "").unwrap();
    }
}

// An old log may hold such records: it stays readable and can be added to.
// @req(CP-76)
#[test]
fn a_log_with_an_old_revocation_record_is_read_as_before() {
    let (_dir, log) = small_log();
    let last = translog::read(&log).unwrap().pop().unwrap();
    let record = r#"{"revoked_key_ids":["aaaaaaaaaaaaaaaa",null],"key_id":"bbbbbbbbbbbbbbbb"}"#;
    let sha = codeproof::accept::evidence::sha256_hex;
    let digest = sha(record.as_bytes());
    let hash = sha(format!(
        "{}\n2\n{}\nrevocation\n{digest}\n{}\n",
        translog::SCHEMA,
        last.hash,
        last.appended_at
    )
    .as_bytes());
    let mut entry = last.clone();
    entry.seq = 2;
    entry.kind = "revocation".into();
    entry.record = record.into();
    entry.record_sha256 = digest;
    entry.prev = last.hash;
    entry.hash = hash;
    let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
    writeln!(f, "{}", serde_json::to_string(&entry).unwrap()).unwrap();
    assert_eq!(valid(&log), 3);
    let revoked = translog::revocations(&translog::read(&log).unwrap());
    assert_eq!(
        revoked.into_iter().collect::<Vec<_>>(),
        [("aaaaaaaaaaaaaaaa".into(), 2)]
    );
    // The command says what the record names, until that is revoked.
    let verify = || {
        let mut c = codeproof();
        let o = c.args(["audit", "verify-log"]).arg(&log).output().unwrap();
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        stderr(&o)
    };
    assert!(
        verify().contains("entry 2 has in \"key_id\""),
        "{}",
        verify()
    );
    assert_eq!(translog::append(&log, "policy", b"{}").unwrap().seq, 3);
    let later = b"{\"key_id\":\"bbbbbbbbbbbbbbbb\",\"replaced_by\":\"cccccccccccccccc\"}";
    translog::append(&log, "revocation", later).unwrap();
    assert_eq!(verify(), "");
}

// The command says which keys it has revoked, and which it has not.
// @req(CP-76)
#[test]
fn appending_a_revocation_says_what_it_revokes() {
    let (dir, log) = small_log();
    let record = dir.path().join("rev.json");
    std::fs::write(
        &record,
        r#"{"revoked_key_ids":["AAAAAAAAAAAAAAAA"],"replaced_by":"bbbbbbbbbbbbbbbb",
            "at":1766620800000000,
            "reason":"aaaaaaaaaaaaaaaa was lost, as was (CCCCCCCCCCCCCCCC)"}"#,
    )
    .unwrap();
    let o = codeproof()
        .args(["audit", "append", "--kind", "revocation"])
        .args([&log, &record])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
    let e = stderr(&o);
    assert!(e.contains("revoked: aaaaaaaaaaaaaaaa\n"), "{e}");
    assert!(
        e.contains("not revoked by this record: bbbbbbbbbbbbbbbb"),
        "{e}"
    );
    // Within a text as well, but no number, and not what is revoked.
    assert!(
        e.contains("not revoked by this record: cccccccccccccccc, named in \"reason\""),
        "{e}"
    );
    assert_eq!(e.matches("not revoked").count(), 2, "{e}");
}

// The file of a witness key was compared as text: with a comment above it, a
// key counted a second time, and the log's own key as a witness.
// @req(CP-76)
#[test]
fn a_witness_key_counts_once_however_its_file_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let keys = ["log", "wit", "wit2"].map(|name| {
        let (key, public) = (
            dir.path().join(format!("{name}.pem")),
            dir.path().join(format!("{name}.pub.pem")),
        );
        let openssl = |args: &[&std::ffi::OsStr]| {
            Command::new("openssl")
                .args(args)
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        let made = openssl(&[
            "genpkey".as_ref(),
            "-algorithm".as_ref(),
            "ed25519".as_ref(),
            "-out".as_ref(),
            key.as_ref(),
        ]) && openssl(&[
            "pkey".as_ref(),
            "-pubout".as_ref(),
            "-in".as_ref(),
            key.as_ref(),
            "-out".as_ref(),
            public.as_ref(),
        ]);
        assert!(
            made || !cfg!(target_os = "linux"),
            "openssl with Ed25519 is required on Linux"
        );
        made.then_some((key, public))
    });
    let [Some(log_key), Some(wit), Some(wit2)] = keys else {
        return;
    };
    let (_dir, log) = small_log();
    let cp = translog::checkpoint(&log, &log_key.0).unwrap();
    let cosigned = translog::cosign(&log, &cp, &wit.0, None).unwrap();
    let both = translog::cosign(&log, &cosigned, &wit2.0, None).unwrap();
    // One witness, twice; and the log's own key as one.
    let mut twice = cosigned.clone();
    twice.witnesses.push(cosigned.witnesses[0].clone());
    let own_at = cp.signed_at;
    let message = format!(
        "{}\nsize:{}\nhead:{}\nsigned_at:{own_at}\n",
        translog::WITNESS_SCHEMA,
        cp.size,
        cp.head
    );
    let (key_id, signature_hex) =
        codeproof::artifact::sign_message_ed25519(message.as_bytes(), &log_key.0).unwrap();
    let mut own = cp.clone();
    own.witnesses.push(translog::WitnessSignature {
        key_id,
        signed_at: own_at,
        signature_hex,
    });
    let count = |cp: &translog::Checkpoint, keys: &[PathBuf], need| {
        translog::verify_with(
            &log,
            &translog::VerifyOptions {
                checkpoint: Some((cp, &log_key.1)),
                witness_keys: keys,
                witnesses: need,
            },
        )
        .unwrap()
        .valid
    };
    // Other ways to write the key in `path` into a file.
    let spelled = |path: &Path| -> Vec<(&str, Vec<u8>)> {
        let pem = std::fs::read_to_string(path).unwrap();
        let other = std::fs::read_to_string(&wit2.1).unwrap();
        let body = pem.lines().nth(1).unwrap();
        // The last character before the `=` carries two bits of no meaning.
        let mut loose = body.as_bytes().to_vec();
        loose[58] += 1;
        let loose = pem.replace(body, std::str::from_utf8(&loose).unwrap());
        let broken = pem.replace(body, &format!("{}\n{}", &body[..30], &body[30..]));
        let der = Command::new("openssl")
            .args(["pkey", "-pubin", "-outform", "DER", "-in"])
            .arg(path)
            .output()
            .unwrap()
            .stdout;
        assert_eq!(der.len(), 44);
        vec![
            ("as it is", pem.clone().into_bytes()),
            (
                "a comment above",
                format!("# witness B\n{pem}").into_bytes(),
            ),
            ("text below", format!("{pem}kept by sam\n").into_bytes()),
            ("another key below", format!("{pem}{other}").into_bytes()),
            ("CRLF", pem.replace('\n', "\r\n").into_bytes()),
            ("a byte order mark", format!("\u{feff}{pem}").into_bytes()),
            ("lines of another length", broken.into_bytes()),
            ("loose bits", loose.into_bytes()),
            ("DER", der),
        ]
    };
    for (what, bytes) in spelled(&wit.1) {
        let file = dir.path().join("spelled.pub.pem");
        std::fs::write(&file, bytes).unwrap();
        let keys = [wit.1.clone(), file.clone()];
        assert!(!count(&twice, &keys, 2), "{what}: one key is one witness");
        assert!(!count(&both, &keys, 2), "{what}: the second is not trusted");
        assert!(count(&twice, &keys, 1), "{what}");
        // Openssl decides which files it reads at all; one that it reads
        // counts, beside another key.
        let reads = Command::new("openssl")
            .args(["pkey", "-pubin", "-noout", "-in"])
            .arg(&file)
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert_eq!(
            count(&cosigned, std::slice::from_ref(&file), 1),
            reads,
            "{what}"
        );
        assert_eq!(count(&both, &[file, wit2.1.clone()], 2), reads, "{what}");
    }
    for (what, bytes) in spelled(&log_key.1) {
        let file = dir.path().join("spelled.pub.pem");
        std::fs::write(&file, bytes).unwrap();
        assert!(!count(&own, &[file], 1), "{what}: the log's own key");
    }
}

// A closed standard output ended every command in a panic and exit 2, also
// one whose verdict was reached, and whose decision was logged. The same for
// standard error.
// @req(CP-76)
#[test]
fn a_reader_that_leaves_changes_no_exit_code() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name).display().to_string();
    std::fs::create_dir(dir.path().join("project")).unwrap();
    std::fs::write(
        dir.path().join("project/calc.py"),
        "def add(a, b):\n    raise NotImplementedError()\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("project/codeproof.toml"),
        "[project]\nname = \"p\"\n",
    )
    .unwrap();
    let (_logs, log) = small_log();
    let log = log.display().to_string();
    let edited = at("edited.jsonl");
    std::fs::write(
        &edited,
        std::fs::read_to_string(&log)
            .unwrap()
            .replace("n\\\":0", "n\\\":7"),
    )
    .unwrap();
    let project = at("project");
    let mut commands: Vec<(Vec<&str>, Option<i32>)> = vec![
        (vec!["rules"], Some(0)),
        (vec!["rules", "--format", "json"], Some(0)),
        (vec!["explain", "CP001"], None),
        (vec!["schema"], None),
        (vec!["doctor", &project], None),
        (vec!["discover", &project], Some(0)),
        (vec!["discover", &project, "--format", "toml"], Some(0)),
        (vec!["index", &project], Some(0)),
        (vec!["scan", &project, "--fail-on", "low"], None),
        (vec!["scan", &project, "--format", "json"], None),
        (vec!["audit", "verify-log", &log], Some(0)),
        (vec!["audit", "verify-log", &edited], Some(1)),
        (vec!["audit", "export", &log], Some(0)),
        (vec!["eval", "sample-size", "--margin", "0.05"], None),
        (vec!["--version"], Some(0)),
        (vec!["--help"], Some(0)),
    ];
    commands.push((vec!["audit", "verify-log", "missing.jsonl"], Some(2)));
    for (args, known) in &commands {
        let run = |out: Stdio, err: Stdio| {
            let mut c = codeproof();
            let child = c.args(args).stdout(out).stderr(err).spawn().unwrap();
            child.wait_with_output().unwrap()
        };
        let whole = run(Stdio::piped(), Stdio::piped());
        let code = whole.status.code();
        assert!(
            known.is_none_or(|k| Some(k) == code),
            "{args:?}: {}",
            stderr(&whole)
        );
        assert!(
            !whole.stdout.is_empty() || code == Some(2),
            "{args:?}: {}",
            stderr(&whole)
        );
        let closed = run(unread(), Stdio::piped());
        assert_eq!(closed.status.code(), code, "{args:?}: {}", stderr(&closed));
        assert_eq!(stderr(&closed), stderr(&whole), "{args:?}");
        assert_eq!(
            run(Stdio::piped(), unread()).status.code(),
            code,
            "{args:?}"
        );
        assert_eq!(run(unread(), unread()).status.code(), code, "{args:?}");
        // What cannot be written for another reason is an error.
        if let Ok(full) = std::fs::OpenOptions::new().write(true).open("/dev/full")
            && !args[0].starts_with("--")
            && code != Some(2)
        {
            let o = run(full.into(), Stdio::piped());
            assert_eq!(o.status.code(), Some(2), "{args:?}");
            let e = stderr(&o);
            assert!(
                e.contains("cannot write to standard output"),
                "{args:?}: {e}"
            );
            assert!(!e.contains("panic"), "{args:?}: {e}");
        }
    }
}

// `watch` runs until it is stopped. The end of its output is the end of it,
// as the panic was.
// @req(CP-76)
#[test]
fn watch_ends_when_nobody_reads_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("calc.py"),
        "def add(a, b):\n    return a + b\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("codeproof.toml"),
        "[project]\nname = \"p\"\ntest_command = \"exit 0\"\n",
    )
    .unwrap();
    let watch = |extra: &[&str], out: Stdio| {
        let mut c = codeproof();
        c.arg("watch").arg(dir.path()).args(extra);
        c.stdout(out).stderr(Stdio::piped());
        c.spawn().unwrap().wait_with_output().unwrap()
    };
    let one = watch(&["--max-cycles", "1"], Stdio::piped());
    let closed = watch(&[], unread());
    assert_ne!(closed.status.code(), Some(2), "{}", stderr(&closed));
    assert_eq!(closed.status.code(), one.status.code());
}

// The decision was logged and the gate exited 2 because nobody read its
// output, or because the device it was written to was full.
// @req(CP-76)
#[test]
fn a_gate_whose_decision_is_logged_keeps_its_exit_code() {
    for (verdict, code) in VERDICTS {
        let g = Gate::new(verdict);
        let out = g.dir.path().join("d.json");
        for format in ["json", "terminal"] {
            for (stdout, stderr_to) in [(unread(), Stdio::piped()), (unread(), unread())] {
                let mut c = g.command(Some(&out));
                c.args(["--format", format])
                    .stdout(stdout)
                    .stderr(stderr_to);
                let o = c.spawn().unwrap().wait_with_output().unwrap();
                assert_eq!(o.status.code(), Some(code), "{}", stderr(&o));
                assert!(!stderr(&o).contains("panic"));
                assert_eq!(
                    std::fs::read_to_string(&out).unwrap(),
                    g.last_record() + "\n"
                );
            }
        }
        assert_eq!(valid(&g.log), 4);
        // Another error than a reader that left: exit 2, and why it is not
        // to be logged again.
        let Ok(full) = std::fs::OpenOptions::new().write(true).open("/dev/full") else {
            continue;
        };
        let o = g.command(None).stdout(full).stderr(Stdio::piped()).spawn();
        let o = o.unwrap().wait_with_output().unwrap();
        assert_eq!(o.status.code(), Some(2));
        let e = stderr(&o);
        assert!(e.contains("the decision is logged as entry 4 of"), "{e}");
        assert_eq!(valid(&g.log), 5);
        let o = g.command(Some(Path::new("/dev/full"))).output().unwrap();
        assert_eq!(o.status.code(), Some(2));
        let e = stderr(&o);
        assert!(e.contains("the decision is logged as entry 5 of"), "{e}");
        assert_eq!(valid(&g.log), 6);
    }
}

// The place of the decision is whatever the user has made it, and holds the
// logged decision or none.
// @req(CP-76)
#[test]
fn a_decision_is_written_wherever_it_could_be() {
    let g = Gate::new(CheckVerdict::Pass);
    let dir = g.dir.path();
    let place = |name: &str| dir.join(name);
    std::fs::write(place("old.json"), "an older decision ".repeat(900)).unwrap();
    std::fs::write(place("short.json"), "x").unwrap();
    std::fs::write(place("read-only.json"), "x").unwrap();
    let mut mode = std::fs::metadata(place("read-only.json"))
        .unwrap()
        .permissions();
    mode.set_readonly(true);
    std::fs::set_permissions(place("read-only.json"), mode).unwrap();
    // On Windows such a file cannot be replaced.
    let mut names_ = vec!["new.json", "old.json", "short.json", "made/for/it.json"];
    if cfg!(unix) {
        names_.push("read-only.json");
    }
    #[cfg(unix)]
    {
        std::fs::write(place("target.json"), "an older decision ".repeat(900)).unwrap();
        std::os::unix::fs::symlink("target.json", place("link.json")).unwrap();
        std::os::unix::fs::symlink("not-yet.json", place("dangling.json")).unwrap();
        names_.extend(["link.json", "dangling.json"]);
    }
    for (n, name) in names_.iter().enumerate() {
        let o = g.command(Some(&place(name))).output().unwrap();
        assert_eq!(o.status.code(), Some(0), "{name}: {}", stderr(&o));
        assert_eq!(valid(&g.log), n + 1, "{name}");
        let written = std::fs::read_to_string(place(name)).unwrap();
        assert_eq!(written, g.last_record() + "\n", "{name}");
    }
    #[cfg(unix)]
    for (link, target) in [
        ("link.json", "target.json"),
        ("dangling.json", "not-yet.json"),
    ] {
        assert_eq!(std::fs::read_link(place(link)).unwrap(), Path::new(target));
        assert!(place(target).is_file());
    }
    // A directory cannot be written, which is found before anything is logged.
    let before = valid(&g.log);
    let o = g.command(Some(&place("made"))).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(valid(&g.log), before);
    assert!(place("made/for/it.json").is_file());
    // A log that is refused leaves neither the old decision nor the new one.
    std::fs::write(&g.log, "nonsense\n").unwrap();
    for name in names_ {
        let mut c = g.command(Some(&place(name)));
        // Refused when the decision is logged, not when the log is first read.
        std::fs::remove_file(&g.log).unwrap();
        std::fs::write(place("audit.jsonl.lock"), "1 elsewhere x -\n").unwrap();
        c.env("CODEPROOF_LOG_LOCK_WAIT_SECS", "0");
        let o = c.output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{name}: {}", stderr(&o));
        assert!(!g.log.exists());
        assert_eq!(
            std::fs::read_to_string(place(name)).unwrap_or_default(),
            "",
            "{name}"
        );
        std::fs::remove_file(place("audit.jsonl.lock")).unwrap();
        std::fs::write(&g.log, "").unwrap();
    }
    let left: Vec<String> = names(dir)
        .into_iter()
        .filter(|n| n.starts_with(".codeproof"))
        .collect();
    assert_eq!(left, [""; 0]);
}

// Gates that share a log and a place for the decision: it ends up with the
// decision that was logged last, never with parts of two.
// @req(CP-76)
#[test]
fn gates_that_share_a_decision_file_leave_the_last_decision() {
    let g = Gate::new(CheckVerdict::Pass);
    // The second is a link where there are links.
    let outs = ["d.json", "link.json"].map(|name| g.dir.path().join(name));
    #[cfg(unix)]
    std::os::unix::fs::symlink("target.json", &outs[1]).unwrap();
    for (n, out) in outs.iter().enumerate() {
        let gates: Vec<_> = (0..6)
            .map(|_| {
                let mut c = g.command(Some(out));
                c.stdout(Stdio::null()).stderr(Stdio::piped());
                c.spawn().unwrap()
            })
            .collect();
        for gate in gates {
            let o = gate.wait_with_output().unwrap();
            assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        }
        assert_eq!(valid(&g.log), 6 * (n + 1));
        let written = std::fs::read_to_string(out).unwrap();
        // A link's target is blank while another gate is about to log.
        assert_eq!(written, g.last_record() + "\n", "{}", out.display());
    }
}

// To learn what file a path means, a gate makes it for a moment. Another one
// that removes the older decision may take that away: that is no error.
// @req(CP-76)
#[test]
fn a_gate_does_not_fail_when_another_removes_its_file() {
    let g = Gate::new(CheckVerdict::Pass);
    let out = &g.dir.path().join("d.json");
    let over = std::sync::atomic::AtomicBool::new(false);
    let mut failed = Vec::new();
    std::thread::scope(|s| {
        s.spawn(|| {
            while !over.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = std::fs::remove_file(out);
            }
        });
        for _ in 0..25 {
            let o = g.command(Some(out)).output().unwrap();
            if o.status.code() != Some(0) {
                failed.push(stderr(&o));
            }
        }
        over.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    assert_eq!(failed, [""; 0]);
    assert_eq!(valid(&g.log), 25);
}

// Windows refuses to write a file that another process holds, or is removing.
// That passes, and is no error (elsewhere nobody can hold a file so).
// @req(CP-76)
#[test]
fn a_file_that_is_held_for_a_moment_is_written_when_it_is_let_go() {
    let dir = tempfile::tempdir().unwrap();
    let path = &dir.path().join("d.json");
    let held = || {
        std::fs::write(path, "older").unwrap();
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
        let file = options.open(path).unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            drop(file);
        })
    };
    let holder = held();
    codeproof::output::write_file(path, "new").unwrap();
    holder.join().unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "new");

    let holder = held();
    let prepared = codeproof::output::prepare(path, b"newer".to_vec()).unwrap();
    holder.join().unwrap();
    prepared.put().unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "newer");

    let holder = held();
    assert!(codeproof::output::empty_older(path).unwrap());
    holder.join().unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "");
}

/// The report on a project with one requirement.
fn a_report() -> codeproof::model::VerificationReport {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.py"), "x = 1\n").unwrap();
    std::fs::write(
        dir.path().join("codeproof.toml"),
        "[project]\nname = \"p\"\n[[requirements]]\nid = \"R-1\"\ntitle = \"one\"\nfiles = [\"a.py\"]\n",
    )
    .unwrap();
    let mut opts = codeproof::verifier::VerifyOptions::for_path(dir.path().to_path_buf());
    opts.run_tests = false;
    opts.run_mutation = false;
    opts.write_artifact = false;
    codeproof::verifier::verify_project(&opts).unwrap()
}

// "contracts 1/1" counted the contracts that ran, also one that failed.
// @req(CP-76)
#[test]
fn the_evidence_line_says_how_many_contracts_passed() {
    use codeproof::model::ContractOutcome::{self, Error, Failed, Passed, Skipped};
    let mut report = a_report();
    let mut line = |outcomes: &[ContractOutcome]| {
        report.contract_results = outcomes
            .iter()
            .map(|outcome| codeproof::model::ContractResult {
                name: "c".into(),
                requirement_id: "R-1".into(),
                target: "http://localhost/".into(),
                outcome: *outcome,
                status_code: None,
                duration_ms: 0,
                message: String::new(),
            })
            .collect();
        codeproof::report::evidence_summary(&report)
    };
    for (outcomes, said) in [
        (&[Passed][..], " · contracts: 1/1 passed"),
        (&[Failed], " · contracts: 0/1 passed, 1 failed"),
        (
            &[Passed, Failed, Error, Skipped, Skipped],
            " · contracts: 1/5 passed, 1 failed, 1 with an error, 2 not run",
        ),
    ] {
        let line = line(outcomes);
        assert!(line.ends_with(said), "{line}");
    }
    assert!(!line(&[]).contains("contracts"));
}

// A requirement that nobody had tested and that fails now was listed as
// improved.
// @req(CP-76)
#[test]
fn a_requirement_that_fails_now_is_not_improved() {
    use codeproof::model::EvidenceStatus::{
        self, Failed, Inconclusive, NotApplicable, NotTested, Verified, Weak,
    };
    let report = a_report();
    let with = |status: EvidenceStatus| {
        let mut r = report.clone();
        r.requirements[0].status = status;
        r
    };
    for (from, to, listed) in [
        (NotTested, Failed, "regressed"),
        (Inconclusive, Failed, "regressed"),
        (Weak, Failed, "regressed"),
        (Verified, Failed, "regressed"),
        (NotApplicable, Failed, "regressed"),
        (Failed, NotTested, "regressed"),
        (Failed, Inconclusive, "regressed"),
        (Verified, Weak, "regressed"),
        (Failed, Failed, ""),
        (NotTested, Inconclusive, ""),
        (Failed, Weak, "improved"),
        (Failed, Verified, "improved"),
        (NotTested, Weak, "improved"),
        (Inconclusive, Verified, "improved"),
    ] {
        let diff = codeproof::compare::compare_reports(&with(from), &with(to));
        let what = format!("{} -> {}", from.label(), to.label());
        assert_eq!(
            diff.regressed_requirements.len(),
            usize::from(listed == "regressed"),
            "{what}"
        );
        assert_eq!(
            diff.improved_requirements.len(),
            usize::from(listed == "improved"),
            "{what}"
        );
        assert!(diff.has_regressions || listed != "regressed", "{what}");
    }
}

// The two exceptions that docs/EXIT_CODES.md names: a server whose client has
// gone has not answered, and help is not a result.
// @req(CP-76)
#[test]
fn a_server_whose_client_has_gone_fails_and_help_does_not() {
    let request = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let framed = format!("Content-Length: {}\r\n\r\n{request}", request.len());
    for (server, input) in [
        ("api", format!("{request}\n")),
        ("mcp", format!("{request}\n")),
        ("lsp", framed),
    ] {
        let mut c = codeproof();
        c.arg(server).stdin(Stdio::piped()).stdout(unread());
        let mut child = c.stderr(Stdio::piped()).spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let o = child.wait_with_output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{server}: {}", stderr(&o));
    }
    for flag in ["--help", "--version"] {
        let mut c = codeproof();
        c.arg(flag).stdout(unread()).stderr(Stdio::null());
        assert_eq!(c.status().unwrap().code(), Some(0), "{flag}");
    }
}

// An empty file is what a gate leaves that did not log its decision. Nobody
// takes it for one.
// @req(CP-76)
#[test]
fn an_empty_file_is_no_decision() {
    let g = Gate::new(CheckVerdict::Pass);
    let dir = g.dir.path();
    let good = dir.join("good.json");
    assert!(g.command(Some(&good)).status().unwrap().success());
    std::fs::write(dir.join("empty.json"), "").unwrap();
    std::fs::write(dir.join("key.pem"), PUBLIC).unwrap();
    for (command, expected) in [
        (&["check-decision", "DECISION"][..], 0),
        (
            &[
                "audit", "append", "a.jsonl", "--kind", "decision", "DECISION",
            ],
            0,
        ),
        (
            &[
                "export",
                "intelos",
                "--decision",
                "DECISION",
                "--subject",
                "release:svc@1",
            ],
            0,
        ),
        (
            &[
                "remediation",
                "--original",
                "DECISION",
                "--fresh",
                "good.json",
            ],
            1,
        ),
        (
            &[
                "remediation",
                "--original",
                "good.json",
                "--fresh",
                "DECISION",
            ],
            1,
        ),
    ] {
        for (file, expected) in [("good.json", expected), ("empty.json", 2)] {
            let mut c = codeproof();
            c.current_dir(dir)
                .args(command.iter().map(|a| a.replace("DECISION", file)));
            if command[0] == "remediation" {
                c.args(["--gate-key", "key.pem", "--proposer-key", "key.pem"]);
            }
            let o = c.output().unwrap();
            let case = format!("{command:?} {file}: {}", stderr(&o));
            assert_eq!(o.status.code(), Some(expected), "{case}");
        }
    }
    // Nor for evidence.
    let mut c = g.command(None);
    let o = c.args(["--report", "../empty.json"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
}

// `--decision-out` with the name of a file that the gate was to read
// destroyed that, a private key even before it had signed.
// @req(CP-76)
#[test]
fn no_file_that_the_gate_reads_is_overwritten() {
    let g = Gate::new(CheckVerdict::Pass);
    let dir = g.dir.path();
    let at = |name: &str| dir.join(name);
    let keygen = codeproof()
        .args(["keygen", "--out-dir"])
        .arg(dir)
        .output()
        .unwrap();
    if !keygen.status.success() {
        eprintln!("not tested: no openssl");
        return;
    }
    let key = "codeproof-ed25519.pem";
    let public = "codeproof-ed25519.pub.pem";
    std::fs::create_dir(at("sub")).unwrap();
    std::fs::copy(at(public), at("other.pub.pem")).unwrap();
    std::fs::write(at("revoked.txt"), "# none\n").unwrap();
    std::fs::write(at("changed.txt"), "src/a.rs\n").unwrap();
    std::fs::write(
        at("keys.toml"),
        "[[key]]\npublic_key = \"other.pub.pem\"\nroles = [\"decision\", \"evidence\"]\n",
    )
    .unwrap();
    std::fs::hard_link(at("p.toml"), at("hard.toml")).unwrap();
    let mut outs = vec![
        ("p.toml", "--policy"),
        ("./sub/../p.toml", "--policy"),
        ("hard.toml", "--policy"),
        ("r.json", "--report"),
        (key, "--sign-key"),
        (public, "--evidence-key"),
        ("revoked.txt", "--revoked"),
        ("changed.txt", "--changed-files"),
        ("keys.toml", "--keyring"),
        ("other.pub.pem", "keyring key"),
    ];
    if cfg!(unix) {
        outs.push(("link.toml", "--policy"));
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink("p.toml", at("link.toml")).unwrap();
    let gate = |out: &str, log: bool| {
        let mut c = codeproof();
        c.current_dir(dir.join("repo"))
            .args(["gate", "--policy", "../p.toml", "--report", "../r.json"])
            .args(["--repo", ".", "--revoked", "../revoked.txt"])
            .args(["--changed-files", "../changed.txt"])
            .args(["--keyring", "../keys.toml", "--sign-key"])
            .arg(format!("../{key}"))
            .arg("--evidence-key")
            .arg(format!("../{public}"))
            .arg("--decision-out")
            .arg(format!("../{out}"));
        if log {
            c.args(["--log", "../audit.jsonl"]);
        }
        c.output().unwrap()
    };
    let all = |dir: &Path| {
        let files = names(dir).into_iter();
        let held = files.map(|n| (std::fs::read(dir.join(&n)).ok(), n));
        held.collect::<Vec<_>>()
    };
    let before = all(dir);
    for (out, option) in outs {
        for log in [false, true] {
            let o = gate(out, log);
            let e = stderr(&o);
            assert_eq!(o.status.code(), Some(2), "{out}: {e}");
            assert!(e.contains(option), "{out}: {e}");
            assert!(e.contains("would be overwritten"), "{out}: {e}");
            assert!(all(dir) == before, "{out} {log}");
        }
    }
    // Any other file is the user's to overwrite.
    std::fs::write(at("d.json"), "an older decision").unwrap();
    let o = gate("d.json", true);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(
        std::fs::read_to_string(at("d.json")).unwrap(),
        g.last_record() + "\n"
    );
    // Other commands do not write over what says whom to trust, and still
    // replace a report by one that is made from it.
    let run = |args: &[&str]| codeproof().current_dir(dir).args(args).output().unwrap();
    let checkpoint = ["audit", "checkpoint", "audit.jsonl", "--sign-key", key];
    let before = all(dir);
    for out in [key, "audit.jsonl"] {
        let o = run(&[&checkpoint[..], &["--output", out]].concat());
        assert_eq!(o.status.code(), Some(2), "{out}: {}", stderr(&o));
        assert!(all(dir) == before, "{out}");
    }
    let o = run(&[&checkpoint[..], &["--output", "cp.json"]].concat());
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    for args in [
        &["seal", "r.json", "--sign-key", key, "--output", "r.json"][..],
        &["evidence", "--from", "r.json", "--output", "r.json"],
    ] {
        let o = run(args);
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}", stderr(&o));
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use codeproof::output;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::time::{Duration, Instant};

    /// Has `c` run with a file-size limit, and with `action` for the signal
    /// of the one who exceeds it.
    fn limit(c: &mut Command, bytes: usize, action: libc::sighandler_t) {
        // SAFETY: both calls are async-signal-safe and touch nothing shared.
        unsafe {
            c.pre_exec(move || {
                libc::signal(libc::SIGXFSZ, action);
                let r = libc::rlimit {
                    rlim_cur: bytes as libc::rlim_t,
                    rlim_max: bytes as libc::rlim_t,
                };
                match libc::setrlimit(libc::RLIMIT_FSIZE, &r) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                }
            });
        }
    }

    // A file-size limit ended the writer with a signal, half an entry stayed,
    // and nobody could append any more.
    // @req(CP-76)
    #[test]
    fn a_file_size_limit_is_an_error_like_a_full_disk() {
        for action in [libc::SIG_DFL, libc::SIG_IGN] {
            let (dir, log) = small_log();
            let before = std::fs::read(&log).unwrap();
            let record = dir.path().join("r.json");
            // Larger alone than the limit: macOS may measure an append from
            // the start of the opened file.
            std::fs::write(&record, format!("{{\"n\":\"{}\"}}", "9".repeat(8192))).unwrap();
            let append = || {
                let mut c = codeproof();
                c.args(["audit", "append", "--kind", "policy"])
                    .args([&log, &record]);
                c
            };
            let mut c = append();
            limit(&mut c, before.len() + 100, action);
            let o = c.output().unwrap();
            assert_eq!(o.status.code(), Some(2), "{:?}: {}", o.status, stderr(&o));
            assert!(stderr(&o).contains("was not logged"), "{}", stderr(&o));
            assert_eq!(std::fs::read(&log).unwrap(), before);
            assert_eq!(names(dir.path()), ["audit.jsonl", "r.json"]);
            assert_eq!(append().status().unwrap().code(), Some(0));
            assert_eq!(valid(&log), 3);
        }
    }

    // The gate exited 2 with its decision in the log when there was no room
    // for `--decision-out`, and left it empty. Now either both are written or
    // neither is, and an older decision is gone.
    // @req(CP-76)
    #[test]
    fn a_gate_without_room_logs_nothing_and_leaves_no_decision() {
        let g = Gate::new(CheckVerdict::Pass);
        let out = g.dir.path().join("d.json");
        let link = g.dir.path().join("link.json");
        std::os::unix::fs::symlink("target.json", &link).unwrap();
        assert!(g.command(Some(&out)).status().unwrap().success());
        let decision = std::fs::metadata(&out).unwrap().len() as usize;
        let entry = std::fs::metadata(&g.log).unwrap().len() as usize;
        assert!(entry > decision + 200);
        // No room for the decision; or for it, but not for the entry.
        for bytes in [decision - 100, decision + 100] {
            for to in [&out, &link] {
                std::fs::write(to, "an older decision").unwrap();
                let _ = std::fs::remove_file(&g.log);
                let mut c = g.command(Some(to));
                limit(&mut c, bytes, libc::SIG_DFL);
                let o = c.output().unwrap();
                assert_eq!(o.status.code(), Some(2), "{:?}: {}", o.status, stderr(&o));
                let e = stderr(&o);
                assert!(e.contains("was not logged"), "{e}");
                assert_eq!(std::fs::read(&g.log).unwrap_or_default(), b"");
                assert_eq!(std::fs::read(to).unwrap_or_default(), b"");
                let left = names(g.dir.path()).into_iter();
                assert_eq!(left.filter(|n| n.starts_with(".codeproof")).count(), 0);
            }
        }
    }

    // An ignored signal would be ignored by the programs CodeProof starts as
    // well: a test under a limit would not end where it should.
    // @req(CP-76)
    #[test]
    fn programs_that_codeproof_starts_have_the_default_action() {
        for (action, ends) in [(libc::SIG_DFL, true), (libc::SIG_IGN, false)] {
            let dir = tempfile::tempdir().unwrap();
            let heard = dir.path().join("heard");
            std::fs::write(dir.path().join("a.py"), "x = 1\n").unwrap();
            std::fs::write(
                dir.path().join("codeproof.toml"),
                "[project]\nname = \"p\"\ntest_command = \"sh -c 'kill -XFSZ $$; echo on > heard'\"\n",
            )
            .unwrap();
            let mut c = codeproof();
            c.arg("verify").arg(dir.path()).arg("--no-artifact");
            // SAFETY: async-signal-safe.
            unsafe {
                c.pre_exec(move || {
                    libc::signal(libc::SIGXFSZ, action);
                    Ok(())
                });
            }
            let o = c.output().unwrap();
            assert_ne!(o.status.code(), Some(2), "{}", stderr(&o));
            assert_eq!(!heard.exists(), ends);
        }
    }

    // Ctrl-C, or the end of a job, while a large entry was being written left
    // half of it.
    // @req(CP-76)
    #[test]
    fn an_interrupt_leaves_a_whole_entry_or_none() {
        let (dir, log) = small_log();
        let record = dir.path().join("r.json");
        std::fs::write(&record, format!("\"{}\"", "9".repeat(6_000_000))).unwrap();
        for signals in [
            &[libc::SIGTERM][..],
            &[libc::SIGINT],
            &[libc::SIGHUP],
            &[libc::SIGINT, libc::SIGINT],
            &[libc::SIGINT, libc::SIGTERM, libc::SIGTERM],
        ] {
            let before = std::fs::metadata(&log).unwrap().len();
            let entries = valid(&log);
            let mut c = codeproof();
            c.args(["audit", "append", "--kind", "policy"])
                .args([&log, &record]);
            c.stdout(Stdio::null()).stderr(Stdio::piped());
            // SAFETY: async-signal-safe. The test may run where some of the
            // signals are ignored.
            unsafe {
                c.pre_exec(|| {
                    for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                        libc::signal(s, libc::SIG_DFL);
                    }
                    Ok(())
                });
            }
            let mut child = c.spawn().unwrap();
            while std::fs::metadata(&log).unwrap().len() == before
                && child.try_wait().unwrap().is_none()
            {}
            for s in signals {
                // SAFETY: a signal to a child that has not been waited for.
                unsafe { libc::kill(child.id() as libc::pid_t, *s) };
            }
            let o = child.wait_with_output().unwrap();
            let now = valid(&log);
            assert_eq!(std::fs::read(&log).unwrap().last(), Some(&b'\n'));
            // Ended by the first signal, or at once by a second one that came
            // when the entry was whole (the system delivers them in any
            // order), or over before any.
            match o.status.signal() {
                None => {
                    let code = o.status.code().unwrap();
                    let later = signals.len() > 1 && signals.contains(&(code - 128));
                    assert!(code == 0 || later, "{code} after {signals:?}");
                }
                Some(s) => assert!(signals.contains(&s), "{s}"),
            }
            assert_eq!(now, entries + 1, "{}", stderr(&o));
            assert!(!dir.path().join("audit.jsonl.lock").exists() || o.status.signal().is_some());
            // The next record is small: the log would grow too large.
            std::fs::write(&log, "").unwrap();
            translog::append(&log, "policy", b"{}").unwrap();
        }
    }

    /// A gate that waits for the log, which another writer holds until the
    /// file `audit.jsonl.lock` is gone.
    fn waiting(g: &Gate, out: &Path) -> std::process::Child {
        waiting_as(g, g.command(Some(out)))
    }

    fn waiting_as(g: &Gate, mut c: Command) -> std::process::Child {
        std::fs::write(g.dir.path().join("audit.jsonl.lock"), "1 elsewhere x -\n").unwrap();
        // Its policy is a pipe: it has begun once somebody reads that.
        let policy = g.dir.path().join("p.toml");
        let text = std::fs::read(&policy).unwrap();
        std::fs::remove_file(&policy).unwrap();
        let made = Command::new("mkfifo").arg(&policy).status().unwrap();
        assert!(made.success());
        c.stdout(Stdio::null()).stderr(Stdio::piped());
        // SAFETY: async-signal-safe.
        unsafe {
            c.pre_exec(|| {
                libc::signal(libc::SIGTERM, libc::SIG_DFL);
                Ok(())
            });
        }
        let gate = c.spawn().unwrap();
        std::fs::write(&policy, &text).unwrap();
        std::fs::remove_file(&policy).unwrap();
        std::fs::write(&policy, &text).unwrap();
        std::thread::sleep(Duration::from_millis(700));
        gate
    }

    // A writer that only waits is not held up by any of this.
    // @req(CP-76)
    #[test]
    fn an_interrupt_ends_a_waiting_gate_at_once() {
        let g = Gate::new(CheckVerdict::Pass);
        let out = g.dir.path().join("d.json");
        std::fs::write(&out, "an older decision").unwrap();
        let lock = g.dir.path().join("audit.jsonl.lock");
        std::fs::write(&lock, "1 elsewhere x -\n").unwrap();
        let mut c = g.command(Some(&out));
        // SAFETY: async-signal-safe.
        unsafe {
            c.pre_exec(|| {
                libc::signal(libc::SIGTERM, libc::SIG_DFL);
                Ok(())
            });
        }
        let mut gate = c.spawn().unwrap();
        let start = Instant::now();
        while std::fs::read(&out).unwrap() != b"" && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(300));
        assert!(gate.try_wait().unwrap().is_none());
        let signalled = Instant::now();
        // SAFETY: a signal to a child that has not been waited for.
        unsafe { libc::kill(gate.id() as libc::pid_t, libc::SIGTERM) };
        assert_eq!(gate.wait().unwrap().signal(), Some(libc::SIGTERM));
        assert!(signalled.elapsed() < Duration::from_secs(4));
        // Neither the decision nor the file it was prepared in.
        assert_eq!(
            names(g.dir.path()),
            ["audit.jsonl.lock", "d.json", "p.toml", "r.json", "repo"]
        );
        assert_eq!(std::fs::read(&out).unwrap(), b"");
    }

    // What a gate leaves that decided and did not log it: nothing, not the
    // ACCEPT of an earlier run. It had left that for as long as it waited.
    // @req(CP-76)
    #[test]
    fn a_gate_that_ends_while_it_waits_leaves_no_older_decision() {
        for end in [Some(libc::SIGTERM), Some(libc::SIGKILL), None] {
            for mounted in [false, true] {
                let g = Gate::new(CheckVerdict::Pass);
                let place = |name: &str| g.dir.path().join(name);
                std::os::unix::fs::symlink("target.json", place("link.json")).unwrap();
                let outs = ["d.json", "link.json"];
                for name in outs.into_iter().take(if mounted { 1 } else { 2 }) {
                    let out = &place(name);
                    assert!(g.command(Some(out)).status().unwrap().success());
                    // Where a mount is, the decision is in the file mounted.
                    let mut held = out.clone();
                    let mut c = g.command(Some(out));
                    if mounted {
                        held = place("mounted.json");
                        std::fs::rename(out, &held).unwrap();
                        std::fs::write(out, "").unwrap();
                        if !mount(&mut c, &held, out) {
                            eprintln!("not tested: mounts are not allowed here");
                            continue;
                        }
                    }
                    assert!(std::fs::read_to_string(&held).unwrap().contains("accept"));
                    if end.is_none() {
                        c.env("CODEPROOF_LOG_LOCK_WAIT_SECS", "1");
                    }
                    let mut gate = waiting_as(&g, c);
                    if let Some(signal) = end {
                        assert!(gate.try_wait().unwrap().is_none());
                        // SAFETY: a signal to a child that has not been
                        // waited for.
                        unsafe { libc::kill(gate.id() as libc::pid_t, signal) };
                    }
                    let o = gate.wait_with_output().unwrap();
                    let case = format!("{end:?} {name} {mounted}: {}", stderr(&o));
                    assert_eq!(o.status.signal(), end, "{case}");
                    if end.is_none() {
                        assert_eq!(o.status.code(), Some(2), "{case}");
                        assert!(stderr(&o).contains("an older decision at"), "{case}");
                    }
                    assert_eq!(std::fs::read(&held).unwrap_or_default(), b"", "{case}");
                    std::fs::remove_file(place("audit.jsonl.lock")).unwrap();
                }
                let left = names(g.dir.path()).into_iter();
                assert_eq!(left.filter(|n| n.starts_with(".codeproof")).count(), 0);
            }
        }
    }

    /// Has `c` see `from` mounted at `to`, if this user may do that: in a
    /// name space of its own.
    #[cfg(target_os = "linux")]
    fn mount(c: &mut Command, from: &Path, to: &Path) -> bool {
        use std::os::unix::ffi::OsStrExt;
        let [from, to] =
            [from, to].map(|p| std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap());
        let may = |c: &mut Command| {
            let (from, to) = (from.clone(), to.clone());
            // SAFETY: only system calls, with strings made before the fork.
            unsafe {
                c.pre_exec(move || {
                    let none = std::ptr::null();
                    let private = libc::MS_REC | libc::MS_PRIVATE;
                    if libc::unshare(libc::CLONE_NEWNS) != 0
                        && libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS) != 0
                        || libc::mount(none, c"/".as_ptr(), none, private, none.cast()) != 0
                        || libc::mount(from.as_ptr(), to.as_ptr(), none, libc::MS_BIND, none.cast())
                            != 0
                    {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        };
        let mut probe = Command::new("true");
        may(&mut probe);
        let allowed = probe.status().is_ok_and(|s| s.success());
        if allowed {
            may(c);
        }
        allowed
    }

    #[cfg(not(target_os = "linux"))]
    fn mount(_: &mut Command, _: &Path, _: &Path) -> bool {
        false
    }

    /// A signer that can say its public key, but not sign.
    fn signer(g: &Gate) -> String {
        use std::os::unix::fs::PermissionsExt;
        let signer = g.dir.path().join("signer.sh");
        std::fs::write(
            &signer,
            format!("#!/bin/sh\ncat >/dev/null\n[ \"$1\" = sign ] && exit 1\ncat <<E\n{PUBLIC}E\n"),
        )
        .unwrap();
        std::fs::set_permissions(&signer, std::fs::Permissions::from_mode(0o755)).unwrap();
        format!("command:{}", signer.display())
    }

    // The same for a gate whose key does not sign, and what is not to be
    // touched: a gate that never came to decide, and one that logs keeps the
    // mode of the file.
    // @req(CP-76)
    #[test]
    fn only_a_gate_that_decided_removes_the_older_decision() {
        use std::os::unix::fs::PermissionsExt;
        let g = Gate::new(CheckVerdict::Pass);
        let out = g.dir.path().join("d.json");
        std::fs::write(&out, "an older decision").unwrap();
        std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o640)).unwrap();
        let mut c = g.command(Some(&out));
        let o = c.args(["--report", "../missing.json"]).output().unwrap();
        assert_eq!(o.status.code(), Some(2));
        assert_eq!(std::fs::read(&out).unwrap(), b"an older decision");
        assert!(g.command(Some(&out)).status().unwrap().success());
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            g.last_record() + "\n"
        );
        let mode = std::fs::metadata(&out).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        let mut c = g.command(Some(&out));
        c.arg("--sign-key").arg(signer(&g));
        let o = c.output().unwrap();
        assert_eq!(o.status.code(), Some(2));
        assert!(stderr(&o).contains("d.json was removed"), "{}", stderr(&o));
        assert_eq!(std::fs::read(&out).unwrap(), b"");
        let mode = std::fs::metadata(&out).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        assert_eq!(valid(&g.log), 1);
    }

    /// The writing end of a pipe that is full, and the one who does not read.
    fn full() -> (std::io::PipeReader, std::io::PipeWriter) {
        use std::os::fd::AsRawFd;
        let (reader, mut writer) = std::io::pipe().unwrap();
        let fd = writer.as_raw_fd();
        // SAFETY: changes the flags of a descriptor that is open.
        let flags = |f: libc::c_int| unsafe { libc::fcntl(fd, libc::F_SETFL, f) };
        assert_eq!(flags(libc::O_NONBLOCK), 0);
        for size in [4096, 1] {
            while writer.write(&vec![b'.'; size]).is_ok() {}
        }
        assert_eq!(flags(0), 0);
        (reader, writer)
    }

    // An interrupt waited for as long as nobody read standard error: the line
    // that tells of the entry was written under the hold, and the one who
    // ends the command had something to say as well. And an append whose
    // standard output nobody read was said to have been interrupted while the
    // entry was being written, which was whole.
    // @req(CP-76)
    #[test]
    fn an_interrupt_needs_nobody_to_read() {
        for (gate, out_full, err_full) in [
            (true, false, true),
            (true, true, true),
            (true, true, false),
            (false, true, false),
            (false, true, true),
        ] {
            let g = Gate::new(CheckVerdict::Pass);
            let out = g.dir.path().join("d.json");
            let mut c = if gate {
                g.command(Some(&out))
            } else {
                let mut c = codeproof();
                c.args(["audit", "append", "--kind", "policy"])
                    .args([&g.log, &g.dir.path().join("r.json")]);
                c
            };
            let (_reader, writer) = full();
            c.stdout(Stdio::null()).stderr(Stdio::piped());
            if out_full {
                c.stdout(writer.try_clone().unwrap());
            }
            if err_full {
                c.stderr(writer.try_clone().unwrap());
            }
            // SAFETY: async-signal-safe.
            unsafe {
                c.pre_exec(|| {
                    libc::signal(libc::SIGTERM, libc::SIG_DFL);
                    Ok(())
                });
            }
            let mut child = c.spawn().unwrap();
            let start = Instant::now();
            while std::fs::read(&g.log).unwrap_or_default().last() != Some(&b'\n') {
                assert!(start.elapsed() < Duration::from_secs(20));
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(400));
            assert!(child.try_wait().unwrap().is_none());
            let signalled = Instant::now();
            // SAFETY: a signal to a child that has not been waited for.
            unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
            while child.try_wait().unwrap().is_none() && signalled.elapsed().as_secs() < 8 {
                std::thread::sleep(Duration::from_millis(5));
            }
            let took = signalled.elapsed();
            let _ = child.kill();
            let o = child.wait_with_output().unwrap();
            let case = format!("{gate} {out_full} {err_full}: {took:?} {}", stderr(&o));
            assert_eq!(o.status.signal(), Some(libc::SIGTERM), "{case}");
            assert!(took < Duration::from_secs(4), "{case}");
            assert_eq!(valid(&g.log), 1, "{case}");
            if !err_full {
                let said = "interrupted: the record is in the log, as entry 0 of ";
                assert!(stderr(&o).contains(said), "{case}");
                assert!(!stderr(&o).contains("may be"), "{case}");
            }
            if gate {
                let written = std::fs::read_to_string(&out).unwrap();
                assert_eq!(written, g.last_record() + "\n", "{case}");
            }
        }
    }

    const HANGS: &str = "CODEPROOF_TEST_HANGS";

    // The same for a disk that never answers. What is said is what is true
    // then. This test runs itself: there is no such disk to be had.
    // @req(CP-76)
    #[test]
    fn an_interrupt_does_not_wait_for_a_disk_that_hangs() {
        fn hang() {
            println!("hangs");
            std::thread::sleep(Duration::from_secs(60));
        }
        if let Ok(what) = std::env::var(HANGS) {
            codeproof::interrupt::install();
            let mut disk = Disk::REAL;
            if what == "write" {
                disk.write = |_, _| {
                    hang();
                    Ok(())
                };
            }
            let log = std::env::var("CODEPROOF_TEST_LOG").unwrap();
            let ready = |_: &[translog::Entry]| Ok(());
            let _ = translog::append_then(&disk, log.as_ref(), "policy", b"{}", ready, |_, ()| {
                hang();
            });
            return;
        }
        let run = |what: &str| {
            use std::io::BufRead;
            let (dir, log) = small_log();
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.args(["--exact", "--nocapture", "--test-threads=1"])
                .arg("unix::an_interrupt_does_not_wait_for_a_disk_that_hangs")
                .env(HANGS, what)
                .env("CODEPROOF_TEST_LOG", &log)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            // SAFETY: async-signal-safe.
            unsafe {
                c.pre_exec(|| {
                    libc::signal(libc::SIGTERM, libc::SIG_DFL);
                    Ok(())
                });
            }
            let mut child = c.spawn().unwrap();
            let lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
            let mut lines = lines.map(Result::unwrap);
            assert!(lines.any(|l| l.ends_with("hangs")));
            let signalled = Instant::now();
            // SAFETY: a signal to a child that has not been waited for.
            unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
            let o = child.wait_with_output().unwrap();
            assert_eq!(o.status.signal(), Some(libc::SIGTERM), "{}", stderr(&o));
            assert!(signalled.elapsed() < Duration::from_secs(20));
            let entries = valid(&log);
            drop(dir);
            (entries, stderr(&o))
        };
        std::thread::scope(|s| {
            let then = s.spawn(|| run("then"));
            let (entries, e) = run("write");
            assert_eq!(entries, 2);
            assert!(
                e.contains("while entry 2 of ") && e.contains("may be there"),
                "{e}"
            );
            let (entries, e) = then.join().unwrap();
            assert_eq!(entries, 3);
            assert!(e.contains("the record is in the log, as entry 2"), "{e}");
            assert!(e.contains("after that may be missing"), "{e}");
        });
    }

    /// The mode and the owner.
    fn like(path: &Path) -> (u32, u32) {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(path).unwrap();
        (m.mode() & 0o777, m.uid())
    }

    // The older decision was removed, and only the gate that had removed it
    // knew its mode and owner: if that one was killed, or another was faster,
    // everybody could read what had been for its owner alone.
    // @req(CP-76)
    #[test]
    fn whoever_writes_the_next_decision_it_has_the_mode_of_the_last() {
        use std::os::unix::fs::PermissionsExt;
        let private = |g: &Gate| {
            let out = g.dir.path().join("d.json");
            std::fs::write(&out, "an older decision").unwrap();
            std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o600)).unwrap();
            // As root also the owner.
            let _ = std::os::unix::fs::chown(&out, Some(7), Some(7));
            (like(&out), out)
        };
        // Gates at the same time.
        for _ in 0..6 {
            let g = Gate::new(CheckVerdict::Pass);
            let (before, out) = private(&g);
            let gates: Vec<_> = (0..4)
                .map(|_| {
                    let mut c = g.command(Some(&out));
                    c.stdout(Stdio::null()).stderr(Stdio::null());
                    c.spawn().unwrap()
                })
                .collect();
            for mut gate in gates {
                assert_eq!(gate.wait().unwrap().code(), Some(0));
            }
            assert_eq!(like(&out), before);
            let written = std::fs::read_to_string(&out).unwrap();
            assert_eq!(written, g.last_record() + "\n");
        }
        // One that is killed or refused while it waits, and the next.
        for killed in [true, false] {
            let g = Gate::new(CheckVerdict::Pass);
            let (before, out) = private(&g);
            let other = g.dir.path().join("other-name.json");
            std::fs::hard_link(&out, &other).unwrap();
            let mut c = g.command(Some(&out));
            if !killed {
                c.env("CODEPROOF_LOG_LOCK_WAIT_SECS", "1");
            }
            let mut gate = waiting_as(&g, c);
            if killed {
                gate.kill().unwrap();
            }
            gate.wait().unwrap();
            assert_eq!(std::fs::read(&out).unwrap(), b"");
            assert_eq!(like(&out), before);
            // Only this name was given.
            assert_eq!(std::fs::read(&other).unwrap(), b"an older decision");
            std::fs::remove_file(g.dir.path().join("audit.jsonl.lock")).unwrap();
            assert!(g.command(Some(&out)).status().unwrap().success());
            assert_eq!(like(&out), before);
        }
        // Where nothing was, nothing is left.
        let g = Gate::new(CheckVerdict::Pass);
        let out = g.dir.path().join("d.json");
        let mut c = g.command(Some(&out));
        c.env("CODEPROOF_LOG_LOCK_WAIT_SECS", "1");
        assert_eq!(waiting_as(&g, c).wait().unwrap().code(), Some(2));
        assert!(!out.exists());
    }

    // The same rule without a log: a gate that had decided and could not sign
    // left the ACCEPT of an earlier run.
    // @req(CP-76)
    #[test]
    fn a_gate_without_a_log_that_decided_leaves_no_older_decision() {
        let g = Gate::new(CheckVerdict::Fail);
        let out = g.dir.path().join("d.json");
        let gate = |more: &[&str]| {
            let mut c = codeproof();
            c.current_dir(g.dir.path().join("repo"))
                .args(["gate", "--policy", "../p.toml", "--report", "../r.json"])
                .args(["--repo", ".", "--decision-out", "../d.json"])
                .args(more);
            std::fs::write(&out, "an older decision").unwrap();
            c.output().unwrap()
        };
        let o = gate(&["--sign-key", &signer(&g)]);
        assert_eq!(o.status.code(), Some(2));
        assert!(stderr(&o).contains("d.json was removed"), "{}", stderr(&o));
        assert_eq!(std::fs::read(&out).unwrap(), b"");
        // One that has not decided leaves it, and one that writes says nothing.
        let o = gate(&["--report", "../missing.json"]);
        assert_eq!(o.status.code(), Some(2));
        assert_eq!(std::fs::read(&out).unwrap(), b"an older decision");
        let o = gate(&[]);
        assert_eq!(o.status.code(), Some(1));
        assert!(!stderr(&o).contains("was removed"), "{}", stderr(&o));
        assert!(std::fs::read_to_string(&out).unwrap().contains("block"));
        // Without room there is nothing, not a part, also behind a link.
        std::fs::remove_file(&out).unwrap();
        std::os::unix::fs::symlink("target.json", &out).unwrap();
        let mut c = codeproof();
        c.current_dir(g.dir.path().join("repo"))
            .args(["gate", "--policy", "../p.toml", "--report", "../r.json"])
            .args(["--repo", ".", "--decision-out", "../d.json"]);
        std::fs::write(&out, "an older decision").unwrap();
        limit(&mut c, 500, libc::SIG_DFL);
        let o = c.output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
        assert!(stderr(&o).contains("d.json was removed"), "{}", stderr(&o));
        assert_eq!(std::fs::read(&out).unwrap(), b"");
    }

    /// What somebody does to the place of a decision.
    type Change = fn(&Path);
    /// A directory `out` with a file, a link `link.json` to that file, and
    /// whether the change leaves the path of one or the other a place where a
    /// file can be. One at `out/d.json` always finds its directory made.
    const CHANGES: [(&str, Change, [bool; 2]); 7] = [
        ("nothing", |_| {}, [true, true]),
        (
            "the file is moved away",
            // It may be gone already.
            |d| std::fs::rename(d.join("out/d.json"), d.join("out/old.json")).unwrap_or(()),
            [true, true],
        ),
        (
            "its directory is moved away",
            |d| std::fs::rename(d.join("out"), d.join("away")).unwrap(),
            [true, false],
        ),
        (
            "its directory is removed",
            |d| std::fs::remove_dir_all(d.join("out")).unwrap(),
            [true, false],
        ),
        (
            "the link is turned",
            |d| {
                std::fs::remove_file(d.join("link.json")).unwrap();
                std::os::unix::fs::symlink("other.json", d.join("link.json")).unwrap();
            },
            [true, true],
        ),
        (
            "the file is replaced",
            |d| {
                std::fs::write(d.join("out/new"), "another").unwrap();
                std::fs::rename(d.join("out/new"), d.join("out/d.json")).unwrap();
            },
            [true, true],
        ),
        (
            "a directory takes its place",
            |d| {
                let _ = std::fs::remove_file(d.join("out/d.json"));
                std::fs::create_dir(d.join("out/d.json")).unwrap();
            },
            [false, false],
        ),
    ];

    fn a_place(dir: &Path) -> [PathBuf; 2] {
        std::fs::create_dir(dir.join("out")).unwrap();
        std::fs::write(dir.join("out/d.json"), "an older decision").unwrap();
        std::os::unix::fs::symlink("out/d.json", dir.join("link.json")).unwrap();
        ["out/d.json", "link.json"].map(|name| dir.join(name))
    }

    // The gate opened the file behind a link, waited for the log, and wrote
    // to what it had opened: exit 0, and at the path was no decision, or an
    // older one.
    // @req(CP-76)
    #[test]
    fn a_logged_decision_is_where_the_path_leads_then_or_the_gate_says_no() {
        for (what, change, can_be) in CHANGES {
            for (n, can_be) in can_be.into_iter().enumerate() {
                let g = Gate::new(CheckVerdict::Pass);
                let out = &a_place(g.dir.path())[n];
                let gate = waiting(&g, out);
                change(g.dir.path());
                std::fs::remove_file(g.dir.path().join("audit.jsonl.lock")).unwrap();
                let o = gate.wait_with_output().unwrap();
                let case = format!("{what}, {n}: {}", stderr(&o));
                if can_be {
                    assert_eq!(o.status.code(), Some(0), "{case}");
                    let there = std::fs::read_to_string(out).unwrap();
                    assert_eq!(there, g.last_record() + "\n", "{case}");
                } else {
                    // Found before the decision is logged.
                    assert_eq!(o.status.code(), Some(2), "{case}");
                    assert!(stderr(&o).contains("was not logged"), "{case}");
                    assert!(!g.log.exists(), "{case}");
                }
            }
        }
    }

    // The same for the moment between the two: what is prepared is put where
    // the path leads then, or that fails.
    // @req(CP-76)
    #[test]
    fn what_is_prepared_is_put_where_the_path_leads_then() {
        for (what, change, can_be) in CHANGES {
            for (n, can_be) in can_be.into_iter().enumerate() {
                let dir = tempfile::tempdir().unwrap();
                let out = &a_place(dir.path())[n];
                let prepared = output::prepare(out, b"new".to_vec()).unwrap();
                change(dir.path());
                let put = prepared.put();
                assert_eq!(put.is_ok(), can_be, "{what}, {n}: {put:?}");
                if can_be {
                    assert_eq!(std::fs::read(out).unwrap(), b"new", "{what}, {n}");
                }
                let left = names(dir.path()).into_iter();
                assert_eq!(left.filter(|n| n.starts_with(".codeproof")).count(), 0);
            }
        }
        // A pipe that has come there would keep the log until it is read.
        let dir = tempfile::tempdir().unwrap();
        let out = &a_place(dir.path())[1];
        let prepared = output::prepare(out, b"new".to_vec()).unwrap();
        std::fs::remove_file(out).unwrap();
        let made = Command::new("mkfifo").arg(out).status().unwrap();
        assert!(made.success());
        assert!(prepared.put().is_err());
    }

    // One gate by the link and one by the file: the second replaced the file,
    // and the first wrote to the one that was gone.
    // @req(CP-76)
    #[test]
    fn gates_that_reach_one_file_by_two_names_leave_the_last_decision() {
        let g = Gate::new(CheckVerdict::Pass);
        let [file, link] = a_place(g.dir.path());
        for order in [[&link, &file], [&file, &link]] {
            let gates = order.map(|out| waiting(&g, out));
            std::fs::remove_file(g.dir.path().join("audit.jsonl.lock")).unwrap();
            for gate in gates {
                let o = gate.wait_with_output().unwrap();
                assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
            }
            let there = std::fs::read_to_string(&link).unwrap();
            assert_eq!(there, g.last_record() + "\n");
        }
        assert_eq!(valid(&g.log), 4);
    }

    // What a link leads to when the gate has its turn must not be the log.
    // @req(CP-76)
    #[test]
    fn a_link_that_is_turned_to_the_log_does_not_replace_it() {
        let g = Gate::new(CheckVerdict::Pass);
        let out = &a_place(g.dir.path())[1];
        assert!(g.command(None).status().unwrap().success());
        let before = std::fs::read(&g.log).unwrap();
        let gate = waiting(&g, out);
        std::fs::remove_file(out).unwrap();
        std::os::unix::fs::symlink("audit.jsonl", out).unwrap();
        std::fs::remove_file(g.dir.path().join("audit.jsonl.lock")).unwrap();
        let o = gate.wait_with_output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
        assert_eq!(std::fs::read(&g.log).unwrap(), before);
    }

    // Where nothing can be exchanged the file itself is written, also when it
    // may not be read.
    // @req(CP-76)
    #[test]
    fn a_decision_file_in_a_directory_that_is_not_writable_is_written() {
        use std::os::unix::fs::PermissionsExt;
        let g = Gate::new(CheckVerdict::Pass);
        let dir = g.dir.path().join("fixed");
        let out = dir.join("d.json");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(&out, "an older decision ".repeat(900)).unwrap();
        let mode = |p: &Path, m| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        };
        for file_mode in [0o644, 0o200] {
            mode(&out, file_mode);
            mode(&dir, 0o555);
            let o = g.command(Some(&out)).output().unwrap();
            mode(&dir, 0o755);
            mode(&out, 0o644);
            assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
            let written = std::fs::read_to_string(&out).unwrap();
            assert_eq!(written, g.last_record() + "\n");
            assert_eq!(names(&dir), ["d.json"]);
        }
    }

    // A named pipe gets the decision once and whole, a pipe on standard
    // output as well, and neither gets one that was not logged.
    // @req(CP-76)
    #[test]
    fn a_pipe_gets_the_decision_that_was_logged() {
        let g = Gate::new(CheckVerdict::Pass);
        let pipe = g.dir.path().join("pipe");
        let made = Command::new("mkfifo").arg(&pipe).status().unwrap();
        assert!(made.success());
        let gate = g
            .command(Some(&pipe))
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(&pipe).unwrap(),
            g.last_record() + "\n"
        );
        assert_eq!(gate.wait_with_output().unwrap().status.code(), Some(0));
        let mut c = g.command(Some(Path::new("/dev/stdout")));
        let o = c.output().unwrap();
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        let written = String::from_utf8(o.stdout).unwrap();
        assert!(written.starts_with(&(g.last_record() + "\n")), "{written}");
        assert_eq!(valid(&g.log), 2);
        // Whoever read it has left.
        let mut c = g.command(Some(Path::new("/dev/stdout")));
        let o = c.stdout(unread()).stderr(Stdio::piped()).spawn().unwrap();
        let o = o.wait_with_output().unwrap();
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        assert_eq!(valid(&g.log), 3);
        std::fs::write(g.dir.path().join("audit.jsonl.lock"), "1 elsewhere x -\n").unwrap();
        let mut c = g.command(Some(&pipe));
        c.env("CODEPROOF_LOG_LOCK_WAIT_SECS", "0")
            .stderr(Stdio::null());
        let mut gate = c.spawn().unwrap();
        assert_eq!(std::fs::read_to_string(&pipe).unwrap(), "");
        assert_eq!(gate.wait().unwrap().code(), Some(2));
    }
}
