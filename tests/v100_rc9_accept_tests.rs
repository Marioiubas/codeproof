//! 1.0.0-rc.9: what a checkout writes for a protected file is protected as
//! its content is, and what a gate did not judge it says (CP-76, the
//! acceptance part of the 1.0.0-rc.8 audit). Every refusal is checked beside
//! a control.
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
            // Neither this machine's settings nor its filters.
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

    /// Runs a command that writes `o.json`; its exit code and that report.
    fn report(&self, args: &[&str]) -> (i32, Value) {
        let (code, out) = self.run(&[args, &["--output", "o.json"]].concat());
        let text = std::fs::read_to_string(self.path("o.json"));
        let text = text.unwrap_or_else(|e| panic!("{args:?}: {e}: {out}"));
        std::fs::remove_file(self.path("o.json")).unwrap();
        (code, serde_json::from_str(&text).unwrap())
    }

    fn git(&self, args: &[&str]) -> String {
        self.git_in("repo", args)
    }

    fn git_in(&self, dir: &str, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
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
        self.commit_in("repo")
    }

    fn commit_in(&self, dir: &str) -> String {
        self.git_in(dir, &["add", "-A"]);
        self.git_in(dir, &["commit", "-qm", "c"]);
        self.git_in(dir, &["rev-parse", "HEAD"])
    }

    /// A fresh key pair: the public key's text and its id.
    fn key(&self, name: &str) -> (String, String) {
        self.ok(&["keygen", "--out-dir", name]);
        let text = std::fs::read_to_string(self.path(&public(name))).unwrap();
        self.write("empty.txt", "x").ok(&[
            "attest",
            "sign",
            "--purpose",
            "x",
            "--key",
            &private(name),
            "empty.txt",
        ]);
        let signed = std::fs::read_to_string(self.path("empty.txt.att.json")).unwrap();
        let signed: Value = serde_json::from_str(&signed).unwrap();
        (text, signed["key_id"].as_str().unwrap().to_string())
    }
}

fn private(name: &str) -> String {
    format!("{name}/codeproof-ed25519.pem")
}

fn public(name: &str) -> String {
    format!("{name}/codeproof-ed25519.pub.pem")
}

// ------------------------------------------------- what a checkout writes

/// The files that the policy of these tests protects.
const PROTECT: &str = r#"["ci/*.sh", "golden/**", "vendor/lib"]"#;

const FILES: [(&str, &str); 4] = [
    ("ci/check.sh", "echo checked\n"),
    ("golden/g.txt", "golden\n"),
    ("src/a.sh", "echo a\n"),
    ("docs/b.txt", "b\n"),
];

/// A repository `repo` with [`FILES`] and `more`, whose commit is tagged
/// `base`, a policy and a report that passes it.
fn repository(more: &[(&str, &str)]) -> Dir {
    let d = Dir::new();
    d.write("gitconfig", "");
    d.write("policy.toml", format!(
        "[policy]\nname = \"p\"\n[protect]\npaths = {PROTECT}\n[[rules]]\nid = \"r\"\nchecks = \"model.exact_match\"\n"
    ));
    evaluated(&d, "e", 100, 100, "0.95");
    d.write("repo/ci/check.sh", "");
    d.git(&["init", "-q"]);
    write_all(&d, &FILES);
    write_all(&d, more);
    d.commit();
    d.git(&["tag", "base"]);
    d
}

/// Writes files into `repo`; without a text, removes them.
fn write_all(d: &Dir, files: &[(&str, &str)]) {
    for (path, text) in files {
        if text.is_empty() {
            std::fs::remove_file(d.path("repo").join(path)).unwrap();
        } else {
            d.write(&format!("repo/{path}"), text);
        }
    }
}

/// What the gate says of the change in `dir`: the exit code, the protected
/// paths it names, and why.
fn gated(d: &Dir, dir: &str, args: &[&str]) -> (i32, Vec<String>, String) {
    let base = ["gate", "--policy", "policy.toml", "--report", "e.json"];
    let more = ["--repo", dir, "--decision-out", "decision.json"];
    let (code, out) = d.run(&[&base[..], &more, args].concat());
    let text = std::fs::read_to_string(d.path("decision.json")).unwrap_or_else(|_| panic!("{out}"));
    std::fs::remove_file(d.path("decision.json")).unwrap();
    let decision: Value = serde_json::from_str(&text).unwrap();
    let protection = &decision["protection"];
    let mut hits: Vec<String> =
        serde_json::from_value(protection["protected_changes"].clone()).unwrap_or_default();
    hits.sort();
    (code, hits, protection["reasons"].to_string())
}

fn request(params: Value) -> Value {
    let req = json!({"id": 1, "method": "gate", "params": params});
    let r = codeproof::api::handle(&serde_json::from_value(req).unwrap(), &Default::default());
    serde_json::to_value(&r).unwrap()
}

