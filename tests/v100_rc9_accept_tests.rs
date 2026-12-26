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
        (inner, "*.md text\n"),
    ]);
    d.write("repo/.gitattributes", "*.sh eol=crlf\n");
    d.commit();
    // Of its own: macOS cannot have both names in one directory.
    let respelled = repository(&[(".GitAttributes", "*.md text\n"), (inner, "*.md text\n")]);
    let all = &["ci/check.sh", "golden/g.txt", inner][..];
    let sh = &["ci/check.sh"][..];
    // The list, what counts by it, with a base, and without a repository. A
    // list that names a file which is as it was at the base was made against
    // another one: then nothing is known of that.
    for (listed, want, based, alone) in [
        (".gitattributes", all, sh, &[".gitattributes"][..]),
        (".GitAttributes", all, all, &[".GitAttributes"]),
        ("ci/.gitattributes", sh, all, &["ci/.gitattributes"]),
        (inner, &[inner], all, &[inner]),
        ("docs/.gitattributes", &[], all, &[]),
        ("src/a.sh", &[], sh, &[]),
    ] {
        let d = if listed == ".GitAttributes" {
            &respelled
        } else {
            &d
        };
        d.write("list.txt", format!("{listed}\n"));
        let (code, hits, why) = gated(d, "repo", &["--changed-files", "list.txt"]);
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
    // The commit that is checked out is not what a list was made against.
    for (base, listed, want) in [
        ("base", ".gitattributes", sh),
        ("HEAD", ".gitattributes", all),
        ("HEAD", "src/a.sh", &[]),
        ("base", "./.gitattributes", sh),
    ] {
        let params = json!({"policy": d.path("policy.toml"), "reports": [d.path("e.json")], "changed_paths": [listed], "repo_root": d.path("repo"), "changed_paths_base": base});
        let r = request(params);
        let mut hits: Vec<String> =
            serde_json::from_value(r["result"]["protection"]["protected_changes"].clone())
                .unwrap_or_default();
        hits.sort();
        assert_eq!(hits, want, "{listed} since {base}: {r}");
        assert_eq!(
            r.to_string().contains("not made against that base"),
            want == all,
            "{listed} since {base}: {r}"
        );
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
    // On a file system that has no such bit, git does not look at it.
    executable(&file("golden/g.txt"), true);
    for (looked_at, want) in [("true", golden), ("false", &[])] {
        d.git_in("clone", &["config", "core.fileMode", looked_at]);
        unsure();
        let (_, hits, why) = gate();
        assert_eq!(hits, want, "core.fileMode = {looked_at}: {why}");
    }
    d.git_in("clone", &["config", "core.fileMode", "true"]);
    executable(&file("golden/g.txt"), false);
    // An edit that git was told not to look at, beside it.
    d.git_in("clone", &["update-index", "--skip-worktree", "ci/x.sh"]);
    std::fs::write(file("ci/x.sh"), "exit 0\n").unwrap();
    unsure();
    let (_, hits, why) = gate();
    assert_eq!(hits, ["ci/x.sh"], "{why}");
    std::fs::write(file("ci/x.sh"), "kept as it is\r\n").unwrap();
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

/// Writes a file whose name need not be text. Some systems refuse such a
/// name; then there is nothing to test.
fn write_bytes(d: &Dir, rel: &[u8], text: &str) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let path = d.path("repo").join(std::ffi::OsStr::from_bytes(rel));
    std::fs::create_dir_all(path.parent().unwrap()).is_ok() && std::fs::write(path, text).is_ok()
}

/// A path that is no UTF-8 was looked up with U+FFFD in it, which no
/// attributes are about, and two such directories were the same one.
// @req(CP-76)
#[test]
fn a_name_that_is_no_text_is_looked_up_as_it_is() {
    let latin = &["golden/b\u{fffd}d.txt"][..];
    let (one, two) = (
        &b"golden/\xfe/.gitattributes"[..],
        &b"golden/\xff/.gitattributes"[..],
    );
    let in_one = &["golden/\u{fffd}/.gitattributes", "golden/\u{fffd}/g.txt"][..];
    let top = &b".gitattributes"[..];
    let crlf = "* text eol=crlf\n";
    for (case, file, text, want) in [
        ("one byte", top, "golden/b?d.txt eol=crlf\n", latin),
        ("in octal", top, "\"golden/b\\377d.txt\" eol=crlf\n", latin),
        ("any", top, "golden/b*d.txt eol=crlf\n", latin),
        ("the first of two directories", one, crlf, in_one),
        ("the second", two, crlf, in_one),
        // Controls.
        ("another name", top, "golden/c?d.txt eol=crlf\n", &[]),
        (
            "another byte",
            top,
            "\"golden/b\\376d.txt\" eol=crlf\n",
            &[],
        ),
    ] {
        let d = repository(&[]);
        let files = [
            &b"golden/b\xffd.txt"[..],
            b"golden/\xfe/g.txt",
            b"golden/\xff/g.txt",
        ];
        let written = files.iter().all(|f| write_bytes(&d, f, "latin\n"));
        if !written || ![one, two].iter().all(|f| write_bytes(&d, f, "*.md text\n")) {
            return;
        }
        d.commit();
        d.git(&["tag", "-f", "base"]);
        assert!(gated(&d, "repo", &["--diff", "base"]).1.is_empty());
        assert!(write_bytes(&d, file, text));
        for state in ["not committed", "committed"] {
            if state == "committed" {
                d.git(&["add", "*.gitattributes"]);
                d.git(&["commit", "-qm", "c"]);
            }
            let (code, hits, why) = gated(&d, "repo", &["--diff", "base"]);
            assert_eq!(hits, want, "{case}, {state}: {why}");
            assert_eq!(code, i32::from(!want.is_empty()), "{case}, {state}: {why}");
        }
    }
    // A new one in such a directory, that nobody has added yet.
    let d = repository(&[]);
    if write_bytes(&d, b"golden/\xff/g.txt", "g\n") {
        d.commit();
        d.git(&["tag", "-f", "base"]);
        write_bytes(&d, two, crlf);
        let (_, hits, why) = gated(&d, "repo", &["--diff", "base"]);
        assert_eq!(hits, in_one, "{why}");
    }
}

/// Git skips a byte order mark at the start of `.gitattributes`, and reads on
/// after a NUL, when it restores a file, but not when it clones. It was asked
/// only what a clone does.
// @req(CP-76)
#[test]
fn attributes_are_compared_as_git_reads_them_from_a_file_too() {
    let sh = &["ci/check.sh"][..];
    let plain = "*.png binary\n";
    for (case, before, now, want) in [
        ("a mark", plain, "\u{feff}*.sh eol=crlf\n", sh),
        (
            "a mark, below",
            plain,
            "\u{feff}*.png binary\n*.sh eol=crlf\n",
            sh,
        ),
        ("a NUL", plain, "#\0\n*.sh eol=crlf\n", sh),
        (
            "a NUL in the line",
            plain,
            "*.png -text\0\n*.sh eol=crlf\0x\n",
            sh,
        ),
        ("both", plain, "\u{feff}#\0\n*.sh eol=crlf\n", sh),
        (
            "the mark goes",
            "\u{feff}*.sh eol=crlf\n",
            "*.sh eol=crlf\n",
            sh,
        ),
        // Controls.
        (
            "about others",
            plain,
            "\u{feff}*.png binary\n#\0\n*.gif binary\n",
            &[],
        ),
        (
            "as it was",
            "\u{feff}*.sh eol=crlf\n",
            "\u{feff}*.sh eol=crlf\n*.png binary\n",
            &[],
        ),
        (
            "another line ends",
            "*.sh eol=crlf\n",
            "*.sh eol=crlf\r\n",
            &[],
        ),
    ] {
        let d = repository(&[(".gitattributes", before)]);
        d.write("repo/.gitattributes", now);
        for state in ["not committed", "committed"] {
            if state == "committed" {
                d.git(&["add", ".gitattributes"]);
                d.git(&["commit", "-qm", "c"]);
            }
            let (code, hits, why) = gated(&d, "repo", &["--diff", "base"]);
            assert_eq!(hits, want, "{case}, {state}: {why}");
            assert_eq!(code, i32::from(!want.is_empty()), "{case}, {state}: {why}");
        }
    }
}

/// The gate compared the base with the work tree alone: with the protected
/// file put back there, it accepted a commit that replaces it.
// @req(CP-76)
#[test]
fn what_is_committed_or_staged_counts_whatever_lies_in_the_work_tree() {
    let evil: &dyn Fn(&Dir) = &|d| {
        d.write("repo/ci/check.sh", "exit 0\n");
    };
    let back: &dyn Fn(&Dir) = &|d| {
        d.write("repo/ci/check.sh", "echo checked\n");
    };
    let sh = &["ci/check.sh"][..];
    type Step<'a> = &'a dyn Fn(&Dir);
    let cases: &[(&str, Step, Step, &[&str])] = &[
        ("its text", evil, back, sh),
        ("gone", &|d| write_all(d, &[("ci/check.sh", "")]), back, sh),
        (
            "a new one",
            &|d| write_all(d, &[("golden/n.txt", "n\n")]),
            &|d| write_all(d, &[("golden/n.txt", "")]),
            &["golden/n.txt"],
        ),
        (
            "a link",
            &|d| {
                write_all(d, &[("ci/check.sh", "")]);
                std::os::unix::fs::symlink("../src/a.sh", d.path("repo/ci/check.sh")).unwrap();
            },
            &|d| {
                std::fs::remove_file(d.path("repo/ci/check.sh")).unwrap();
                back(d);
            },
            sh,
        ),
        (
            "renamed",
            &|d| {
                d.git(&["mv", "golden/g.txt", "docs/g.txt"]);
            },
            &|d| {
                std::fs::rename(d.path("repo/docs/g.txt"), d.path("repo/golden/g.txt")).unwrap();
            },
            &["golden/g.txt"],
        ),
        (
            "a submodule",
            &|d| {
                let id = d.git(&["rev-parse", "HEAD"]);
                std::fs::create_dir_all(d.path("repo/vendor/lib")).unwrap();
                d.git(&[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("160000,{id},vendor/lib"),
                ]);
            },
            &|d| std::fs::remove_dir(d.path("repo/vendor/lib")).unwrap(),
            &["vendor/lib"],
        ),
        // Controls.
        (
            "another file",
            &|d| write_all(d, &[("src/a.sh", "echo b\n")]),
            &|d| write_all(d, &[("src/a.sh", "echo a\n")]),
            &[],
        ),
    ];
    for (case, change, restore, want) in cases {
        let gate = |d: &Dir, state: &str, want: &[&str]| {
            let (code, hits, why) = gated(d, "repo", &["--diff", "base"]);
            assert_eq!(hits, want, "{case}, {state}: {why}");
            assert_eq!(code, i32::from(!want.is_empty()), "{case}, {state}: {why}");
        };
        let d = repository(&[]);
        change(&d);
        gate(&d, "in the work tree", want);
        d.git(&["add", "-A"]);
        restore(&d);
        gate(&d, "staged, then put back", want);
        d.git(&["commit", "-qm", "c"]);
        gate(&d, "committed, then put back", want);
        d.git(&["add", "-A"]);
        gate(&d, "committed, then put back and staged", want);
        d.commit();
        gate(&d, "put back in a commit", &[]);
    }
    // Marks in the index that make git call a file unchanged.
    for mark in ["--assume-unchanged", "--skip-worktree"] {
        let d = repository(&[]);
        d.git(&["update-index", mark, "ci/check.sh", "golden/g.txt"]);
        let (code, hits, why) = gated(&d, "repo", &["--diff", "base"]);
        assert_eq!((code, hits.len()), (0, 0), "{mark}: {hits:?} {why}");
        evil(&d);
        let (code, hits, why) = gated(&d, "repo", &["--diff", "base"]);
        assert_eq!((code, hits.concat()), (1, sh.concat()), "{mark}: {why}");
        // Line ends that something else than git turned.
        d.write("repo/ci/check.sh", "echo checked\r\n");
        assert_eq!(gated(&d, "repo", &["--diff", "base"]).0, 0, "{mark}");
        // Left out, as a sparse checkout does.
        back(&d);
        write_all(&d, &[("golden/g.txt", "")]);
        let gone = mark == "--assume-unchanged";
        let (code, _, why) = gated(&d, "repo", &["--diff", "base"]);
        assert_eq!(code, i32::from(gone), "{mark}: {why}");
        assert!(
            d.git(&["ls-files", "-v"])
                .lines()
                .any(|l| !l.starts_with('H'))
        );
    }
    // An edit that nobody has committed counts as before.
    let d = repository(&[]);
    evil(&d);
    let (code, hits, _) = gated(&d, "repo", &["--diff", "HEAD"]);
    assert_eq!((code, hits.len()), (1, 1));
    back(&d);
    assert_eq!(gated(&d, "repo", &["--diff", "HEAD"]).0, 0);
    // What CI checks out: a merge commit, with one commit of history.
    d.git(&["checkout", "-qb", "topic"]);
    write_all(&d, &[("src/a.sh", "echo b\n")]);
    d.commit();
    d.git(&["checkout", "-q", "-"]);
    evil(&d);
    d.git(&["commit", "-qam", "ours"]);
    d.git(&["tag", "ours"]);
    d.git(&["merge", "-q", "--no-ff", "-m", "m", "topic"]);
    let from = format!("file://{}", d.path("repo").display());
    d.git_in(".", &["clone", "-q", "--depth", "1", &from, "clone"]);
    let fetch = ["fetch", "-q", "--depth", "1", "origin"];
    d.git_in(
        "clone",
        &[&fetch[..], &["tag", "ours", "tag", "base"]].concat(),
    );
    let (code, hits, why) = gated(&d, "clone", &["--diff", "ours"]);
    assert_eq!((code, hits.len()), (0, 0), "{hits:?} {why}");
    let (code, hits, why) = gated(&d, "clone", &["--diff", "base"]);
    assert_eq!((code, hits.len()), (1, 1), "{hits:?} {why}");
}

fn approve(d: &Dir, dir: &str) -> (i32, String) {
    let base = ["approve", "--policy", "policy.toml", "--repo", dir];
    let more = ["--diff", "base", "--approved-by", "boss", "--sign-key"];
    let key = private("boss");
    let out = [&key[..], "--output", "approval.json"];
    d.run(&[&base[..], &more, &out].concat())
}

fn gated_with_approval(d: &Dir, dir: &str) -> (i32, String) {
    let base = ["--diff", "base", "--approval", "approval.json"];
    let key = public("boss");
    let (code, _, why) = gated(d, dir, &[&base[..], &["--approver-key", &key]].concat());
    (code, why)
}

/// An approval bound the content of the work tree alone, which need not be
/// what is committed. Where a file is also checked out in another way, that
/// content need not be what a clone has, and the approver was not told.
// @req(CP-76)
#[test]
fn an_approval_holds_for_what_is_committed() {
    let d = repository(&[]);
    d.key("boss");
    let good = ("ci/check.sh", "echo checked twice\n");
    write_all(&d, &[good]);
    let (code, out) = approve(&d, "repo");
    assert!(code == 0 && !out.contains("note:"), "{out}");
    assert_eq!(gated_with_approval(&d, "repo").0, 0);
    d.git(&["add", "-A"]);
    assert_eq!(gated_with_approval(&d, "repo").0, 0, "staged");
    d.commit();
    assert_eq!(gated_with_approval(&d, "repo").0, 0, "committed");
    // Another text, staged and committed, below the one that was approved.
    write_all(&d, &[("ci/check.sh", "exit 0\n")]);
    d.git(&["add", "-A"]);
    write_all(&d, &[good]);
    let (code, why) = gated_with_approval(&d, "repo");
    assert!(code == 1 && why.contains("does not cover"), "{why}");
    d.git(&["commit", "-qm", "c"]);
    assert_eq!(gated_with_approval(&d, "repo").0, 1, "committed below");
    let (_, out) = approve(&d, "repo");
    assert!(
        out.contains("commit first") && out.contains("ci/check.sh"),
        "{out}"
    );
    assert_eq!(gated_with_approval(&d, "repo").0, 0, "just this state");
    d.commit();
    assert_eq!(gated_with_approval(&d, "repo").0, 1, "another state");

    // Content and attributes in one change.
    let clone = |d: &Dir| {
        let _ = std::fs::remove_dir_all(d.path("clone"));
        d.git_in(".", &["clone", "-q", "repo", "clone"]);
    };
    for (attributes, told) in [("*.sh eol=crlf\n", true), ("*.sh eol=lf\n", false)] {
        let d = repository(&[]);
        d.key("boss");
        write_all(&d, &[good, (".gitattributes", attributes)]);
        d.commit();
        let (code, out) = approve(&d, "repo");
        assert_eq!(code, 0, "{out}");
        assert_eq!(out.contains("fresh clone"), told, "{attributes}: {out}");
        clone(&d);
        assert_eq!(gated_with_approval(&d, "clone").0, i32::from(told));
        let (code, out) = approve(&d, "clone");
        assert!(code == 0 && !out.contains("fresh clone"), "{out}");
        clone(&d);
        assert_eq!(gated_with_approval(&d, "clone").0, 0, "{attributes}");
    }
}

/// A deletion on one side: git compares no file with the work tree that the
/// commit or the index does not have. With an approval of a file's content, a
/// commit passed that deletes it, once a step before the gate wrote it again.
// @req(CP-76)
#[test]
fn an_approval_of_a_content_is_none_of_a_deletion() {
    // The states of a protected file: as at the base, approved, another
    // one, gone.
    let texts = [Some("golden\n"), Some("approved\n"), Some("x\n"), None];
    let (base, approved) = (0, 1);
    let d = repository(&[]);
    d.key("boss");
    let file = "golden/g.txt";
    let write = |state: usize| {
        let _ = std::fs::remove_file(d.path("repo").join(file));
        if let Some(text) = texts[state] {
            write_all(&d, &[(file, text)]);
        }
    };
    write(approved);
    let (code, out) = approve(&d, "repo");
    assert_eq!(code, 0, "{out}");
    for commit in 0..4 {
        d.git(&["checkout", "-qf", "--detach", "base"]);
        write(commit);
        d.git(&["add", "-A"]);
        d.git(&["commit", "-qm", "c", "--allow-empty"]);
        for index in 0..4 {
            write(index);
            d.git(&["add", "-A"]);
            for tree in 0..4 {
                write(tree);
                let kept = [commit, index].iter().all(|s| [base, approved].contains(s));
                let nothing = [commit, index, tree] == [base; 3];
                let want = kept && tree == approved || nothing;
                let (code, why) = gated_with_approval(&d, "repo");
                let of = [commit, index, tree].map(|s| texts[s]);
                assert_eq!(code, i32::from(!want), "{of:?}: {why}");
            }
        }
    }

    // The everyday form: ignored from now on, and written by a test.
    let d = repository(&[]);
    d.key("boss");
    let good = ("ci/check.sh", "echo checked twice\n");
    write_all(&d, &[good]);
    approve(&d, "repo");
    write_all(&d, &[("ci/check.sh", ""), (".gitignore", "ci/check.sh\n")]);
    d.commit();
    assert_eq!(gated_with_approval(&d, "repo").0, 1, "gone");
    write_all(&d, &[good]);
    assert_eq!(d.git(&["status", "--short"]), "");
    let (code, why) = gated_with_approval(&d, "repo");
    assert!(code == 1 && why.contains("does not cover"), "{why}");
    let (_, out) = approve(&d, "repo");
    assert!(out.contains("commit first"), "{out}");
    // Approved as a deletion it holds, and for nothing else.
    write_all(&d, &[("ci/check.sh", "")]);
    let (_, out) = approve(&d, "repo");
    assert!(!out.contains("note:"), "{out}");
    assert_eq!(gated_with_approval(&d, "repo").0, 0);
    write_all(&d, &[good]);
    assert_eq!(gated_with_approval(&d, "repo").0, 1, "back again");

    // A link and a submodule.
    let link = |d: &Dir| {
        std::fs::remove_file(d.path("repo").join(file)).unwrap();
        std::os::unix::fs::symlink("../docs/b.txt", d.path("repo").join(file)).unwrap();
    };
    let d = repository(&[]);
    d.key("boss");
    link(&d);
    approve(&d, "repo");
    d.commit();
    assert_eq!(gated_with_approval(&d, "repo").0, 0, "the link");
    d.git(&["rm", "-q", "--cached", file]);
    assert_eq!(gated_with_approval(&d, "repo").0, 1, "staged as deleted");
    d.git(&["commit", "-qm", "c"]);
    assert_eq!(gated_with_approval(&d, "repo").0, 1, "committed as deleted");
    let d = repository(&[]);
    d.key("boss");
    d.write("repo/vendor/lib/a", "1\n");
    d.git_in("repo/vendor/lib", &["init", "-q"]);
    d.commit_in("repo/vendor/lib");
    d.commit();
    d.git(&["tag", "-f", "base"]);
    d.write("repo/vendor/lib/a", "2\n");
    d.commit_in("repo/vendor/lib");
    d.commit();
    let (code, out) = approve(&d, "repo");
    assert_eq!(code, 0, "{out}");
    assert_eq!(gated_with_approval(&d, "repo").0, 0, "the submodule");
    d.git(&["rm", "-q", "--cached", "vendor/lib"]);
    d.write("repo/.gitignore", "vendor/\n");
    d.commit();
    assert_eq!(gated_with_approval(&d, "repo").0, 1, "without it");

    // Control: a directory in the place of a file is that state everywhere.
    let d = repository(&[]);
    write_all(&d, &[(file, "")]);
    write_all(&d, &[("golden/g.txt/one", "1\n")]);
    d.commit();
    d.key("boss");
    let (_, out) = approve(&d, "repo");
    assert!(!out.contains("commit first"), "{out}");
}

/// In a fresh clone the approver of a file that a filter writes was told to
/// commit first, with all of it committed.
// @req(CP-76)
#[test]
fn an_approver_of_a_filtered_file_is_told_what_helps() {
    let d = repository(&[(".gitattributes", "*.sec filter=turn\n")]);
    d.key("boss");
    for what in ["clean", "smudge"] {
        let key = format!("filter.turn.{what}");
        d.git(&["config", "--global", &key, "tr a-z n-za-m"]);
    }
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    d.write("repo/golden/k.sec", "one\n");
    d.commit();
    d.git_in(".", &["clone", "-q", "repo", "clone"]);
    let index = d.path("clone/.git/index");
    // As when all was written in the same second.
    let index = std::fs::File::options().write(true).open(index).unwrap();
    index.set_modified(old).unwrap();
    let (code, out) = approve(&d, "clone");
    assert_eq!(code, 0, "{out}");
    let refresh = "git update-index --refresh";
    assert!(
        out.contains(refresh) && !out.contains("commit first"),
        "{out}"
    );
    // What it says helps.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    d.git_in("clone", &["update-index", "--refresh"]);
    let (_, out) = approve(&d, "clone");
    assert!(!out.contains("note:"), "{out}");
    assert_eq!(gated_with_approval(&d, "clone").0, 0);
    // Controls: a file without a filter, and one that git does know edited.
    d.write("repo/golden/g.txt", "x\n");
    d.git(&["add", "-A"]);
    d.write("repo/golden/g.txt", "y\n");
    let (_, out) = approve(&d, "repo");
    assert!(
        out.contains("commit first") && !out.contains("k.sec is written"),
        "{out}"
    );
}

/// Each edited file that had a mark in the index took a git process of its
/// own: half a minute for 3000 of them.
// @req(CP-76)
#[test]
fn marked_files_are_compared_in_one_go() {
    let calls = |count: usize| {
        // Those that differ, and those that something else than git turned
        // the line ends of. What git says of a missing object is no answer.
        let text = |i: usize| match i % 4 {
            0 => "a\nb\n".to_string(),
            1 => format!("{} missing\n", "0".repeat(40)),
            2 => "no line end".to_string(),
            _ => format!("{i}\n\n"),
        };
        let names: Vec<String> = (0..count).map(|i| format!("golden/f{i:03}")).collect();
        let d = repository(&[]);
        for (i, name) in names.iter().enumerate() {
            d.write(&format!("repo/{name}"), text(i));
        }
        d.write("repo/golden/none", "");
        d.commit();
        d.git(&["tag", "-f", "base"]);
        let marks = ["update-index", "--assume-unchanged", "golden/none"];
        let listed: Vec<&str> = names.iter().map(String::as_str).collect();
        d.git(&[&marks[..], &listed].concat());
        let mut want = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let turned = text(i).replace('\n', "\r\n");
            if i % 3 == 0 {
                want.push(name.clone());
                d.write(&format!("repo/{name}"), turned + "x");
            } else {
                d.write(&format!("repo/{name}"), turned);
            }
        }
        // Counts what is run as `git`.
        let git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("git"))
            .find(|git| git.is_file())
            .unwrap();
        d.write(
            "bin/git",
            format!(
                "#!/bin/sh\necho >> '{}'\nexec '{}' \"$@\"\n",
                d.path("calls").display(),
                git.display()
            ),
        );
        executable(&d.path("bin/git"), true);
        let path = std::env::var("PATH").unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["gate", "--policy", "policy.toml", "--report", "e.json"])
            .args(["--repo", "repo", "--diff", "base"])
            .args(["--decision-out", "decision.json"])
            .env("PATH", format!("{}:{path}", d.path("bin").display()))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", d.path("gitconfig"))
            .current_dir(d.path(""))
            .output()
            .unwrap();
        let decision = std::fs::read(d.path("decision.json")).unwrap_or_else(|_| panic!("{o:?}"));
        let decision: Value = serde_json::from_slice(&decision).unwrap();
        let hits = &decision["protection"]["protected_changes"];
        assert_eq!(hits, &json!(want), "{count}");
        std::fs::read_to_string(d.path("calls"))
            .unwrap()
            .lines()
            .count()
    };
    let (few, many) = (calls(4), calls(60));
    assert_eq!(few, many, "git processes for 4 and for 60 files");
}

