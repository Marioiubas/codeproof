//! 1.0.0-rc.10: a protected path stands for the bytes that someone who opens
//! it gets, and what a gate did not look at it says (CP-76, the acceptance
//! part of the 1.0.0-rc.9 audit). Every refusal is checked beside a control.
#![cfg(unix)]

use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().join(rel)
    }

    fn write(&self, rel: &str, text: impl AsRef<[u8]>) -> &Self {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        self
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never"])
            .args(args)
            .env_remove("CODEPROOF_POLICY_DIGEST")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.path("gitconfig"))
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let all = [o.stdout, o.stderr].concat();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&all).into_owned(),
        )
    }

    fn ok(&self, args: &[&str]) {
        let (code, out) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {out}");
    }

    fn git(&self, args: &[&str]) -> String {
        self.git_in("repo", args)
    }

    fn git_in(&self, dir: &str, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(["-c", "protocol.file.allow=always"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.path("gitconfig"))
            .current_dir(self.path(dir))
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// Commits everything in `repo`, and the id of that commit.
    fn commit(&self) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "c"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn json(&self, rel: &str) -> Value {
        let text = std::fs::read_to_string(self.path(rel));
        serde_json::from_str(&text.unwrap_or_else(|e| panic!("{rel}: {e}"))).unwrap()
    }
}

fn private(name: &str) -> String {
    format!("{name}/codeproof-ed25519.pem")
}

fn public(name: &str) -> String {
    format!("{name}/codeproof-ed25519.pub.pem")
}

/// One edit of `repo`: a text, a link (`-> target`), a link in the place of a
/// directory, or, without a text, a deletion.
type Edit<'a> = (&'a str, &'a str);
type Edits<'a> = &'a [Edit<'a>];

fn edit(d: &Dir, edits: &[Edit]) {
    for (path, text) in edits {
        let full = d.path("repo").join(path);
        if let Ok(m) = std::fs::symlink_metadata(&full) {
            if m.is_dir() {
                std::fs::remove_dir_all(&full).unwrap();
            } else {
                std::fs::remove_file(&full).unwrap();
            }
        }
        if let Some(target) = text.strip_prefix("-> ") {
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(target, &full).unwrap();
        } else if !text.is_empty() {
            d.write(&format!("repo/{path}"), text);
        }
    }
}

/// A repository `repo` with `files`, whose commit is tagged `base`, a policy
/// that protects `protect` and a report that passes it.
fn repository(protect: &str, files: &[Edit]) -> Dir {
    let d = Dir::new();
    d.write("gitconfig", "");
    policy(&d, protect);
    evaluated(&d, "e", "0.95");
    d.write("repo/readme.md", "r\n");
    d.git(&["init", "-q"]);
    edit(&d, files);
    d.commit();
    d.git(&["tag", "base"]);
    d
}

fn policy(d: &Dir, protect: &str) {
    d.write("policy.toml", format!(
        "[policy]\nname = \"p\"\n[protect]\npaths = [{protect}]\n[[rules]]\nid = \"r\"\nchecks = \"model.exact_match\"\n"
    ));
}

/// Writes the report `{name}.json` on a model that got every question right,
/// with the confidence level `level`.
fn evaluated(d: &Dir, name: &str, level: &str) {
    let lines =
        |of: &dyn Fn(usize) -> Value| (0..100).map(|i| format!("{}\n", of(i))).collect::<String>();
    d.write("d.jsonl", lines(&|i| json!({"id": i.to_string(), "input": format!("question number {i}"), "expected": "a"})));
    d.write(
        "p.jsonl",
        lines(&|i| json!({"id": i.to_string(), "output": "a"})),
    );
    let out = format!("{name}.json");
    let what = ["eval", "model", "--model", "m", "--task", "t"];
    let data = ["--dataset", "d.jsonl", "--predictions", "p.jsonl"];
    let how = ["--scorer", "exact", "--confidence", level];
    let asked = ["--min-score", "0.8", "--min-samples", "50"];
    d.run(&[&what[..], &data, &how, &asked, &["--output", &out]].concat());
    assert!(d.path(&out).exists());
}

/// What a gate said.
struct Said {
    code: i32,
    /// The protected paths that it names.
    hits: Vec<String>,
    reasons: String,
    warnings: String,
}

fn said(code: i32, decision: &Value) -> Said {
    let protection = &decision["protection"];
    let mut hits: Vec<String> =
        serde_json::from_value(protection["protected_changes"].clone()).unwrap_or_default();
    hits.sort();
    Said {
        code,
        hits,
        reasons: protection["reasons"].to_string(),
        warnings: decision["warnings"].to_string(),
    }
}

fn gated(d: &Dir, args: &[&str]) -> Said {
    let base = ["gate", "--policy", "policy.toml", "--report", "e.json"];
    let more = ["--repo", "repo", "--decision-out", "decision.json"];
    let (code, out) = d.run(&[&base[..], &more, args].concat());
    assert!(d.path("decision.json").exists(), "{args:?}: {out}");
    let decision = d.json("decision.json");
    std::fs::remove_file(d.path("decision.json")).unwrap();
    said(code, &decision)
}

fn since_base(d: &Dir) -> Said {
    gated(d, &["--diff", "base"])
}

fn approve(d: &Dir) -> String {
    let base = ["approve", "--policy", "policy.toml", "--repo", "repo"];
    let more = ["--diff", "base", "--approved-by", "boss", "--sign-key"];
    let key = private("boss");
    let out = [&key[..], "--output", "approval.json"];
    let (code, text) = d.run(&[&base[..], &more, &out].concat());
    assert_eq!(code, 0, "{text}");
    text
}

fn with_approval(d: &Dir) -> Said {
    let key = public("boss");
    let approval = ["--approval", "approval.json", "--approver-key", &key];
    gated(d, &[&["--diff", "base"][..], &approval].concat())
}

// ------------------------------------------------------- protected links

/// `golden/a.json` is a link to `shared/v.json`, and a change of the file
/// that everyone reads as `golden/a.json` passed: git names `shared/v.json`
/// alone. The same for every other way in which a protected name leads to a
/// content elsewhere, and however the gate is told what changed.
// @req(CP-76)
#[test]
fn a_change_of_what_a_protected_link_leads_to_is_one_of_the_link() {
    let golden = r#""golden/**""#;
    let v: Edit = ("shared/v.json", "1\n");
    let changed: Edit = ("shared/v.json", "2\n");
    let set: Edit = ("golden/set", "-> ../shared");
    let link: Edit = ("golden/a.json", "-> ../shared/v.json");
    // (case, what is protected, at the base, the change, what counts)
    let cases: &[(&str, &str, Edits, Edits, &[&str])] = &[
        ("a file", golden, &[v, link], &[changed], &["shared/v.json"]),
        (
            "at the top",
            r#""CLAUDE.md""#,
            &[("AGENTS.md", "1\n"), ("CLAUDE.md", "-> AGENTS.md")],
            &[("AGENTS.md", "2\n")],
            &["AGENTS.md"],
        ),
        (
            "a second link that leads elsewhere now",
            golden,
            &[
                v,
                ("shared/w.json", "2\n"),
                ("shared/now", "-> v.json"),
                ("golden/a.json", "-> ../shared/now"),
            ],
            &[("shared/now", "-> w.json")],
            &["shared/now"],
        ),
        (
            "a directory",
            golden,
            &[v, set],
            &[changed],
            &["shared/v.json"],
        ),
        (
            "a new file in a linked directory",
            golden,
            &[v, set],
            &[("shared/new.json", "2\n")],
            &["shared/new.json"],
        ),
        (
            "through a link in a linked directory",
            golden,
            &[v, ("deep/x.json", "1\n"), ("shared/d", "-> ../deep"), set],
            &[("deep/x.json", "2\n")],
            &["deep/x.json"],
        ),
        (
            "the protected directory is a link",
            golden,
            &[v, ("golden", "-> shared")],
            &[changed],
            &["shared/v.json"],
        ),
        (
            "it is, and is stated by its name",
            r#""golden""#,
            &[v, ("golden", "-> shared")],
            &[changed],
            &["shared/v.json"],
        ),
        (
            "a protected file in a linked directory",
            r#""golden/v.json""#,
            &[v, ("golden", "-> shared")],
            &[changed],
            &["shared/v.json"],
        ),
        (
            "a pattern for the names in one",
            r#""golden/*.json""#,
            &[v, ("golden", "-> shared")],
            &[changed],
            &["shared/v.json"],
        ),
        (
            "two linked directories, one in the other",
            r#""a/b/v.json""#,
            &[v, ("one/b", "-> ../shared"), ("a", "-> one")],
            &[changed],
            &["shared/v.json"],
        ),
        (
            "which of them the directory is",
            r#""golden/v.json""#,
            &[v, ("other/v.json", "2\n"), ("golden", "-> shared")],
            &[("golden", "-> other")],
            &["golden"],
        ),
        (
            "taken away",
            golden,
            &[v, link],
            &[("shared/v.json", "")],
            &["shared/v.json"],
        ),
        (
            "missing before",
            golden,
            &[link],
            &[changed],
            &["shared/v.json"],
        ),
        (
            "the link is no more",
            golden,
            &[v, link],
            &[("golden/a.json", "1\n"), changed],
            &["golden/a.json", "shared/v.json"],
        ),
        (
            "a link in place of a file, with its target",
            golden,
            &[("golden/a.json", "1\n")],
            &[link, changed],
            &["golden/a.json", "shared/v.json"],
        ),
        (
            "written in another case",
            golden,
            &[v, ("golden/a.json", "-> ../Shared/V.json")],
            &[changed],
            &["shared/v.json"],
        ),
        // Those that must stay as they were.
        (
            "CONTROL another file",
            golden,
            &[v, link],
            &[("shared/w.json", "2\n"), ("readme.md", "x\n")],
            &[],
        ),
        (
            "CONTROL a name that begins alike",
            golden,
            &[v, set],
            &[("shared2/v.json", "2\n"), ("shared.md", "2\n")],
            &[],
        ),
        (
            "CONTROL a link that is not protected",
            golden,
            &[v, link, ("docs/x", "-> ../src/x"), ("src/x", "1\n")],
            &[("src/x", "2\n"), ("docs/x", "-> ../src/y")],
            &[],
        ),
        (
            "CONTROL not one of the names in it",
            r#""golden/v.json""#,
            &[v, ("shared/w.json", "1\n"), ("golden", "-> shared")],
            &[("shared/w.json", "2\n")],
            &[],
        ),
    ];
    for (case, protect, before, change, want) in cases {
        let d = repository(protect, before);
        edit(&d, change);
        let check = |how: &str, said: &Said| {
            let mut want = want.to_vec();
            // Without the base nobody knows of a link that is gone. That it
            // is gone counts itself.
            if *case == "the link is no more" && how.starts_with("listed") {
                want.pop();
            }
            assert_eq!(said.hits, want, "{case}, {how}: {}", said.reasons);
            assert_eq!(said.code, i32::from(!want.is_empty()), "{case}, {how}");
            assert!(!said.warnings.contains("matches no file"), "{case}, {how}");
        };
        check("in the work tree", &since_base(&d));
        d.commit();
        let named = since_base(&d);
        check("committed", &named);
        if want.iter().any(|w| !w.starts_with("golden")) {
            assert!(named.reasons.contains(" leads to "), "{}", named.reasons);
        }
        let list: String = change.iter().map(|(p, _)| format!("{p}\n")).collect();
        d.write("list", list);
        check("listed", &gated(&d, &["--changed-files", "list"]));
        let paths: Vec<&str> = change.iter().map(|(p, _)| *p).collect();
        for base in [None, Some("base")] {
            let decision = codeproof::api::handle(
                &serde_json::from_value(json!({"id": 1, "method": "gate", "params": {
                    "policy": d.path("policy.toml"), "reports": [d.path("e.json")],
                    "repo_root": d.path("repo"), "changed_paths": paths, "changed_paths_base": base,
                }}))
                .unwrap(),
                &Default::default(),
            );
            let decision = serde_json::to_value(&decision).unwrap();
            let decision = &decision["result"];
            let code = i32::from(decision["outcome"] != "accept");
            let how = base.map_or("listed to the API", |_| "with a base");
            check(how, &said(code, decision));
        }
    }
}

/// Two links whose names differ only in case are two links where a system
/// tells them apart.
// @req(CP-76)
#[test]
fn links_that_differ_in_case_are_all_followed() {
    let links: [Edit; 2] = [
        ("golden/a.json", "-> ../shared/v.json"),
        ("golden/A.json", "-> ../shared/w.json"),
    ];
    let d = repository(r#""golden/**""#, &links);
    if std::fs::read_dir(d.path("repo/golden")).unwrap().count() < 2 {
        return;
    }
    for file in ["shared/v.json", "shared/w.json"] {
        edit(&d, &[(file, "1\n")]);
        assert_eq!(since_base(&d).hits, [file]);
        edit(&d, &[(file, "")]);
    }
}

/// A submodule is one entry of the repository: what a link into it leads to
/// changes with its commit.
// @req(CP-76)
#[test]
fn a_link_into_a_submodule_counts_when_that_moves() {
    let d = repository(
        r#""golden/**""#,
        &[("golden/a.json", "-> ../vendor/m/v.json")],
    );
    d.write("module/v.json", "1\n");
    d.git_in("module", &["init", "-q"]);
    for (text, change) in [("1\n", false), ("2\n", true)] {
        d.write("module/v.json", text);
        d.git_in("module", &["add", "-A"]);
        d.git_in("module", &["commit", "-qm", "m"]);
        if change {
            d.git_in("repo/vendor/m", &["pull", "-q"]);
        } else {
            d.git(&["submodule", "--quiet", "add", "../module", "vendor/m"]);
            d.commit();
            d.git(&["tag", "-f", "base"]);
        }
        let said = since_base(&d);
        assert_eq!(said.hits.is_empty(), !change, "{:?}", said.hits);
        assert_eq!(said.code, i32::from(change), "{}", said.reasons);
        assert!(!said.warnings.contains("submodule"), "{}", said.warnings);
    }
    // One that leads out of it again.
    std::os::unix::fs::symlink("../../readme.md", d.path("repo/vendor/m/out")).unwrap();
    edit(&d, &[("golden/b.json", "-> ../vendor/m/out")]);
    let said = since_base(&d);
    assert!(said.warnings.contains("golden/b.json"), "{}", said.warnings);
}

/// What cannot be followed is said and refuses nothing: before, nothing at
/// all was said of it. No link makes everything protected, and none hangs.
// @req(CP-76)
#[test]
fn a_link_that_is_not_followed_is_said() {
    let outside = "out of the repository";
    let nothing = "to nothing that git has";
    let above = "a directory that it lies in";
    let deep: Vec<(String, String)> = (0..60)
        .map(|i| (format!("golden/l{i}"), format!("-> l{}", i + 1)))
        .collect();
    let deep: Vec<Edit> = deep.iter().map(|(p, t)| (&p[..], &t[..])).collect();
    let cases: &[(&str, &[Edit], &str)] = &[
        ("absolute", &[("golden/x", "-> /nonexistent/data")], outside),
        ("above the top", &[("golden/x", "-> ../../other")], outside),
        ("dangling", &[("golden/x", "-> ../not/there")], nothing),
        ("to itself", &[("golden/x", "-> x")], nothing),
        (
            "in a circle",
            &[("golden/x", "-> y"), ("golden/y", "-> x")],
            nothing,
        ),
        ("too many", &deep, nothing),
        ("up", &[("golden/x", "-> ..")], above),
        ("here", &[("golden/x", "-> .")], above),
        ("the protected directory, up", &[("golden", "-> .")], above),
    ];
    for (case, links, why) in cases {
        let d = repository(r#""golden/**""#, links);
        edit(&d, &[("src/x", "2\n"), ("readme.md", "2\n")]);
        let said = since_base(&d);
        assert_eq!((said.code, said.hits.len()), (0, 0), "{case}");
        assert!(said.warnings.contains(why), "{case}: {}", said.warnings);
        assert!(said.warnings.contains("golden"), "{case}");
    }
    // A link that leaves the repository and comes back is in it, and one that
    // is not protected is nobody's business.
    let d = repository(r#""golden/**""#, &[("docs/x", "-> /nonexistent/data")]);
    let there = d.path("repo").join("shared/v.json");
    let absolute = format!("-> {}", there.display());
    edit(
        &d,
        &[("shared/v.json", "1\n"), ("golden/a.json", &absolute)],
    );
    d.commit();
    d.git(&["tag", "-f", "base"]);
    assert!(!since_base(&d).warnings.contains("link"));
    edit(&d, &[("shared/v.json", "2\n")]);
    assert_eq!(since_base(&d).hits, ["shared/v.json"]);
}

/// An approval of a link bound its target's name and not its content, which
/// a later commit could change, and the approver was shown a path as of any
/// file.
// @req(CP-76)
#[test]
fn an_approval_of_a_link_binds_what_it_leads_to() {
    let link: Edit = ("golden/a.json", "-> ../data/v.json");
    let set: Edit = ("golden/set", "-> ../data");
    // (case, at the base, the change that is approved, what it says, a later
    // edit, whether the approval still covers the change)
    let cases: &[(&str, Edits, Edits, &str, Edit, bool)] = &[
        (
            "a link in place of a file, then its target",
            &[("golden/a.json", "1\n")],
            &[link, ("data/v.json", "1\n")],
            "golden/a.json is a link to data/v.json",
            ("data/v.json", "2\n"),
            false,
        ),
        (
            "a link to a file that was there",
            &[("golden/a.json", "1\n"), ("data/v.json", "1\n")],
            &[link],
            "golden/a.json is a link to data/v.json",
            ("data/v.json", "2\n"),
            false,
        ),
        (
            "a link to a directory, then a new file in it",
            &[("data/v.json", "1\n")],
            &[set],
            "golden/set is a link to data",
            ("data/w.json", "2\n"),
            false,
        ),
        (
            "a link to nothing, which comes after",
            &[],
            &[link],
            "data/v.json, where nothing is",
            ("data/v.json", "2\n"),
            false,
        ),
        (
            "what a link leads to, then the other content",
            &[link, ("data/v.json", "1\n")],
            &[("data/v.json", "2\n")],
            "golden/a.json leads to data/v.json",
            ("data/v.json", "3\n"),
            false,
        ),
        (
            "CONTROL another file, after",
            &[("data/v.json", "1\n"), ("golden/a.json", "1\n")],
            &[link],
            "golden/a.json is a link to data/v.json",
            ("data2/v.json", "2\n"),
            true,
        ),
        (
            "CONTROL a file",
            &[("golden/a.json", "1\n")],
            &[("golden/a.json", "2\n")],
            "Approved 1 protected",
            ("data/v.json", "2\n"),
            true,
        ),
    ];
    for (case, before, change, told, later, holds) in cases {
        let d = repository(r#""golden/**""#, before);
        d.ok(&["keygen", "--out-dir", "boss"]);
        edit(&d, change);
        d.commit();
        let out = approve(&d);
        assert!(out.contains(told), "{case}: {out}");
        let said = with_approval(&d);
        assert_eq!(said.code, 0, "{case}: {}", said.reasons);
        edit(&d, &[*later]);
        for how in ["in the work tree", "staged", "committed"] {
            let said = with_approval(&d);
            let why = &said.reasons;
            assert_eq!(said.code, i32::from(!holds), "{case}, {how}: {why}");
            assert!(*holds || why.contains("does not cover"), "{case}: {why}");
            if how == "in the work tree" {
                d.git(&["add", "-A"]);
            } else {
                d.commit();
            }
        }
    }
    // A link out of the repository: the approver is told that nobody looks.
    let d = repository(r#""golden/**""#, &[]);
    d.ok(&["keygen", "--out-dir", "boss"]);
    edit(&d, &[("golden/a.json", "-> /nonexistent/data")]);
    let out = approve(&d);
    assert!(out.contains("out of the repository"), "{out}");
    assert!(!out.contains("covers what is there"), "{out}");
    assert_eq!(with_approval(&d).code, 0);
}

fn sha256(bytes: impl AsRef<[u8]>) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(bytes))
}

/// Signs an approval whose digest is that of `lines`, as 1.0.0-rc.9 made it.
fn approve_as_before(d: &Dir, lines: &[String]) {
    approve(d);
    let old = d.json("approval.json");
    let digest = format!("sha256:{}", sha256(lines.join("\n")));
    let mut approval: codeproof::accept::gate::Approval = serde_json::from_value(old).unwrap();
    approval.changes_digest = digest;
    let message = approval.signed_message().unwrap();
    let key = d.path(&private("boss"));
    let signed = codeproof::artifact::sign_message_ed25519(message.as_bytes(), &key);
    approval.signature_hex = signed.unwrap().1;
    d.write("approval.json", serde_json::to_vec(&approval).unwrap());
}

/// An approval that 1.0.0-rc.9 made for a link says nothing of what it leads
/// to, and is refused with that reason. One for a file holds.
// @req(CP-76)
#[test]
fn an_approval_of_the_release_before_holds_for_files_and_not_for_links() {
    let target = "../data/v.json";
    let link = format!("golden/a.json\tsymlink:sha256:{}", sha256(target));
    let file = format!("golden/a.json\tsha256:{}", sha256("2\n"));
    for (text, line, holds) in [
        (format!("-> {target}"), link, false),
        ("2\n".into(), file, true),
    ] {
        let d = repository(
            r#""golden/**""#,
            &[("golden/a.json", "1\n"), ("data/v.json", "1\n")],
        );
        d.ok(&["keygen", "--out-dir", "boss"]);
        edit(&d, &[("golden/a.json", &text)]);
        approve_as_before(&d, &[line]);
        let said = with_approval(&d);
        assert_eq!(said.code, i32::from(!holds), "{text}: {}", said.reasons);
        let told = said.reasons.contains("approve the change again");
        assert_eq!(told, !holds, "{text}: {}", said.reasons);
        approve(&d);
        assert_eq!(with_approval(&d).code, 0, "{text}: approved again");
    }
}

/// `.gitattributes` and `.lfsconfig` that are links were compared by the name
/// of their target: a change of the text behind it was none.
// @req(CP-76)
#[test]
fn attributes_behind_a_link_count_as_attributes() {
    let pointer = pointer("golden\n");
    let sh: Edit = ("golden/a.sh", "echo\n");
    let bin: Edit = ("golden/a.bin", &pointer);
    let lfs: Edit = (".gitattributes", "*.bin filter=lfs -text\n");
    let url = "[lfs]\n\turl = https://example.invalid/a\n";
    let other = "[lfs]\n\turl = https://example.invalid/b\n";
    let cases: &[(&str, Edits, Edits, &[&str])] = &[
        (
            ".gitattributes",
            &[
                sh,
                ("conf/x", "*.md text\n"),
                (".gitattributes", "-> conf/x"),
            ],
            &[("conf/x", "*.sh text eol=crlf\n")],
            &["golden/a.sh"],
        ),
        (
            ".lfsconfig",
            &[bin, lfs, ("conf/x", url), (".lfsconfig", "-> conf/x")],
            &[("conf/x", other)],
            &["golden/a.bin"],
        ),
        (
            "CONTROL another file beside it",
            &[
                bin,
                lfs,
                ("conf/x", url),
                ("conf/y", url),
                (".lfsconfig", "-> conf/x"),
            ],
            &[("conf/y", other)],
            &[],
        ),
        (
            "CONTROL no link leads there",
            &[sh, ("conf/x", "*.md text\n")],
            &[("conf/x", "*.sh text eol=crlf\n")],
            &[],
        ),
    ];
    for (case, before, change, want) in cases {
        let d = repository(r#""golden/**""#, before);
        d.ok(&["keygen", "--out-dir", "boss"]);
        edit(&d, change);
        d.commit();
        let said = since_base(&d);
        assert_eq!(said.hits, *want, "{case}: {}", said.reasons);
        assert_eq!(said.code, i32::from(!want.is_empty()), "{case}");
        if !want.is_empty() {
            approve(&d);
            assert_eq!(with_approval(&d).code, 0, "{case}");
            edit(&d, &[(change[0].0, "# something else\n*.bin -filter\n")]);
            assert_eq!(with_approval(&d).code, 1, "{case}: another text");
        }
    }
}

/// Every link is followed once, whatever the number of files and links.
// @req(CP-76)
#[test]
fn many_links_are_followed_in_reasonable_time() {
    let took = |n: usize| {
        let d = repository(r#""golden/**", "**/*.lock", "a/*/c""#, &[]);
        for i in 0..n {
            d.write(&format!("repo/shared/{}/{i}.json", i % 20), "1\n");
        }
        for i in 0..n {
            let at = i % 20;
            let links = [
                (format!("golden/{i}"), format!("-> ../shared/{at}/{i}.json")),
                (format!("golden/all{i}"), "-> ../shared".into()),
                (format!("other/{i}"), "-> ../shared".into()),
                (format!("out/{i}"), "-> /nonexistent/data".into()),
            ];
            for (link, target) in links {
                edit(&d, &[(&link, &target)]);
            }
        }
        d.commit();
        d.git(&["tag", "-f", "base"]);
        d.write("repo/shared/3/3.json", "2\n");
        let start = std::time::Instant::now();
        let said = since_base(&d);
        assert_eq!(said.hits, ["shared/3/3.json"], "{}", said.reasons.len());
        start.elapsed()
    };
    let (few, many) = (took(300), took(2400));
    // Eight times as many, and what a busy machine adds.
    let most = few * 40 + std::time::Duration::from_secs(5);
    assert!(many < most, "{few:?}, {many:?}");
}

// --------------------------------------------------------------- layers

/// A base layer that is silent about confidence asks for 80%, and a rule of
/// the repository with a tiny `min_confidence` answered that: it was merged
/// as a tightening.
// @req(CP-76)
#[test]
fn a_layer_does_not_lower_the_confidence_that_the_base_asks_for() {
    let rule = |id: &str, checks: &str, more: &str| {
        format!("[[rules]]\nid = \"{id}\"\nchecks = \"{checks}\"\n{more}\n")
    };
    let same = |more: &str| rule("r", "model.exact_match", more);
    let other = |more: &str| rule("mine", "model.exact_match", more);
    let (tiny, low) = ("min_confidence = 0.00001", "min_confidence = 0.5");
    let every = "require_all_checks_pass = true\n";
    // (case, the base's settings, its rules, the repository's, refused)
    let cases = [
        ("the same rule", "", same(""), same(tiny), true),
        (
            "a little lower",
            "",
            same(""),
            same("min_confidence = 0.79"),
            true,
        ),
        (
            "a new rule, all looked at",
            every,
            String::new(),
            other(tiny),
            true,
        ),
        (
            "lower than stated",
            "",
            same("min_confidence = 0.9"),
            same("min_confidence = 0.85"),
            true,
        ),
        (
            "CONTROL at the floor",
            "",
            same(""),
            same("min_confidence = 0.80"),
            false,
        ),
        (
            "CONTROL as usual",
            "",
            same(""),
            same("min_confidence = 0.95"),
            false,
        ),
        ("CONTROL silent", "", same(""), same(""), false),
        (
            "CONTROL the base says so",
            "",
            same(low),
            same("min_confidence = 0.6"),
            false,
        ),
        (
            "CONTROL it says so for these checks",
            every,
            same(low),
            other(low),
            false,
        ),
        (
            "CONTROL a new rule, not looked at before",
            "",
            same(""),
            rule("mine", "model.other", low),
            false,
        ),
    ];
    let d = Dir::new();
    d.write("gitconfig", "");
    d.ok(&["keygen", "--out-dir", "org"]);
    let layer = |name: &str, settings: &str, rules: &str| {
        let file = format!("{name}.toml");
        d.write(
            &file,
            format!("[policy]\nname = \"{name}\"\n{settings}{rules}"),
        );
        let key = private("org");
        d.ok(&[
            "attest",
            "sign",
            "--purpose",
            "policy-layer",
            "--key",
            &key,
            &file,
        ]);
    };
    let resolve = |layers: &[&str]| {
        let key = public("org");
        let last = ["repo.toml", "--layer-key", &key];
        d.run(&[&["policy", "resolve"][..], layers, &last].concat())
    };
    for (case, settings, base, mine, refused) in &cases {
        layer("base", settings, base);
        layer("repo", "", mine);
        let (code, out) = resolve(&["base.toml"]);
        assert_eq!(code != 0, *refused, "{case}: {out}");
        assert!(!refused || out.contains("min_confidence"), "{case}: {out}");
    }
    // In the middle, and a level that the top one has stated.
    layer("base", "", &same(""));
    layer("repo", "", &same("min_confidence = 0.95"));
    for (middle, refused) in [(tiny, true), ("min_confidence = 0.9", false)] {
        layer("team", "", &same(middle));
        let (code, out) = resolve(&["base.toml", "team.toml"]);
        assert_eq!(code != 0, refused, "{middle}: {out}");
    }
}

// ------------------------------------------------------------ .git state

/// `git replace` gives a commit another content for every git command of a
/// clone, and a test of the change can run it: the gate then compared the
/// change with itself. A graft does the same for its parents.
// @req(CP-76)
#[test]
fn what_a_clone_puts_in_place_of_the_base_is_not_read() {
    let replace = |what: &str| {
        let d = repository(r#""golden/**""#, &[("golden/a.json", "1\n")]);
        edit(&d, &[("golden/a.json", "2\n")]);
        let head = d.commit();
        let base = d.git(&["rev-parse", "base"]);
        match what {
            "commit" => drop(d.git(&["replace", "-f", &base, &head])),
            "tree" => drop(d.git(&["replace", "-f", "base^{tree}", "HEAD^{tree}"])),
            "blob" => drop(d.git(&["replace", "-f", "base:golden/a.json", "HEAD:golden/a.json"])),
            "graft" => drop(d.write("repo/.git/info/grafts", format!("{head}\n"))),
            _ => {}
        }
        d
    };
    for what in ["nothing", "commit", "tree", "blob", "graft"] {
        let d = replace(what);
        let said = since_base(&d);
        assert_eq!(said.code, 1, "{what}: {}", said.reasons);
        assert_eq!(said.hits, ["golden/a.json"], "{what}");
    }
    // A name that was moved to the change itself: that is said.
    let d = replace("nothing");
    d.git(&["branch", "main2", "HEAD"]);
    let said = gated(&d, &["--diff", "main2"]);
    assert!(
        said.warnings.contains("is not committed"),
        "{}",
        said.warnings
    );
    let said = gated(&d, &["--diff", "HEAD"]);
    assert!(!said.warnings.contains("is not committed"), "asked for");
}

// ------------------------------------------------- reports of a directory

fn project(d: &Dir, at: &str, name: &str) {
    d.write(
        &format!("{at}/codeproof.toml"),
        format!("[project]\nname = \"{name}\"\n"),
    );
    d.write(
        &format!("{at}/calc.py"),
        "def add(a, b):\n    return a + b\n",
    );
}

/// A report of `tools/x` was taken for one of the repository, and nothing in
/// the decision said otherwise.
// @req(CP-76)
#[test]
fn a_report_of_a_directory_says_which() {
    let d = repository(r#""golden/**""#, &[]);
    project(&d, "repo", "demo");
    project(&d, "repo/tools/x", "demo");
    project(&d, "repo/tools/y", "demo");
    d.commit();
    d.git(&["tag", "-f", "base"]);
    d.write(
        "policy.toml",
        "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"*\"\n",
    );
    d.git_in(".", &["clone", "-q", "repo", "clone"]);
    let verify = |dir: &str, out: &str| {
        let (_, text) = d.run(&["verify", dir, "--format", "json", "--output", out]);
        assert!(d.path(out).exists(), "{text}");
    };
    verify("repo", "top.json");
    verify("repo/tools/x", "x.json");
    verify("repo/tools/y", "y.json");
    verify("clone", "ctop.json");
    verify("clone/tools/x", "cx.json");
    std::fs::rename(d.path("clone"), d.path("gone")).unwrap();
    // (case, reports, directories that are named, whether none is of the top)
    let cases: &[(&str, &[&str], &[&str], bool)] = &[
        ("one directory", &["x.json"], &["tools/x"], true),
        ("two", &["x.json", "y.json"], &["tools/x", "tools/y"], true),
        ("another checkout", &["cx.json"], &["tools/x"], true),
        ("CONTROL the top", &["top.json"], &[], false),
        ("CONTROL the top elsewhere", &["ctop.json"], &[], false),
        ("CONTROL both", &["x.json", "top.json"], &["tools/x"], false),
        ("CONTROL about no source", &["e.json"], &[], false),
    ];
    for (case, reports, named, partial) in cases {
        let mut args = vec!["gate", "--policy", "policy.toml", "--repo", "repo"];
        args.extend(["--diff", "base", "--decision-out", "decision.json"]);
        for r in *reports {
            args.extend(["--report", r]);
        }
        let (_, out) = d.run(&args);
        let decision = d.json("decision.json");
        let warned = decision["warnings"].to_string();
        let told = warned.contains("no report is about the whole repository");
        assert_eq!(told, *partial, "{case}: {out}");
        let evidence = decision["evidence"].to_string();
        for dir in *named {
            let want = format!("about the directory {dir} alone");
            assert!(evidence.contains(&want), "{case}: {evidence}");
            assert!(out.contains(&want), "{case}: {out}");
        }
        assert_eq!(
            evidence.contains("about the directory"),
            !named.is_empty(),
            "{case}"
        );
        // It refuses nothing.
        assert!(!decision["reasons"].to_string().contains("whole repository"));
    }
}

// ------------------------------------------------------------- manifests

/// A bad `Rollout` beside a good `Deployment` was counted as "other object"
/// and the file passed; so were the items of a `DeploymentList`, which need
/// not say what they are.
// @req(CP-76)
#[test]
fn containers_in_a_kind_that_is_not_known_are_not_passed() {
    let digest = "a".repeat(64);
    let good = json!({"automountServiceAccountToken": false, "containers": [{
        "name": "c", "image": format!("example.invalid/x@sha256:{digest}"),
        "securityContext": {"runAsNonRoot": true, "allowPrivilegeEscalation": false,
            "readOnlyRootFilesystem": true, "privileged": false, "capabilities": {"drop": ["ALL"]}},
        "resources": {"limits": {"cpu": "1", "memory": "1Gi"}, "requests": {"cpu": "1", "memory": "1Gi"}},
    }]});
    let bad = json!({"containers": [{"name": "c", "image": "nginx",
        "securityContext": {"privileged": true}}]});
    let of = |api: &str, kind: &str, spec: &Value| {
        json!({"apiVersion": api, "kind": kind, "metadata": {"name": "n", "namespace": "d"},
            "spec": {"template": {"metadata": {}, "spec": spec}}})
    };
    let mut deployment = of("apps/v1", "Deployment", &good);
    deployment["metadata"]["name"] = "ok".into();
    let untyped = |spec: &Value| {
        let mut o = of("", "", spec);
        o.as_object_mut()
            .unwrap()
            .retain(|k, _| k == "metadata" || k == "spec");
        json!({"apiVersion": "apps/v1", "kind": "DeploymentList", "items": [o]})
    };
    let template = json!({"apiVersion": "v1", "kind": "PodTemplate",
        "metadata": {"name": "n"}, "template": {"spec": bad}});
    let plain = |api: &str, kind: &str, more: Value| {
        let mut o = json!({"apiVersion": api, "kind": kind, "metadata": {"name": "n"}});
        let more = more.as_object().unwrap().clone();
        o.as_object_mut().unwrap().extend(more);
        o
    };
    let schema = json!({"spec": {"versions": [{"schema": {"openAPIV3Schema": {"properties": {
        "spec": {"properties": {"containers": {"type": "array", "items": {"type": "object"}}}}}}}}]}});
    let partial = json!({"spec": {"podTemplate": {"spec": {"containers": [
        {"name": "main", "resources": {"limits": {"cpu": "1"}}}]}}}});
    let cases = [
        (
            "Rollout",
            of("argoproj.io/v1alpha1", "Rollout", &bad),
            "inconclusive",
            "Rollout",
        ),
        (
            "Knative",
            of("serving.knative.dev/v1", "Service", &bad),
            "inconclusive",
            "Service",
        ),
        ("PodTemplate", template, "inconclusive", "PodTemplate"),
        ("untyped items", untyped(&bad), "fail", "Deployment"),
        ("CONTROL good untyped items", untyped(&good), "pass", ""),
        (
            "CONTROL nothing else",
            plain("v1", "Namespace", json!({})),
            "pass",
            "",
        ),
        (
            "CONTROL ConfigMap",
            plain("v1", "ConfigMap", json!({"data": {"spec": "containers:"}})),
            "pass",
            "",
        ),
        (
            "CONTROL Service",
            plain("v1", "Service", json!({"spec": {"ports": [{"port": 80}]}})),
            "pass",
            "",
        ),
        (
            "CONTROL CRD",
            plain(
                "apiextensions.k8s.io/v1",
                "CustomResourceDefinition",
                schema,
            ),
            "pass",
            "",
        ),
        (
            "CONTROL part of a template",
            plain("example.invalid/v1", "Runner", partial),
            "pass",
            "Runner",
        ),
    ];
    let d = Dir::new();
    d.write("gitconfig", "");
    for (case, object, want, named) in cases {
        let list = json!({"apiVersion": "v1", "kind": "List", "items": [deployment, object]});
        d.write("m.json", list.to_string());
        let (_, out) = d.run(&["infra", "manifests", "m.json", "-o", "r.json"]);
        let report = d.json("r.json");
        assert_eq!(report["verdict"], want, "{case}: {out}");
        assert!(report["checks"].to_string().contains(named), "{case}");
        if want == "inconclusive" {
            let checks = report["checks"].as_array().unwrap();
            let c = checks.iter().find(|c| c["verdict"] == want).unwrap();
            let id = c["id"].as_str().unwrap();
            assert!(id.ends_with(".unknown_kind"), "{case}: {c}");
            assert!(c["reasons"].to_string().contains("--skip"), "{case}: {c}");
            let skip = ["--skip", "unknown_kind", "-o", "s.json"];
            d.run(&[&["infra", "manifests", "m.json"][..], &skip].concat());
            assert_eq!(d.json("s.json")["verdict"], "pass", "{case}: skipped");
        }
    }
}

// ------------------------------------------------------------------- LFS

fn pointer(text: &str) -> String {
    format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize {}\n",
        sha256(text),
        text.len()
    )
}

/// An approval that was made where the content of a Git LFS file was fetched
/// did not cover the same commit where it was not, and the other way round.
// @req(CP-76)
#[test]
fn an_approval_of_an_lfs_file_holds_whether_it_was_fetched_or_not() {
    let (one, two) = ("one\n", "two\n");
    let lfs: Edit = (".gitattributes", "*.bin filter=lfs -text\n");
    let forms = [two.to_string(), pointer(two)];
    // (whether the file is one of LFS, whether another form is the same)
    for (attributes, same) in [(Some(lfs), true), (None, false)] {
        let d = repository(r#""golden/**""#, &[]);
        d.ok(&["keygen", "--out-dir", "boss"]);
        let before: Vec<Edit> = attributes.into_iter().collect();
        edit(&d, &before);
        edit(&d, &[("golden/a.bin", &pointer(one))]);
        d.commit();
        d.git(&["tag", "-f", "base"]);
        edit(&d, &[("golden/a.bin", &pointer(two))]);
        d.commit();
        for made in &forms {
            d.write("repo/golden/a.bin", made);
            approve(&d);
            for used in &forms {
                d.write("repo/golden/a.bin", used);
                let said = with_approval(&d);
                let holds = same || made == used;
                assert_eq!(
                    said.code,
                    i32::from(!holds),
                    "{made} {used}: {}",
                    said.reasons
                );
            }
            for other in ["three\n".to_string(), pointer("three\n")] {
                d.write("repo/golden/a.bin", &other);
                assert_eq!(with_approval(&d).code, 1, "{made} {other}");
            }
        }
        // Made by 1.0.0-rc.9 where only the pointer was.
        if same {
            d.write("repo/golden/a.bin", &forms[1]);
            let line = format!("golden/a.bin\tsha256:{}", sha256(&forms[1]));
            approve_as_before(&d, &[line]);
            assert_eq!(with_approval(&d).code, 0, "of the release before");
        }
    }
}