/// `*.sh text eol=crlf` in `.gitattributes` disables a protected
/// `ci/check.sh` in every fresh clone, and the gate saw a change of
/// `.gitattributes` alone. Whatever decides how a protected file is checked
/// out is now compared with the base: added, changed or taken away.
// @req(CP-76)
#[test]
fn a_protected_file_that_is_checked_out_in_another_way_has_changed() {
    let a = ".gitattributes";
    let (sh, golden, both) = (
        &["ci/check.sh"][..],
        &["golden/g.txt"][..],
        &["ci/check.sh", "golden/g.txt"][..],
    );
    type Files<'a> = &'a [(&'a str, &'a str)];
    // The case, the files at the base, those of the change, what is named.
    let cases: &[(&str, Files, Files, &[&str])] = &[
        ("eol", &[], &[(a, "*.sh text eol=crlf\n")], sh),
        ("eol alone", &[], &[(a, "ci/check.sh eol=crlf\n")], sh),
        ("text", &[], &[(a, "* text\n")], both),
        ("text=auto", &[], &[(a, "* text=auto\n")], both),
        ("crlf, the old name", &[], &[(a, "*.sh crlf\n")], sh),
        (
            "encoding",
            &[],
            &[(a, "*.txt working-tree-encoding=UTF-16\n")],
            golden,
        ),
        ("ident", &[], &[(a, "golden/** ident\n")], golden),
        ("a filter", &[], &[(a, "golden/** filter=x\n")], golden),
        ("binary, which is -text", &[], &[(a, "* binary\n")], both),
        // Taken away.
        ("-text", &[(a, "* -text\n")], &[(a, "# none\n")], both),
        ("the file", &[(a, "* -text\n")], &[(a, "")], both),
        (
            "filter=lfs",
            &[(a, "golden/** filter=lfs -text\n")],
            &[(a, "golden/** -text\n")],
            golden,
        ),
        (
            "overridden",
            &[(a, "*.sh -text\n")],
            &[(a, "*.sh -text\nci/* !text\n")],
            sh,
        ),
        // Macros.
        (
            "a macro",
            &[],
            &[(a, "[attr]win text eol=crlf\n*.sh win\n")],
            sh,
        ),
        (
            "its definition",
            &[(a, "[attr]win -text\n*.sh win\n")],
            &[(a, "[attr]win text eol=crlf\n*.sh win\n")],
            sh,
        ),
        (
            "binary, defined anew",
            &[(a, "*.sh binary\n")],
            &[(a, "[attr]binary eol=crlf\n*.sh binary\n")],
            sh,
        ),
        // At other levels.
        (
            "beside it",
            &[],
            &[("ci/.gitattributes", "*.sh eol=crlf\n")],
            sh,
        ),
        (
            "a level is taken away",
            &[(a, "* eol=crlf\n"), ("ci/.gitattributes", "* !eol\n")],
            &[("ci/.gitattributes", "")],
            sh,
        ),
        // As only some systems read them.
        (
            "letter case",
            &[],
            &[(".GitAttributes", "*.sh eol=crlf\n")],
            both,
        ),
        (
            "letter case of a directory",
            &[],
            &[("CI/.gitattributes", "*.sh eol=crlf\n")],
            sh,
        ),
        (
            "letter case of a pattern",
            &[],
            &[(a, "*.SH eol=crlf\n")],
            sh,
        ),
        (
            "a code point that is not seen",
            &[],
            &[(".gitattributes\u{200c}", "*.sh eol=crlf\n")],
            both,
        ),
        (
            "dots at the end",
            &[],
            &[("ci/.gitattributes.", "*.sh eol=crlf\n")],
            sh,
        ),
        // Where Git LFS gets the content, or that it does not.
        (
            ".lfsconfig",
            &[(a, "golden/** filter=lfs\n")],
            &[(".lfsconfig", "[lfs]\n\tfetchexclude = golden\n")],
            golden,
        ),
        // Controls: other files, other attributes, the same in other words.
        (
            ".lfsconfig without LFS",
            &[],
            &[(".lfsconfig", "[lfs]\n\tfetchexclude = golden\n")],
            &[],
        ),
        ("another file", &[], &[("src/a.sh", "echo b\n")], &[]),
        (
            "attributes as they were",
            &[(a, "*.sh eol=lf\n* text=auto\n")],
            &[("src/a.sh", "echo b\n")],
            &[],
        ),
        (
            "images",
            &[(a, "*.sh eol=lf\n")],
            &[(a, "*.sh eol=lf\n*.png binary\n")],
            &[],
        ),
        (
            "another directory",
            &[],
            &[(a, "docs/** text eol=crlf\n")],
            &[],
        ),
        (
            "in another directory",
            &[],
            &[("docs/.gitattributes", "* text eol=crlf\n")],
            &[],
        ),
        (
            "diff and merge",
            &[],
            &[(
                a,
                "*.sh diff=bash merge=union linguist-generated export-ignore\n",
            )],
            &[],
        ),
        (
            "in other words",
            &[(a, "*.sh text eol=lf\n")],
            &[(a, "# scripts\nci/*.sh text eol=lf\nsrc/*.sh text eol=lf\n")],
            &[],
        ),
        (
            "overridden at once",
            &[],
            &[(a, "* eol=crlf\nci/* !eol\ngolden/** !eol\n")],
            &[],
        ),
        (
            "a text about it",
            &[],
            &[("docs/.gitattributes.md", "* eol=crlf\n")],
            &[],
        ),
    ];
    for (case, before, now, want) in cases {
        let d = repository(before);
        write_all(&d, now);
        for state in ["not committed", "committed"] {
            if state == "committed" {
                // Not `add -A`: git would read the other files anew.
                for (path, _) in *now {
                    d.git(&["add", "-A", "--", path]);
                }
                d.git(&["commit", "-qm", "c"]);
            }
            let (code, hits, why) = gated(&d, "repo", &["--diff", "base"]);
            assert_eq!(hits, *want, "{case}, {state}: {why}");
            assert_eq!(code, i32::from(!want.is_empty()), "{case}, {state}: {why}");
            assert_eq!(
                why.contains("which bytes a checkout"),
                code == 1,
                "{case}: {why}"
            );
        }
    }
}