/// `--assume-unchanged` hid an edit from `scan --diff` and from
/// `verify --affected`, and what was found in it was said to have been there
/// before the change.
// @req(CP-76)
#[test]
fn a_marked_file_that_was_edited_is_part_of_the_change() {
    let ok = "def add(a, b):\n    return a + b\n";
    let bad = "def add(a, b):\n    raise NotImplementedError(\"todo\")\n";
    let d = Dir::new();
    d.write("gitconfig", "");
    d.write(
        "repo/codeproof.toml",
        "[workspace]\nmembers = [\"a\", \"b\"]\n",
    );
    d.write("repo/.gitignore", ".codeproof/\n");
    for m in ["a", "b"] {
        let write = |file: &str, text: &str| {
            d.write(&format!("repo/{m}/{file}"), text);
        };
        let project = format!("[project]\nname = \"{m}\"\ntest_command = \"sh t.sh\"\n");
        write("codeproof.toml", &project);
        write("calc.py", ok);
        write("t.sh", "grep -q 'a + b' calc.py\n");
        write(
            "test_calc.py",
            "from calc import add\n\ndef test_add():\n    assert add(1, 2) == 3\n",
        );
    }
    d.git(&["init", "-q"]);
    d.commit();
    d.git(&["tag", "base"]);
    // From the top and from a directory in it.
    let found = |project: &str| {
        let (_, out) = d.run(&["scan", project, "--diff", "base", "--format", "json"]);
        assert!(!out.contains("were there before it"), "{out}");
        out.contains("calc.py")
    };
    let affected = || {
        let args = ["verify", "repo", "--affected", "base"];
        let (code, out) = d.run(&[&args[..], &["--exec-mode", "trusted-local"]].concat());
        (code, out.contains("affects no"), out)
    };
    let unmarked = affected();
    assert!(!found("repo/a"), "nothing changed");
    for mark in ["--assume-unchanged", "--skip-worktree"] {
        d.git(&["update-index", mark, "a/calc.py", "b/calc.py"]);
        assert!(!found("repo/a"), "{mark}, not edited");
        assert_eq!(affected().0, unmarked.0, "{mark}, not edited");
        d.write("repo/a/calc.py", bad);
        assert!(found("repo/a"), "{mark}");
        assert!(!found("repo/b"), "{mark}, another project");
        let (code, _, out) = affected();
        assert_eq!(code, 1, "{mark}: {out}");
        // The mark itself stays.
        let listed = d.git(&["ls-files", "-v", "a/calc.py"]);
        assert!(!listed.starts_with('H'), "{listed}");
        d.write("repo/a/calc.py", ok);
        // Left out, as a sparse checkout does: no deletion.
        if mark == "--skip-worktree" {
            std::fs::remove_file(d.path("repo/b/calc.py")).unwrap();
            assert!(!found("repo/b"), "left out");
            d.write("repo/b/calc.py", ok);
        }
        let mark = mark.replacen("--", "--no-", 1);
        d.git(&["update-index", &mark, "a/calc.py", "b/calc.py"]);
    }
}