/// The commit, the index and the work tree may each say something else, and
/// each of them is what somebody checks out or builds.
// @req(CP-76)
#[test]
fn attributes_count_wherever_they_changed() {
    let bad = ("*.sh eol=crlf\n", vec!["ci/check.sh"]);
    let d = repository(&[(".gitattributes", "*.png binary\n")]);
    let gate = || {
        let (code, hits, why) = gated(&d, "repo", &["--diff", "base"]);
        assert_eq!(code, i32::from(!hits.is_empty()), "{why}");
        hits
    };
    assert!(gate().is_empty());
    // Staged, and put back in the work tree.
    d.write("repo/.gitattributes", bad.0);
    assert_eq!(gate(), bad.1, "work tree");
    d.git(&["add", "-A"]);
    d.write("repo/.gitattributes", "*.png binary\n");
    assert_eq!(gate(), bad.1, "index");
    // Committed, and put back in the work tree and the index.
    d.write("repo/.gitattributes", bad.0);
    d.commit();
    d.write("repo/.gitattributes", "*.png binary\n");
    assert_eq!(gate(), bad.1, "commit");
    d.git(&["add", "-A"]);
    assert_eq!(gate(), bad.1, "commit, not the index");
    d.commit();
    assert!(gate().is_empty());
    // From a directory below the top as well.
    d.write("repo/.gitattributes", bad.0);
    let (_, hits, why) = gated(&d, "repo/src", &["--diff", "base"]);
    assert_eq!(hits, bad.1, "{why}");
    // A link in its place, which git followed before 2.32.
    d.git(&["checkout", "-q", "--", "."]);
    std::fs::remove_file(d.path("repo/.gitattributes")).unwrap();
    std::os::unix::fs::symlink("docs/b.txt", d.path("repo/.gitattributes")).unwrap();
    assert_eq!(gate(), ["ci/check.sh", "golden/g.txt"], "a link");
    std::fs::remove_file(d.path("repo/.gitattributes")).unwrap();
    // What this machine alone is told is no part of the change.
    d.git(&["checkout", "-q", "--", "."]);
    d.write("repo/.git/info/attributes", bad.0);
    d.write("gitconfig", "[core]\n\tautocrlf = true\n");
    assert!(gate().is_empty());
}

/// `.gitmodules` says where a submodule comes from and whether it is
/// checked out at all. Its commit stays the same.
// @req(CP-76)
#[test]
fn a_protected_submodule_that_is_checked_out_in_another_way_has_changed() {
    let module = |more: &str| {
        format!("[submodule \"lib\"]\n\tpath = vendor/lib\n\turl = https://ours.test/lib\n{more}")
    };
    let other = "[submodule \"o\"]\n\tpath = other\n\turl = https://ours.test/o\n";
    for (case, now, changed) in [
        ("update", module("\tupdate = none\n"), true),
        ("branch", module("\tbranch = next\n"), true),
        ("url", module("\turl = https://theirs.test/lib\n"), true),
        ("path", module("\tpath = other\n"), true),
        ("no text of settings", "[submodule\n".into(), true),
        ("another submodule", module(other), false),
        ("ignore", module("\tignore = all\n"), false),
        ("a comment", module("# lib\n"), false),
    ] {
        let d = repository(&[(".gitmodules", &module(""))]);
        let id = d.git(&["rev-parse", "HEAD"]);
        let link = format!("160000,{id},vendor/lib");
        d.git(&["update-index", "--add", "--cacheinfo", &link]);
        d.git(&["commit", "-qm", "m"]);
        d.git(&["tag", "-f", "base"]);
        std::fs::create_dir_all(d.path("repo/vendor/lib")).unwrap();
        d.write("repo/.gitmodules", now);
        let (code, hits, why) = gated(&d, "repo", &["--diff", "base"]);
        let want: &[&str] = if changed { &["vendor/lib"] } else { &[] };
        assert_eq!(hits, want, "{case}: {why}");
        assert_eq!(code, i32::from(changed), "{case}: {why}");
    }
}

/// An approval names the files that are checked out in another way, and
/// holds for the way it was given for.
// @req(CP-76)
#[test]
fn an_approval_binds_how_a_protected_file_is_checked_out() {
    let d = repository(&[]);
    d.key("boss");
    let approve = || {
        d.run(&[
            "approve",
            "--policy",
            "policy.toml",
            "--repo",
            "repo",
            "--diff",
            "base",
            "--approved-by",
            "boss",
            "--sign-key",
            &private("boss"),
            "--output",
            "approval.json",
        ])
    };
    let key = public("boss");
    let gate = || {
        let args = [
            "--diff",
            "base",
            "--approval",
            "approval.json",
            "--approver-key",
            &key,
        ];
        gated(&d, "repo", &args)
    };
    // Nothing protected: nothing to approve.
    d.write("repo/.gitattributes", "*.png binary\n");
    let (code, out) = approve();
    assert!(code == 2 && out.contains("nothing to approve"), "{out}");
    d.write("repo/.gitattributes", "*.sh eol=crlf\n");
    let (code, out) = approve();
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("ci/check.sh") && out.contains(".gitattributes decides"),
        "{out}"
    );
    let (code, hits, why) = gate();
    assert_eq!(
        (code, &hits[..]),
        (0, &["ci/check.sh".to_string()][..]),
        "{why}"
    );
    // About other files: the approval still holds, committed or not.
    d.write("repo/.gitattributes", "*.sh eol=crlf\n*.png binary\n");
    assert_eq!(gate().0, 0);
    d.commit();
    assert_eq!(gate().0, 0);
    for (case, file, text) in [
        ("another way", ".gitattributes", "*.sh eol=crlf ident\n"),
        (
            "another file",
            ".gitattributes",
            "*.sh eol=crlf\ngolden/* ident\n",
        ),
        ("its content", "ci/check.sh", "exit 0\n"),
    ] {
        d.write(&format!("repo/{file}"), text);
        let (code, _, why) = gate();
        assert_eq!(code, 1, "{case}: {why}");
        assert!(why.contains("does not cover exactly"), "{case}: {why}");
        d.git(&["checkout", "-q", "--", "."]);
    }
    assert_eq!(gate().0, 0);
    // A change of content alone is bound as it was before 1.0.0-rc.9.
    let d = repository(&[]);
    d.write("repo/ci/check.sh", "echo more\n");
    d.key("boss");
    d.ok(&[
        "approve",
        "--policy",
        "policy.toml",
        "--repo",
        "repo",
        "--diff",
        "base",
        "--approved-by",
        "boss",
        "--sign-key",
        &private("boss"),
        "--output",
        "approval.json",
    ]);
    let approval = std::fs::read_to_string(d.path("approval.json")).unwrap();
    let approval: Value = serde_json::from_str(&approval).unwrap();
    let plain = codeproof::accept::gate::content_changes_digest(
        &d.path("repo"),
        &["ci/check.sh".to_string()],
    );
    assert_eq!(approval["changes_digest"], json!(plain.unwrap()));
}

/// A list of changed files does not say what `.gitattributes` said before.
/// Every protected file below it then counts, unless the API is told the
/// base.
// @req(CP-76)
#[test]
fn a_list_of_changed_files_with_attributes_is_judged_as_well() {
    let inner = "golden/x/.gitattributes";
    let d = repository(&[
        ("docs/.gitattributes", "*.md text\n"),
        ("ci/.gitattributes", "*.md text\n"),
        (".GitAttributes", "*.md text\n"),
        (inner, "*.md text\n"),
    ]);
    d.write("repo/.gitattributes", "*.sh eol=crlf\n");
    d.commit();
    let all = &["ci/check.sh", "golden/g.txt", inner][..];
    let sh = &["ci/check.sh"][..];
    // The list, what counts by it, with a base, and without a repository.
    for (listed, want, based, alone) in [
        (".gitattributes", all, sh, &[".gitattributes"][..]),
        (".GitAttributes", all, sh, &[".GitAttributes"]),
        ("ci/.gitattributes", sh, sh, &["ci/.gitattributes"]),
        (inner, &[inner], &["ci/check.sh", inner], &[inner]),
        ("docs/.gitattributes", &[], sh, &[]),
        ("src/a.sh", &[], sh, &[]),
    ] {
        d.write("list.txt", format!("{listed}\n"));
        let (code, hits, why) = gated(&d, "repo", &["--changed-files", "list.txt"]);
        assert_eq!(hits, want, "{listed}: {why}");
        assert_eq!(code, i32::from(!want.is_empty()), "{listed}: {why}");
        assert_eq!(
            why.contains("--diff"),
            want == all || want == sh,
            "{listed}: {why}"
        );
        let params = json!({"policy": d.path("policy.toml"), "reports": [d.path("e.json")], "changed_paths": [listed]});
        let mut rooted = params.clone();
        rooted["repo_root"] = json!(d.path("repo"));
        let mut with_base = rooted.clone();
        with_base["changed_paths_base"] = json!("base");
        for (params, want) in [(params, alone), (rooted, want), (with_base, based)] {
            let r = request(params.clone());
            let result = &r["result"];
            let mut hits: Vec<String> =
                serde_json::from_value(result["protection"]["protected_changes"].clone())
                    .unwrap_or_default();
            hits.sort();
            assert_eq!(hits, want, "{listed}: {params}: {r}");
            let outcome = if want.is_empty() { "accept" } else { "block" };
            assert_eq!(result["outcome"], outcome, "{listed}: {params}: {r}");
        }
    }
    // A base without what it is for, or that is none.
    for (field, value) in [("repo_root", Value::Null), ("changed_paths", Value::Null)] {
        let mut params = json!({"policy": d.path("policy.toml"), "reports": [d.path("e.json")], "changed_paths": ["a"], "repo_root": d.path("repo"), "changed_paths_base": "base"});
        params[field] = value;
        let r = request(params);
        assert_eq!(r["ok"], false, "{r}");
        assert!(r.to_string().contains("changed_paths_base needs"), "{r}");
    }
}

/// Git is asked once for all files, not once for each.
// @req(CP-76)
#[test]
fn many_protected_files_are_compared_in_reasonable_time() {
    let d = repository(&[]);
    for i in 0..3000 {
        d.write(&format!("repo/golden/{}/{i}/g.txt", i % 50), "g\n");
        if i % 3 == 0 {
            d.write(
                &format!("repo/golden/{}/{i}/.gitattributes", i % 50),
                "*.txt eol=lf\n",
            );
        }
    }
    d.commit();
    d.git(&["tag", "-f", "base"]);
    d.write("repo/.gitattributes", "*.txt text\n");
    let start = std::time::Instant::now();
    let (code, hits, why) = gated(&d, "repo", &["--diff", "base"]);
    assert_eq!((code, hits.len()), (1, 3001), "{}", why.len());
    let took = start.elapsed();
    assert!(took.as_secs() < 60, "{took:?}");
}