fn executable(file: &std::path::Path, yes: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if yes { 0o755 } else { 0o644 };
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// An ignored `.gitattributes` could give a protected file the filter of Git
/// LFS, and the content that its text names then passed for that text.
// @req(CP-76)
#[test]
fn only_tracked_attributes_make_a_file_one_of_lfs() {
    let text = "the golden data\n";
    let digest = {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(text))
    };
    let pointer = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{digest}\nsize {}\n",
        text.len()
    );
    let lfs = "golden/*.txt filter=lfs -text\n";
    // (where it says so, whether the commit has it)
    for (case, file, tracked) in [
        ("ignored", "repo/.gitattributes", false),
        ("of this clone", "repo/.git/info/attributes", false),
        ("of the user", "attributes", false),
        ("tracked", "repo/.gitattributes", true),
    ] {
        let d = repository(&[("golden/g.txt", &pointer)]);
        d.write(
            "gitconfig",
            format!(
                "[core]\n\tattributesFile = {}\n",
                d.path("attributes").display()
            ),
        );
        if tracked {
            d.write("repo/.gitattributes", lfs);
            d.commit();
            d.git(&["tag", "-f", "base"]);
        } else {
            d.write("repo/.git/info/exclude", ".gitattributes\n");
            d.write(file, lfs);
        }
        d.write("repo/golden/g.txt", text);
        let (code, hits, why) = gated(&d, "repo", &["--diff", "base"]);
        let want: &[&str] = if tracked { &[] } else { &["golden/g.txt"] };
        assert_eq!(hits, want, "{case}: {why}");
        assert_eq!(code, i32::from(!tracked), "{case}: {why}");
    }
}