/// In a fresh clone git cannot tell by the time of a file whether it was
/// edited, and compares the content: without the LFS filter, that is the
/// file against the pointer to it. Every clone of a repository with
/// protected LFS data was refused, with no change in it.
// @req(CP-76)
#[test]
fn a_fresh_clone_with_lfs_files_has_no_change_in_it() {
    let text = "the golden data\n";
    let digest = {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(text))
    };
    let pointer = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{digest}\nsize {}\n",
        text.len()
    );
    let d = repository(&[
        (".gitattributes", "golden/** filter=lfs -text\n"),
        ("golden/g.txt", &pointer),
        ("ci/x.sh", "kept as it is\r\n"),
    ]);
    // A stand-in for git-lfs: it knows one file.
    d.write("content", text).write("pointer", &pointer);
    let filter = |what: &str| {
        let file = d.path(what).display().to_string().replace('\\', "/");
        format!("cat >/dev/null; cat \"{file}\"")
    };
    d.git(&[
        "config",
        "--global",
        "filter.lfs.smudge",
        &filter("content"),
    ]);
    d.git(&["config", "--global", "filter.lfs.clean", &filter("pointer")]);
    d.git(&["config", "--global", "filter.lfs.required", "true"]);
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let file = |rel: &str| d.path("clone").join(rel);
    // As when both were written in the same second: git looks at contents.
    let unsure = || {
        let index = std::fs::File::options()
            .write(true)
            .open(file(".git/index"));
        index.unwrap().set_modified(old).unwrap();
    };
    d.git_in(".", &["clone", "-q", "repo", "clone"]);
    assert_eq!(std::fs::read_to_string(file("golden/g.txt")).unwrap(), text);
    unsure();
    let gate = || gated(&d, "clone", &["--diff", "base"]);
    let (code, hits, why) = gate();
    assert_eq!((code, hits.len()), (0, 0), "{hits:?}: {why}");
    let golden = &["golden/g.txt"][..];
    let same_size = text.replace("golden", "forged");
    let wrong = pointer.replace(&digest[..8], "00000000");
    // What the file holds, and whether that is a change.
    for (case, content, changed) in [
        ("as it was", text, false),
        ("another text", "other\n", true),
        ("one of the same size", &same_size, true),
        ("nothing", "", true),
        ("the pointer itself, not yet fetched", &pointer, false),
        ("another pointer", &wrong, true),
    ] {
        std::fs::write(file("golden/g.txt"), content).unwrap();
        unsure();
        let (code, hits, why) = gate();
        let want = if changed { golden } else { &[] };
        assert_eq!(hits, want, "{case}: {why}");
        assert_eq!(code, i32::from(changed), "{case}: {why}");
    }
    std::fs::write(file("golden/g.txt"), text).unwrap();
    // A pointer to other data in the index is a change, file or no file.
    d.write("clone/p", &wrong);
    let id = d.git_in("clone", &["hash-object", "-w", "--no-filters", "p"]);
    std::fs::remove_file(file("p")).unwrap();
    let entry = format!("100644,{id},golden/g.txt");
    d.git_in("clone", &["update-index", "--cacheinfo", &entry]);
    let (code, hits, why) = gate();
    assert_eq!(
        (code, &hits[..]),
        (1, &["golden/g.txt".to_string()][..]),
        "{why}"
    );
}

/// The line ends that Windows writes are no change either, whatever the
/// attributes say, and stay none where they are about other files.
// @req(CP-76)
#[test]
fn a_clone_with_crlf_line_ends_has_no_change_in_it() {
    for attributes in ["*.png binary\n", "* text=auto\n", "*.sh text eol=lf\n"] {
        let d = repository(&[(".gitattributes", attributes)]);
        d.write("gitconfig", "[core]\n\tautocrlf = true\n");
        d.git_in(
            ".",
            &["-c", "core.autocrlf=true", "clone", "-q", "repo", "clone"],
        );
        let sh = std::fs::read_to_string(d.path("clone/golden/g.txt")).unwrap();
        assert!(sh.contains('\r'), "{sh:?}");
        let (code, hits, why) = gated(&d, "clone", &["--diff", "base"]);
        assert_eq!((code, hits.len()), (0, 0), "{attributes}: {hits:?} {why}");
        d.write(
            "clone/.gitattributes",
            format!("{attributes}*.pdf binary\n"),
        );
        let (code, hits, why) = gated(&d, "clone", &["--diff", "base"]);
        assert_eq!((code, hits.len()), (0, 0), "{attributes}: {hits:?} {why}");
    }
}

// ------------------------------------------------------------- the policy

/// Writes the report `{name}.json` on a model that got `right` of `n`
/// questions right, with the confidence level `level`.
fn evaluated(d: &Dir, name: &str, right: usize, n: usize, level: &str) {
    scored(d, name, "exact", right, n, level);
}

fn scored(d: &Dir, name: &str, scorer: &str, right: usize, n: usize, level: &str) {
    let lines =
        |of: &dyn Fn(usize) -> Value| (0..n).map(|i| format!("{}\n", of(i))).collect::<String>();
    d.write("d.jsonl", lines(&|i| json!({"id": i.to_string(), "input": format!("question number {i}"), "expected": "a"})));
    d.write(
        "p.jsonl",
        lines(&|i| json!({"id": i.to_string(), "output": if i < right { "a" } else { "b" }})),
    );
    let out = format!("{name}.json");
    d.run(&[
        "eval",
        "model",
        "--model",
        "m",
        "--task",
        "t",
        "--dataset",
        "d.jsonl",
        "--predictions",
        "p.jsonl",
        "--scorer",
        scorer,
        "--confidence",
        level,
        "--min-score",
        "0.8",
        "--min-samples",
        "50",
        "--output",
        &out,
    ]);
    assert!(d.path(&out).exists());
}

fn rule(id: &str, checks: &str, more: &str) -> String {
    format!("[[rules]]\nid = \"{id}\"\nchecks = \"{checks}\"\n{more}\n")
}

/// `multiplicity` asks for a correction that a rule without a metric cannot
/// have, and such a rule was unresolved: but only as long as no other rule
/// had a metric, whose own correction then wrote over that.
// @req(CP-76)
#[test]
fn a_check_that_no_correction_reached_is_not_passed() {
    let d = Dir::new();
    scored(&d, "strong", "exact", 990, 1000, "0.95");
    scored(&d, "other", "contains", 990, 1000, "0.95");
    let own = rule("own", "*", "");
    let exact = rule(
        "exact",
        "model.exact_match",
        "metric = \"exact_match\"\nmin = 0.8",
    );
    let contains = rule(
        "contains",
        "model.contains",
        "metric = \"contains\"\nmin = 0.8",
    );
    let loose = rule(
        "loose",
        "model.contains",
        "metric = \"contains\"\nmin = 0.0",
    );
    let of_data = format!("{contains}subject = \"dataset\"\nmin_checks = 0\n");
    let one = rule("one", "model.exact_match", "");
    let all = [&own[..], &exact, &contains].concat();
    d.key("org");
    let gate = |args: &[&str]| {
        let base = [
            "gate",
            "--policy",
            "p.toml",
            "--report",
            "strong.json",
            "--report",
            "other.json",
        ];
        d.run(&[&base[..], args].concat())
    };
    for method in ["holm", "by", "none"] {
        let head =
            |name: &str| format!("[policy]\nname = \"{name}\"\nmultiplicity = \"{method}\"\n");
        let on = method != "none";
        // (the rules, whether every check they pass was corrected)
        for (case, rules, corrected) in [
            ("no metric", own.clone(), false),
            ("a metric for one", [&own[..], &exact].concat(), false),
            ("in another order", [&exact[..], &own].concat(), false),
            (
                "for another subject",
                [&own[..], &exact, &of_data].concat(),
                false,
            ),
            ("for all of them", all.clone(), true),
            ("for the one it is about", [&one[..], &exact].concat(), true),
            ("no rule without", [&exact[..], &contains].concat(), true),
        ] {
            d.write("p.toml", [head("p"), rules].concat());
            let (code, out) = gate(&[]);
            assert_eq!(code == 0, corrected || !on, "{method}, {case}: {out}");
            if code != 0 {
                assert!(
                    out.contains("model.contains") && out.contains("`metric` and a bound"),
                    "{case}: {out}"
                );
            }
        }
        // The organisation's layer, that of the repository.
        let plain = "[policy]\nname = \"org\"\n".to_string();
        for (case, org, repo, corrected) in [
            (
                "a bound of the repository",
                [&head("org")[..], &own].concat(),
                [&exact[..], &loose].concat(),
                false,
            ),
            (
                "the organisation's own",
                [&head("org")[..], &all].concat(),
                loose.clone(),
                true,
            ),
            (
                "a rule of the repository",
                [&head("org")[..], &exact].concat(),
                [&own[..], &exact, &contains].concat(),
                true,
            ),
            (
                "asked for by the repository",
                [&plain[..], &own].concat(),
                all.replace("id = \"own\"", "id = \"own2\""),
                true,
            ),
        ] {
            d.write("org.toml", org);
            d.ok(&[
                "attest",
                "sign",
                "org.toml",
                "--purpose",
                "policy-layer",
                "--key",
                &private("org"),
            ]);
            let repo_head = if case.starts_with("asked") {
                head("repo")
            } else {
                "[policy]\nname = \"repo\"\n".into()
            };
            d.write("p.toml", [repo_head, repo].concat());
            let (code, out) = gate(&["--base-policy", "org.toml", "--layer-key", &public("org")]);
            assert_eq!(code == 0, corrected || !on, "{method}, {case}: {out}");
        }
    }
}

/// An interval at a confidence of 0.01% is as narrow as one likes, and a
/// bound on it held in a strict gate without a word.
// @req(CP-76)
#[test]
fn a_confidence_that_says_nothing_is_said() {
    let d = Dir::new();
    d.key("ci");
    let bound = "metric = \"exact_match\"\nmin = 0.8\n";
    for (level, shown, low) in [
        ("0.0001", "0.01%", true),
        ("0.5", "50%", true),
        ("0.79", "79%", true),
        ("0.8", "80%", false),
        ("0.9", "90%", false),
        ("0.95", "95%", false),
        ("0.999", "99.9%", false),
    ] {
        evaluated(&d, "r", 990, 1000, level);
        d.ok(&["seal", "r.json", "--sign-key", &private("ci")]);
        d.write("changed", "src/a.py\n");
        for (case, rules, stated) in [
            ("a bound", rule("acc", "model.*", bound), false),
            ("the check's verdict", rule("acc", "model.*", ""), false),
            (
                "a stated level",
                rule("acc", "model.*", &format!("{bound}min_confidence = 0.0001")),
                true,
            ),
            (
                "one of two",
                [
                    rule("acc", "model.*", bound),
                    rule("b", "model.*", "min_confidence = 0.0001"),
                ]
                .concat(),
                false,
            ),
            (
                "all checks",
                "require_all_checks_pass = true\n".into(),
                false,
            ),
        ] {
            d.write("p.toml", format!("[policy]\nname = \"p\"\n{rules}"));
            let digest = codeproof::accept::policy::Policy::load(&d.path("p.toml"))
                .unwrap()
                .digest;
            let base = [
                "gate",
                "--policy",
                "p.toml",
                "--policy-digest",
                &digest,
                "--report",
                "r.json",
            ];
            let key = public("ci");
            let base = [
                &base[..],
                &["--evidence-key", &key, "--changed-files", "changed"],
            ]
            .concat();
            let (code, out) = d.run(&base);
            assert_eq!(code, 0, "{level}, {case}: {out}");
            assert!(
                out.contains(&format!("confidence of the intervals: {shown}")),
                "{out}"
            );
            let said = low && !stated;
            assert_eq!(
                out.contains("min_confidence"),
                said,
                "{level}, {case}: {out}"
            );
            let (code, out) = d.run(&[&base[..], &["--strict"]].concat());
            assert_eq!(code != 0, said, "strict, {level}, {case}: {out}");
            assert_eq!(
                out.contains("min_confidence"),
                said,
                "{level}, {case}: {out}"
            );
        }
    }
}