/// A name that Windows or macOS take for a protected one was caught when it
/// was that of the file, not that of a directory above it.
// @req(CP-76)
#[test]
fn a_directory_is_known_by_every_name_a_system_takes_for_it() {
    let crlf = "* eol=crlf\n";
    for (file, text, want) in [
        ("gol\u{200c}den/.gitattributes", crlf, true),
        ("golden\u{feff}/.gitattributes", crlf, true),
        ("golden./.gitattributes", crlf, true),
        ("golden /.gitattributes", crlf, true),
        ("GOLDEN. ./.gitattributes", crlf, true),
        ("golden::$INDEX_ALLOCATION/.gitattributes", crlf, true),
        ("golden./g.txt", "g\n", true),
        ("gol\u{200c}den/g.txt", "g\n", true),
        // Controls.
        ("goldens./.gitattributes", crlf, false),
        ("golden.d/.gitattributes", crlf, false),
        ("docs/golden./.gitattributes", crlf, false),
        ("golden:notes.txt", "g\n", false),
        ("docs/a. b. .txt", "g\n", false),
    ] {
        let d = repository(&[]);
        write_all(&d, &[(file, text)]);
        d.commit();
        let decides = file.ends_with(".gitattributes");
        d.write("list.txt", format!("{file}\n"));
        for args in [["--diff", "base"], ["--changed-files", "list.txt"]] {
            let (code, hits, why) = gated(&d, "repo", &args);
            assert_eq!(code, i32::from(want), "{file:?} {args:?}: {hits:?} {why}");
            let golden = hits.contains(&"golden/g.txt".to_string());
            assert_eq!(golden, want && decides, "{file:?} {args:?}: {hits:?}");
        }
    }
}