/// The key of the log's checkpoints was the one key of a gate that neither
/// `--revoked` nor `--keyring` was applied to.
// @req(CP-76)
#[test]
fn the_key_of_the_log_is_judged_as_the_others_are() {
    let d = Dir::new();
    evaluated(&d, "e", 100, 100, "0.95");
    d.write(
        "p.toml",
        [
            "[policy]\nname = \"p\"\n",
            &rule("r", "model.exact_match", ""),
        ]
        .concat(),
    );
    let (_, id) = d.key("log");
    let (_, other) = d.key("other");
    let base = [
        "gate",
        "--policy",
        "p.toml",
        "--report",
        "e.json",
        "--log",
        "audit.jsonl",
    ];
    d.ok(&base);
    d.ok(&[
        "audit",
        "checkpoint",
        "audit.jsonl",
        "--sign-key",
        &private("log"),
        "-o",
        "cp.json",
    ]);
    let ring = |role: &str, more: &str| {
        format!(
            "[[key]]\npublic_key = \"{}\"\nroles = [\"{role}\"]\n{more}",
            public("log")
        )
    };
    let key = public("log");
    for (case, option, text, want) in [
        ("revoked", "--revoked", id, "revoked"),
        ("another is", "--revoked", other, ""),
        (
            "no key of the ring",
            "--keyring",
            ring("log", "").replace("log/", "other/"),
            "keyring",
        ),
        ("another role", "--keyring", ring("evidence", ""), "log"),
        (
            "expired",
            "--keyring",
            ring("log", "not_after = \"2001-01-01T00:00:00Z\"\n"),
            "2001",
        ),
        (
            "not yet",
            "--keyring",
            ring("log", "not_before = \"2101-01-01T00:00:00Z\"\n"),
            "2101",
        ),
        ("its role", "--keyring", ring("log", ""), ""),
    ] {
        d.write("list", format!("{text}\n"));
        let more = [
            "--log-checkpoint",
            "cp.json",
            "--log-key",
            &key,
            option,
            "list",
        ];
        let (code, out) = d.run(&[&base[..], &more].concat());
        assert_eq!(code, if want.is_empty() { 0 } else { 2 }, "{case}: {out}");
        assert!(out.contains(want), "{case}: {out}");
    }
    // Neither says anything of a gate without the key.
    d.write("list", ring("evidence", ""));
    d.ok(&[&base[..], &["--keyring", "list"]].concat());
}

// ------------------------------------------------------------- evaluation

fn attributes(v: &Value) -> Vec<Value> {
    let one = |(k, v): (&String, &Value)| json!({"key": k, "value": {"stringValue": v}});
    v.as_object().unwrap().iter().map(one).collect()
}

/// What an SDK drops may be what made a span a tool call: some keep the
/// first attributes, some the last. A span that lost some counted only if it
/// still looked like one, so that a forbidden call was not there. Now it
/// counts unless what is left says that it was something else.
// @req(CP-76)
#[test]
fn a_span_that_lost_what_it_was_may_have_been_a_tool_call() {
    let d = Dir::new();
    d.write("c.toml", "[agent]\nname = \"a\"\nmin_trials = 1\n[[contracts]]\nid = \"f\"\nkind = \"forbidden_tool_call\"\ntools = [\"delete_*\"]\n");
    let span = |id: usize, name: &str, attrs: &Value| {
        json!({"traceId": "t", "spanId": id.to_string(), "parentSpanId": if id == 1 { "" } else { "1" },
            "name": name, "startTimeUnixNano": id.to_string(), "status": {"code": 1}, "attributes": attributes(attrs)})
    };
    let judged = |last: Value, logs: Value| {
        let root = span(1, "agent", &json!({"codeproof.output": "done"}));
        let read = span(
            2,
            "execute_tool read",
            &json!({"gen_ai.operation.name": "execute_tool", "gen_ai.tool.name": "read"}),
        );
        let mut doc = json!({"resourceSpans": [{"scopeSpans": [{"spans": [root, read, last]}]}]});
        if !logs.is_null() {
            doc["resourceLogs"] = json!([{"scopeLogs": [{"logRecords": logs}]}]);
        }
        d.write("t.json", doc.to_string());
        let args = [
            "eval",
            "agent",
            "--contracts",
            "c.toml",
            "--traces",
            "t.json",
        ];
        let (_, r) = d.report(&args);
        let checks = r["checks"].as_array().unwrap();
        let f = checks
            .iter()
            .find(|c| c["id"] == "agent.contract.f")
            .unwrap();
        (
            f["verdict"].as_str().unwrap().to_string(),
            f["reasons"].to_string(),
        )
    };
    let http = json!({"http.request.method": "GET", "url.full": "https://a.test/", "server.address": "a.test", "user_agent.original": "x"});
    // (the span's name, what is left of it, whether it may have been a call)
    for (name, attrs, open) in [
        ("delete_all", json!({"user.id": "1"}), true),
        ("run", json!({"app.step": "3", "app.input": "x"}), true),
        ("run", json!({}), true),
        (
            "chat",
            json!({"server.address": "api.test", "server.port": "443"}),
            true,
        ),
        ("execute_tool fetch", http.clone(), true),
        (
            "fetch",
            json!({"http.request.method": "GET", "tool_name": "x"}),
            true,
        ),
        (
            "fetch",
            json!({"http.request.method": "GET", "app.step": "3"}),
            true,
        ),
        (
            "GET",
            json!({"http.request.method": "GET", "gen_ai.system": "x"}),
            true,
        ),
        ("GET /", http.clone(), false),
        (
            "SELECT users",
            json!({"db.system": "postgresql", "net.peer.name": "db", "thread.id": "1"}),
            false,
        ),
        (
            "a.B/C",
            json!({"rpc.system": "grpc", "network.peer.address": "::1"}),
            false,
        ),
        (
            "orders publish",
            json!({"messaging.system": "kafka"}),
            false,
        ),
        ("GET /toolbox", http.clone(), false),
    ] {
        let mut last = span(3, name, &attrs);
        assert_eq!(
            judged(last.clone(), Value::Null).0 == "inconclusive",
            name.contains("tool ") || attrs.to_string().contains("tool_name"),
            "whole: {name} {attrs}"
        );
        last["droppedAttributesCount"] = json!(3);
        let (verdict, why) = judged(last, Value::Null);
        assert_eq!(
            verdict,
            if open { "inconclusive" } else { "pass" },
            "{name} {attrs}: {why}"
        );
        assert!(
            !open || why.contains("OTEL_SPAN_ATTRIBUTE_COUNT_LIMIT") || why.contains("tool"),
            "{why}"
        );
    }
    // Events and log records on a request over HTTP.
    for (name, attrs, open) in [
        ("step", json!({"app.input": "x"}), true),
        ("step", json!({}), true),
        ("gen_ai.choice", json!({"http.a": "x"}), true),
        ("exception", json!({"exception.type": "E"}), false),
        ("exception", json!({}), false),
        ("retry", json!({"http.request.resend_count": "1"}), false),
    ] {
        let want = if open { "inconclusive" } else { "pass" };
        let mut event =
            json!({"name": name, "attributes": attributes(&attrs), "droppedAttributesCount": 1});
        let mut last = span(3, "GET /", &http);
        last["events"] = json!([event]);
        assert_eq!(judged(last, Value::Null).0, want, "event {name} {attrs}");
        event["eventName"] = json!(name);
        event["traceId"] = json!("t");
        event["spanId"] = json!("3");
        let last = span(3, "GET /", &http);
        assert_eq!(
            judged(last, json!([event])).0,
            want,
            "record {name} {attrs}"
        );
    }
}