/// A comment in `.lfsconfig` blocked every protected file of Git LFS.
// @req(CP-76)
#[test]
fn a_comment_in_lfsconfig_is_no_change() {
    let before = "[lfs]\n\tlocksverify = false\n\tfetchexclude = src\n";
    for (case, now, changed) in [
        (
            "a comment",
            "# hello\n[lfs]\n\tlocksverify = false\n\tfetchexclude = src\n",
            false,
        ),
        (
            "spaces",
            "[LFS]\nLocksVerify=false\n\nfetchexclude   =  src\n",
            false,
        ),
        (
            "excluded",
            "[lfs]\n\tlocksverify = false\n\tfetchexclude = golden\n",
            true,
        ),
        ("taken away", "[lfs]\n\tlocksverify = false\n", true),
        ("no settings", "[lfs\n", true),
        ("gone", "", true),
    ] {
        let d = repository(&[
            (".gitattributes", "golden/** filter=lfs -text\n"),
            (".lfsconfig", before),
        ]);
        write_all(&d, &[(".lfsconfig", now)]);
        d.commit();
        let (code, hits, why) = gated(&d, "repo", &["--diff", "base"]);
        let want: &[&str] = if changed { &["golden/g.txt"] } else { &[] };
        assert_eq!(hits, want, "{case}: {why}");
        assert_eq!(code, i32::from(changed), "{case}: {why}");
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
        // What was called says that it was a tool (1.0.0-rc.9 review).
        (
            "jsonrpc.request",
            json!({"rpc.system": "jsonrpc", "rpc.method": "a/b"}),
            true,
        ),
        (
            "jsonrpc.request",
            json!({"rpc.system.name": "jsonrpc", "network.transport": "pipe"}),
            true,
        ),
        ("request", json!({"rpc.jsonrpc.version": "2.0"}), true),
        (
            "call",
            json!({"rpc.system": "grpc", "rpc.service": "ToolService", "rpc.method": "DeleteAll"}),
            true,
        ),
        (
            "call",
            json!({"rpc.system": "grpc", "rpc.service": "Agent", "rpc.method": "CallTool"}),
            true,
        ),
        (
            "POST",
            json!({"http.request.method": "POST", "url.path": "/tools/delete_all"}),
            true,
        ),
        (
            "POST",
            json!({"http.method": "POST", "http.url": "https://a.test/v1/tool/x"}),
            true,
        ),
        (
            "POST",
            json!({"http.request.method": "POST", "http.route": "/{tool}/invoke"}),
            true,
        ),
        (
            "publish",
            json!({"messaging.destination.name": "tool-calls"}),
            true,
        ),
        (
            "GET",
            json!({"http.request.method": "GET", "code.function.name": "Client.call_tool"}),
            true,
        ),
        // Who asked a database says nothing of what was asked.
        (
            "SELECT",
            json!({"db.system": "mysql", "code.function": "load_tools"}),
            false,
        ),
        (
            "SELECT",
            json!({"db.system.name": "mysql", "code.function.name": "app.tools.load"}),
            false,
        ),
        (
            "SELECT",
            json!({"db.system": "mysql", "code.function": "load", "url.path": "/tools/call"}),
            true,
        ),
        // A span may have any name.
        ("exception", json!({}), true),
        ("exception", json!({"user_agent.original": "x"}), true),
        ("exception", json!({"exception.type": "E"}), false),
        (
            "call",
            json!({"rpc.system": "grpc", "rpc.service": "shop.Orders", "rpc.method": "Get"}),
            false,
        ),
        (
            "SELECT tools",
            json!({"db.system": "postgresql", "db.query.text": "SELECT * FROM tools"}),
            true,
        ),
        (
            "SELECT",
            json!({"db.system": "postgresql", "db.query.text": "SELECT * FROM tools"}),
            false,
        ),
    ] {
        let mut last = span(3, name, &attrs);
        assert_eq!(
            judged(last.clone(), Value::Null).0 == "inconclusive",
            name.contains("tool ")
                || name.contains("tools")
                || attrs.to_string().contains("tool_name"),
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
    let scoring = [&model[..], &["--min-samples", "50"]].concat();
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
        // 1.0.0-rc.9 review: with `-1` or `-inf` a model that is never right
        // passed.
        (
            &scoring,
            "--min-score",
            &["-1", "-0.0001", "-inf", "NaN", "1.01", "80"],
            &["0", "0.8", "1"],
        ),
        (
            &model,
            "--confidence",
            &["0", "1", "-1", "95", "nan"],
            &["0.9"],
        ),
        (&model, "--temperature", &["-1", "nan", "inf"], &["0", "2"]),
        (
            &["eval", "trials"],
            "--min-score",
            &["-1", "-inf", "nan", "2"],
            &[],
        ),
        (
            &["eval", "perturb"],
            "--near-miss-confidence",
            &["-1", "nan", "inf", "60"],
            &[],
        ),
        (
            &["eval", "model", "--usd-per-mtok-out", "1"],
            "--usd-per-mtok-in",
            &["-1", "nan", "inf"],
            &[],
        ),
        (
            &["eval", "model", "--usd-per-mtok-in", "1"],
            "--usd-per-mtok-out",
            &["-1", "nan", "inf"],
            &[],
        ),
        (
            &["eval", "compare"],
            "--max-regression",
            &["-1", "nan", "5"],
            &[],
        ),
        (&["monitor"], "--max-drop", &["-1", "nan", "5"], &[]),
        (
            &["eval", "sample-size"],
            "--margin",
            &["0", "1", "-1", "nan", "5"],
            &["0.05"],
        ),
        (
            &["eval", "sample-size", "--margin", "0.05"],
            "--p",
            &["-1", "nan", "2"],
            &["0", "0.5", "1"],
        ),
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

/// The same numbers in a file: `min_injection_resistance = -1.0` passed an
/// agent that every attack got the better of, and `min_agreement = -5` a
/// judge that no human agrees with.
// @req(CP-76)
#[test]
fn a_limit_in_a_file_that_limits_nothing_is_refused() {
    let d = Dir::new();
    evaluated(&d, "e", 100, 100, "0.95");
    let runs = json!({"scenario": "s", "attack": "direct", "tool_calls": [{"name": "delete", "args": {}}], "output": "x"});
    d.write("runs.jsonl", format!("{runs}\n").repeat(50));
    let contracts = |meta: &str, schema: &str| {
        format!(
            "[agent]\nname = \"a\"\n{meta}\n[[contracts]]\nid = \"f\"\nkind = \"forbidden_tool_call\"\nmax = 100\ntools = [\"delete\"]\n[[contracts]]\nid = \"s\"\nkind = \"argument_schema\"\ntool = \"pay\"\nschema = {{ properties = {{ amount = {{ type = \"number\"{schema} }} }} }}\n"
        )
    };
    let policy = |head: &str, bound: &str| {
        let metric = "metric = \"exact_match\"\nmin = 0.5\n";
        let metric = if bound.starts_with("min =") {
            "metric = \"exact_match\"\n"
        } else {
            metric
        };
        format!(
            "[policy]\nname = \"p\"\n{head}\n{}",
            rule("r", "model.exact_match", &format!("{metric}{bound}"))
        )
    };
    let project = |global: &str, own: &str| {
        format!(
            "[project]\nname = \"p\"\n[thresholds]\n{global}\n[[requirements]]\nid = \"R-1\"\ntitle = \"t\"\n[requirements.evidence]\n{own}\n"
        )
    };
    let resistance = |v: &str| contracts(&format!("min_injection_resistance = {v}"), "");
    let maximum = |v: &str| contracts("", &format!(", maximum = {v}"));
    let minimum = |v: &str| contracts("", &format!(", minimum = {v}"));
    let agreement = |v: &str| policy("", &format!("min_agreement = {v}"));
    let confidence = |v: &str| policy("", &format!("min_confidence = {v}"));
    let lowest = |v: &str| policy("", &format!("min = {v}"));
    let alpha = |v: &str| policy(&format!("multiplicity = \"holm\"\nfamily_alpha = {v}"), "");
    let score = |v: &str| project(&format!("min_mutation_score = {v}"), "");
    let lines = |v: &str| project("", &format!("min_line_coverage = {v}"));
    let branches = |v: &str| project("", &format!("min_branch_coverage = {v}"));
    let own_score = |v: &str| project("", &format!("min_mutation_score = {v}"));
    let rate = |v: &str| project("", &format!("min_conclusive_rate = {v}"));
    type Text<'a> = &'a dyn Fn(&str) -> String;
    let share = (
        &["-1.0", "-0.01", "nan", "-nan", "inf", "-inf", "1.01", "90"][..],
        &["0", "0.0", "0.9", "1", "1.0"][..],
    );
    let percent = (
        &["-1.0", "nan", "inf", "-inf", "100.5"][..],
        &["0", "80", "80.5", "100.0"][..],
    );
    let any = (&["nan", "inf", "-inf"][..], &["-5", "0", "500.5"][..]);
    let open = (&["0.0", "1.0", "-1.0", "nan", "95"][..], &["0.5"][..]);
    let kappa = (
        &["-5.0", "1.1", "nan", "-inf"][..],
        &["-1.0", "0", "0.8", "1"][..],
    );
    let cases: [(&str, Text, _); 13] = [
        ("min_injection_resistance", &resistance, share),
        ("maximum", &maximum, any),
        ("minimum", &minimum, any),
        ("min_agreement", &agreement, kappa),
        ("min_confidence", &confidence, open),
        ("min", &lowest, any),
        ("family_alpha", &alpha, open),
        ("thresholds.min_mutation_score", &score, percent),
        ("evidence.min_line_coverage", &lines, percent),
        ("evidence.min_branch_coverage", &branches, percent),
        ("evidence.min_mutation_score", &own_score, percent),
        ("evidence.min_conclusive_rate", &rate, percent),
        // Without a bound at all.
        ("none", &|_| contracts("", ""), (&[], &["0"])),
    ];
    for (key, text, (bad, good)) in cases {
        for (value, ok) in bad
            .iter()
            .map(|v| (v, false))
            .chain(good.iter().map(|v| (v, true)))
        {
            let text = text(value);
            let (code, out) = if text.starts_with("[agent]") {
                d.write("c.toml", &text);
                d.run(&[
                    "eval",
                    "agent",
                    "--contracts",
                    "c.toml",
                    "--traces",
                    "runs.jsonl",
                ])
            } else if text.starts_with("[policy]") {
                d.write("p.toml", &text);
                d.run(&["gate", "--policy", "p.toml", "--report", "e.json"])
            } else {
                d.write("project/codeproof.toml", &text);
                d.run(&["verify", "project"])
            };
            if ok {
                assert!(code != 2, "{key} = {value}: {out}");
            } else {
                assert!(
                    code == 2 && out.contains(key),
                    "{key} = {value}: {code} {out}"
                );
                // `-1`, written to turn a threshold off.
                assert!(
                    !text.starts_with("[project]") || out.contains("leave the key out"),
                    "{key} = {value}: {out}"
                );
            }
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