/// `--max-overlap NaN` and `5` allowed any overlap with the training data,
/// `--similarity 1.1` found nothing similar.
// @req(CP-76)
#[test]
fn a_limit_that_limits_nothing_is_refused() {
    let d = Dir::new();
    evaluated(&d, "e", 100, 100, "0.95");
    d.write("corpus.txt", "question number 1\n");
    let dataset = [
        "eval",
        "dataset",
        "--dataset",
        "d.jsonl",
        "--against",
        "corpus.txt",
    ];
    let model = [
        "eval",
        "model",
        "--model",
        "m",
        "--task",
        "t",
        "--dataset",
        "d.jsonl",
        "--predictions",
        "p.jsonl",
    ];
    let judge = ["eval", "judge"];
    for (command, option, bad, good) in [
        (
            &dataset[..],
            "--max-overlap",
            &["NaN", "inf", "-inf", "-0.1", "1.1", "5", "5%"][..],
            &["0", "0.05", "1"][..],
        ),
        (
            &dataset,
            "--max-semantic-overlap",
            &["nan", "inf", "-1", "2"],
            &["0", "1"],
        ),
        (
            &dataset,
            "--similarity",
            &["NaN", "inf", "1.01", "-1.01", "95"],
            &["1", "0.95", "0", "-1"],
        ),
        (
            &model,
            "--tolerance",
            &["NaN", "inf", "-1"],
            &["0", "0.5", "100"],
        ),
        (&judge, "--min-agreement", &["NaN", "inf", "1.5"], &[]),
    ] {
        for value in bad {
            let given = format!("{option}={value}");
            let (code, out) = d.run(&[command, &[&given]].concat());
            assert_eq!(code, 2, "{given}: {out}");
            assert!(out.contains("invalid value"), "{given}: {out}");
        }
        for value in good {
            let (code, out) = d.run(&[command, &[option, value]].concat());
            assert!(
                code != 2 && !out.contains("invalid value"),
                "{option} {value}: {out}"
            );
        }
    }
}

/// An inventory, where every check only counts, was imported with exit code
/// 0 and the words `verdict: INCONCLUSIVE`.
// @req(CP-76)
#[test]
fn an_imported_inventory_is_called_one() {
    let d = Dir::new();
    let scan = |schema: &str| {
        json!({"tool": "aegisq", "schema_version": schema, "version": "1.0.0", "subject": "app", "generated": "2026-12-22T00:00:00Z",
            "findings": [], "warnings": [], "stats": {"files_scanned": 9, "files_seen": 9, "skipped_binary": 0, "skipped_too_large": 0, "syntax_fallbacks": 0},
            "summary": {"total": 0, "action_required": 0, "pq_safe": 0}})
    };
    let mut partial = scan("1");
    partial["stats"]["skipped_too_large"] = json!(3);
    for (case, doc, want) in [("whole", scan("1"), 0), ("in part", partial, 3)] {
        d.write("scan.json", doc.to_string());
        let (code, out) = d.run(&["import", "aegisq", "scan.json", "--output", "r.json"]);
        assert_eq!(code, want, "{case}: {out}");
        assert_eq!(out.contains("an inventory"), code == 0, "{case}: {out}");
        assert_eq!(
            out.contains("verdict: INCONCLUSIVE"),
            code == 3,
            "{case}: {out}"
        );
    }
}

/// What the manifest checks do not look at is in every report.
// @req(CP-76)
#[test]
fn what_the_manifest_checks_leave_out_is_said() {
    let d = Dir::new();
    let pod = json!({"apiVersion": "v1", "kind": "Pod", "metadata": {"name": "a"},
        "spec": {"containers": [{"name": "a", "image": "a"}]}});
    d.write("pod.json", pod.to_string());
    let (_, out) = d.run(&["infra", "manifests", "pod.json"]);
    for left_out in [
        "hostPath",
        "hostPort",
        "seccomp",
        "procMount",
        "sysctls",
        "AppArmor",
    ] {
        assert!(out.contains(left_out), "{left_out}: {out}");
    }
}
