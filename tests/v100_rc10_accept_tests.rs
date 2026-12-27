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
// @req(CP-77)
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
// @req(CP-77)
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
// @req(CP-77)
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
// @req(CP-77)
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
    // The same by another name of the repository: macOS has one for all that
    // is in `/tmp` and `/var`.
    std::os::unix::fs::symlink("repo", d.path("alias")).unwrap();
    let alias = format!("-> {}", d.path("alias/shared/v.json").display());
    edit(&d, &[("golden/a.json", &alias)]);
    d.commit();
    d.git(&["tag", "-f", "base"]);
    assert!(!since_base(&d).warnings.contains("link"));
    edit(&d, &[("shared/v.json", "3\n")]);
    assert_eq!(since_base(&d).hits, ["shared/v.json"]);
}

/// A pattern without a fixed beginning was followed through a link to another
/// directory only. One to a directory above it, or to nothing, was passed over
/// in silence (`m/golden -> .` for `**/golden/*.json`), and with two links to
/// one directory the second was not followed to the end.
// @req(CP-77)
#[test]
fn patterns_are_followed_through_links_of_any_direction() {
    let glob = r#""**/golden/*.json""#;
    let x: Edit = ("m/x.json", "1\n");
    let x2: Edit = ("m/x.json", "2\n");
    let s: Edit = ("s/x.json", "1\n");
    let s2: Edit = ("s/x.json", "2\n");
    let above = "a directory that it lies in";
    let nothing = "to nothing that git has";
    // (case, what is protected, at the base, the change, what counts, what is
    // said of a link that is not followed)
    type Case<'a> = (
        &'a str,
        &'a str,
        Edits<'a>,
        Edits<'a>,
        &'a [&'a str],
        &'a str,
    );
    let cases: &[Case] = &[
        (
            "here",
            glob,
            &[x, ("m/golden", "-> .")],
            &[x2],
            &["m/x.json"],
            "",
        ),
        (
            "up",
            glob,
            &[("x.json", "1\n"), ("m/golden", "-> ..")],
            &[("x.json", "2\n")],
            &["x.json"],
            "",
        ),
        (
            "up, stated",
            r#""m/golden/*.json""#,
            &[("x.json", "1\n"), ("m/golden", "-> ..")],
            &[("x.json", "2\n")],
            &["x.json"],
            "",
        ),
        (
            "a sibling",
            glob,
            &[s, ("m/golden", "-> ../s")],
            &[s2],
            &["s/x.json"],
            "",
        ),
        (
            "nothing is there",
            glob,
            &[x, ("m/golden", "-> ../gone")],
            &[x2],
            &[],
            nothing,
        ),
        (
            "in a circle",
            glob,
            &[x, ("m/golden", "-> silver"), ("m/silver", "-> golden")],
            &[x2],
            &[],
            nothing,
        ),
        (
            "out of the repository",
            glob,
            &[x, ("m/golden", "-> ../../other")],
            &[x2],
            &[],
            "out of the repository",
        ),
        (
            "two links",
            r#""a/**/x.json""#,
            &[s, ("t/k", "-> ../s"), ("a/l", "-> ../t")],
            &[s2],
            &["s/x.json"],
            "",
        ),
        (
            "two links, no beginning",
            r#""**/l/*/x.json""#,
            &[s, ("t/k", "-> ../s"), ("a/l", "-> ../t")],
            &[s2],
            &["s/x.json"],
            "",
        ),
        (
            "the second of two on the way",
            r#""a/**/x.json""#,
            &[
                s,
                ("r/x.json", "1\n"),
                ("t/k", "-> ../s"),
                ("a/l", "-> ../t"),
            ],
            &[("t/k", "-> ../r")],
            &["t/k"],
            "",
        ),
        (
            "on the way of a pattern that was looked for there",
            r#""*/*/x.json""#,
            &[("s/d/x.json", "1\n"), ("a", "-> s"), ("b", "-> a")],
            &[("a", "-> t"), ("t/y", "1\n")],
            &["a"],
            "",
        ),
        (
            "begins with a linked directory",
            r#""a/*/x.json""#,
            &[("s/d/x.json", "1\n"), ("a", "-> s")],
            &[("s/d/x.json", "2\n")],
            &["s/d/x.json"],
            "",
        ),
        (
            "two that lead to each other",
            r#""a/**/x.json""#,
            &[s, ("a/l", "-> ../s"), ("s/back", "-> ../a")],
            &[s2],
            &["s/x.json"],
            "",
        ),
        (
            "both protected, one leads back",
            r#""p/a", "q/a""#,
            &[
                ("p/o", "1\n"),
                ("p/a", "-> ../s"),
                ("q/a", "-> ../s"),
                ("s/l", "-> ../p"),
            ],
            &[("p/o", "2\n")],
            &["p/o"],
            "",
        ),
        (
            "all below it",
            r#""golden/**""#,
            &[x, ("golden", "-> .")],
            &[x2],
            &[],
            above,
        ),
        (
            "two patterns, one of which has all there",
            r#""**/golden/*.json", "**/golden/**""#,
            &[x, ("m/golden", "-> .")],
            &[x2],
            &["m/x.json"],
            above,
        ),
        (
            "two patterns, one of which has no word for the link",
            r#""*.lock", "**/golden/*""#,
            &[x, ("m/golden", "-> ../gone"), ("m/other", "-> ../gone")],
            &[x2],
            &[],
            "git has here, so that a change of what is there is not seen: m/golden\"",
        ),
        (
            "CONTROL links of no concern to the patterns",
            r#""*.lock", "**/fixtures.json", "?olden*.json""#,
            &[
                x,
                ("docs/api", "-> ../build/api"),
                ("docs/f.md", "-> gone.md"),
                ("m/golden", "-> gone"),
                ("home", "-> /usr/share/doc"),
            ],
            &[x2],
            &[],
            "",
        ),
        (
            "CONTROL a bare name",
            r#""x.lock""#,
            &[
                x,
                ("m/x.lock", "1\n"),
                ("n/m", "-> ../m"),
                ("m/n", "-> ../n"),
            ],
            &[x2],
            &[],
            "",
        ),
        (
            "CONTROL a glob for a name",
            r#""**/x.lock""#,
            &[
                x,
                ("m/x.lock", "1\n"),
                ("n/m", "-> ../m"),
                ("m/n", "-> ../n"),
                ("m/me", "-> ."),
            ],
            &[x2],
            &[],
            "",
        ),
        (
            "CONTROL not of that name",
            glob,
            &[x, ("m/silver", "-> .")],
            &[x2],
            &[],
            "",
        ),
        (
            "CONTROL a pattern with a beginning",
            r#""a/**/x.json""#,
            &[x, s, ("a/l", "-> ../s"), ("m/golden", "-> .")],
            &[x2],
            &[],
            "",
        ),
    ];
    for (case, protect, before, change, want, told) in cases {
        let d = repository(protect, before);
        edit(&d, change);
        for how in ["in the work tree", "committed"] {
            let said = since_base(&d);
            assert_eq!(said.hits, *want, "{case}, {how}: {}", said.reasons);
            assert_eq!(said.code, i32::from(!want.is_empty()), "{case}, {how}");
            let warned = said.warnings.contains("a link at or above");
            assert_eq!(warned, !told.is_empty(), "{case}: {}", said.warnings);
            assert!(said.warnings.contains(told), "{case}: {}", said.warnings);
            // A pattern that something matches through a link is not misspelt.
            if !want.is_empty() {
                assert!(!said.warnings.contains("matches no file"), "{case}");
            }
            d.commit();
        }
    }
}

/// Packages of one repository that link each other, as package managers lay
/// them out: every way through these links was gone, more than can be
/// counted, and then all of it was protected.
// @req(CP-77)
#[test]
fn packages_that_link_each_other_are_not_protected_for_it() {
    let took = |n: usize, all: bool| {
        let d = repository(
            r#""**/fixtures.lock", "*.snap", "packages/**/golden.json", "packages/p0/x""#,
            &[],
        );
        for i in 0..n {
            for file in ["src/a.py", "src/b.py", "fixtures.lock", "golden.json"] {
                d.write(&format!("repo/packages/p{i}/{file}"), "1\n");
            }
            for j in (0..n).filter(|j| if all { *j != i } else { *j < i }) {
                let link = format!("packages/p{i}/node_modules/p{j}");
                edit(&d, &[(&link, &format!("-> ../../p{j}"))]);
            }
        }
        d.commit();
        d.git(&["tag", "-f", "base"]);
        edit(&d, &[("packages/p1/src/a.py", "2\n")]);
        let start = std::time::Instant::now();
        let said = since_base(&d);
        let took = start.elapsed();
        assert_eq!((said.code, said.hits.len()), (0, 0), "{n}, {all}");
        assert!(!said.warnings.contains("a link at or above"), "{n}, {all}");
        edit(&d, &[("packages/p1/golden.json", "2\n")]);
        assert_eq!(since_base(&d).hits, ["packages/p1/golden.json"]);
        took
    };
    took(16, false);
    let (few, many) = (took(16, true), took(60, true));
    // Fourteen times as many links, and what a busy machine adds.
    let most = few * 60 + std::time::Duration::from_secs(5);
    assert!(many < most, "{few:?}, {many:?}");
}

/// A pattern of many `?` has more to match than can be gone through in a
/// repository whose directories link each other: the gate took minutes and a
/// gigabyte, and then refused a policy that 1.0.0-rc.9 took.
// @req(CP-77)
#[test]
fn a_pattern_that_can_match_in_too_many_ways_is_said() {
    let names = ["core", "api", "ui", "utils", "web", "db", "auth", "cli"];
    let mut links = vec![("m/core/f.py".to_string(), "1\n".to_string())];
    for a in names {
        links.push((format!("m/{a}/v.py"), "1\n".into()));
        let others = names.iter().filter(|b| **b != a);
        links.extend(others.map(|b| (format!("m/{a}/{b}"), format!("-> ../{b}"))));
    }
    let links: Vec<Edit> = links.iter().map(|(p, t)| (&**p, &**t)).collect();
    let many = format!("**/{}.json", "?".repeat(32));
    let long = format!("m/core/{}.json", "n".repeat(32));
    let f: Edit = ("m/core/f.py", "2\n");
    // (case, what is protected, the change, what counts, whether it is said)
    let cases: &[(&str, String, Edit, &[&str], bool)] = &[
        ("through the links", format!("{many:?}"), f, &[], true),
        (
            "itself",
            format!("{many:?}"),
            (&long, "1\n"),
            &[&long],
            true,
        ),
        (
            "beside another pattern",
            format!("{many:?}, \"m/api/core/f.py\""),
            f,
            &["m/core/f.py"],
            true,
        ),
        (
            "CONTROL with a beginning",
            format!("{:?}", many.replace("**", "golden")),
            f,
            &[],
            false,
        ),
        (
            "CONTROL a few",
            format!("{:?}", "**/????.json"),
            f,
            &[],
            false,
        ),
    ];
    for (case, protect, change, want, told) in cases {
        let d = repository(protect, &links);
        edit(&d, &[*change]);
        let start = std::time::Instant::now();
        let said = since_base(&d);
        assert!(start.elapsed().as_secs() < 20, "{case}");
        assert_eq!(said.hits, *want, "{case}: {}", said.reasons);
        assert_eq!(said.code, i32::from(!want.is_empty()), "{case}");
        let what = format!("`{many}` can match in too many ways");
        assert_eq!(
            said.warnings.contains(&what),
            *told,
            "{case}: {}",
            said.warnings
        );
    }
}

/// Links that a change added used up what the gate looks at behind links, and
/// then nothing behind any link was protected: two dozen of them into a deep
/// directory were enough for an ordinary pattern, and the next change of the
/// protected file passed.
// @req(CP-77)
#[test]
fn links_that_a_change_adds_do_not_end_the_protection() {
    let deep = |n: usize| (0..n).map(|i| format!("/d{i}")).collect::<String>();
    let mut files = vec![("data/gold.json".to_string(), "1\n".to_string())];
    files.push(("m/golden".into(), "-> ../data".into()));
    files.extend((0..2500).map(|i| (format!("t{}/f{i}", deep(24)), "1\n".into())));
    let files: Vec<Edit> = files.iter().map(|(p, t)| (&**p, &**t)).collect();
    let links = (0..24).map(|i| (format!("l/k{i}"), format!("-> ../t{}", deep(i))));
    let links: Vec<(String, String)> = links.collect();
    let links: Vec<Edit> = links.iter().map(|(p, t)| (&**p, &**t)).collect();
    let gold: Edit = ("data/gold.json", "2\n");
    let d = repository(r#""**/golden/*.json""#, &files);
    edit(&d, &links);
    d.commit();
    let said = since_base(&d);
    assert_eq!(said.code, 0, "the links alone: {}", said.reasons);
    assert!(!said.warnings.contains("too many"), "{}", said.warnings);
    edit(&d, &[gold]);
    d.commit();
    let names = d.git(&["diff", "--name-only", "base"]);
    d.write("list", names + "\n");
    let list = ["--changed-files", "list"];
    for said in [since_base(&d), gated(&d, &list)] {
        assert_eq!((said.code, said.hits), (1, vec![gold.0.to_string()]));
    }
    d.git(&["tag", "-f", "base", "HEAD~1"]);
    assert_eq!(since_base(&d).hits, [gold.0], "in a second step");
}

/// Where a change makes a pattern one that cannot be gone through, it is not
/// known what the change does to the protected files. One that was so before
/// is not the fault of the change, and would refuse every one from then on.
// @req(CP-77)
#[test]
fn a_change_that_makes_a_pattern_too_wide_needs_approval() {
    let names = ["core", "api", "ui", "utils", "web", "db", "auth", "cli"];
    let files = names.map(|a| (format!("m/{a}/v.py"), "1\n"));
    let files: Vec<Edit> = files.iter().map(|(p, t)| (&**p, *t)).collect();
    let each = names.iter().flat_map(|a| names.iter().map(move |b| (a, b)));
    let links = each.filter(|(a, b)| a != b);
    let links = links.map(|(a, b)| (format!("m/{a}/{b}"), format!("-> ../{b}")));
    let links: Vec<(String, String)> = links.collect();
    let links: Vec<Edit> = links.iter().map(|(p, t)| (&**p, &**t)).collect();
    let v: Edit = ("m/core/v.py", "2\n");
    let why = "without it that was possible";
    let wide = "can match in too many ways";
    let d = repository(&format!("\"**/{}.json\"", "?".repeat(32)), &files);
    d.ok(&["keygen", "--out-dir", "boss"]);
    // CONTROL a change without them.
    edit(&d, &[v]);
    let said = since_base(&d);
    assert_eq!(said.code, 0);
    assert!(!said.warnings.contains(wide), "{}", said.warnings);
    edit(&d, &links);
    for how in ["in the work tree", "committed"] {
        let said = since_base(&d);
        assert_eq!((said.code, said.hits.len()), (1, links.len() + 1), "{how}");
        assert!(said.reasons.contains(why), "{how}: {}", said.reasons);
        let out = approve(&d);
        assert!(out.contains(why), "{how}: {out}");
        let said = with_approval(&d);
        assert_eq!(said.code, 0, "{how}: {}", said.reasons);
        d.commit();
    }
    // A list of changes has no base: what is not in it stands for that.
    let all: Vec<&str> = links.iter().map(|(p, _)| *p).chain([v.0]).collect();
    d.write("list", all.join("\n") + "\n");
    let said = gated(&d, &["--changed-files", "list"]);
    assert_eq!((said.code, said.hits.len()), (1, all.len()));
    d.write("list", format!("{}\n", v.0));
    let listed = gated(&d, &["--changed-files", "list"]);
    d.git(&["tag", "-f", "base"]);
    edit(&d, &[(v.0, "3\n")]);
    for said in [listed, since_base(&d)] {
        assert_eq!(said.code, 0, "it was so before: {}", said.reasons);
        assert!(said.warnings.contains(wide), "{}", said.warnings);
    }
}

/// A file whose name a glob protects became a directory, and its approval
/// bound that the file is gone: what came to lie in the directory later passed.
// @req(CP-77)
#[test]
fn a_directory_whose_files_are_not_protected_is_not_approved_for_a_file() {
    // (case, what is protected, at the base, whether an approval can cover it)
    let cases: &[(&str, &str, Edit, bool)] = &[
        ("a file", r#""**/a""#, ("golden/a", "1\n"), false),
        ("a link", r#""?olden/a""#, ("golden/a", "-> ../v"), false),
        ("CONTROL", r#""golden/*""#, ("golden/a", "1\n"), true),
        ("CONTROL stated", r#""golden/a""#, ("golden/a", "1\n"), true),
    ];
    for (case, protect, before, can) in cases {
        let d = repository(protect, &[("v", "1\n"), *before]);
        d.ok(&["keygen", "--out-dir", "boss"]);
        edit(&d, &[("golden/a", ""), ("golden/a/x", "2\n")]);
        assert_eq!(since_base(&d).code, 1, "{case}");
        if *can {
            approve(&d);
            assert_eq!(with_approval(&d).code, 0, "{case}");
            edit(&d, &[("golden/a/y", "3\n")]);
            assert_eq!(with_approval(&d).code, 1, "{case}: a later file");
            continue;
        }
        let base = ["approve", "--policy", "policy.toml", "--repo", "repo"];
        let more = ["--diff", "base", "--approved-by", "boss", "--sign-key"];
        let key = private("boss");
        let out = [&key[..], "--output", "approval.json"];
        let (code, text) = d.run(&[&base[..], &more, &out].concat());
        assert!(
            code != 0 && text.contains("is a directory"),
            "{case}: {text}"
        );
    }
}

/// A link that a change replaces by a directory was a directory to bind, which
/// cannot be done, so nobody could approve that change.
// @req(CP-77)
#[test]
fn a_link_that_becomes_a_directory_can_be_approved() {
    let v: Edit = ("one/v", "1\n");
    // (case, at the base, the change, a later edit)
    let cases: &[(&str, Edits, Edits, Edit)] = &[
        (
            "on the way",
            &[v, ("cur", "-> one"), ("golden/a", "-> ../cur/v")],
            &[("cur", ""), ("cur/v", "2\n")],
            ("cur/v", "3\n"),
        ),
        (
            "the protected one",
            &[v, ("golden/a", "-> ../one")],
            &[("golden/a", ""), ("golden/a/v", "2\n")],
            ("golden/a/w", "3\n"),
        ),
        (
            "without the file that was behind it",
            &[v, ("cur", "-> one"), ("golden/a", "-> ../cur/v")],
            &[("cur", ""), ("cur/w", "2\n")],
            ("cur/v", "3\n"),
        ),
    ];
    for (case, before, change, later) in cases {
        let d = repository(r#""golden/**""#, before);
        d.ok(&["keygen", "--out-dir", "boss"]);
        edit(&d, change);
        assert_eq!(since_base(&d).code, 1, "{case}");
        for _ in ["in the work tree", "committed"] {
            approve(&d);
            let said = with_approval(&d);
            assert_eq!(said.code, 0, "{case}: {}", said.reasons);
            d.commit();
        }
        edit(&d, &[*later]);
        assert_eq!(with_approval(&d).code, 1, "{case}: a later edit");
    }
    // A list that names the directory alone says nothing of its files.
    let d = repository(r#""golden/**""#, &[v, ("golden/a", "-> ../one")]);
    d.ok(&["keygen", "--out-dir", "boss"]);
    edit(&d, &[("golden/a", ""), ("golden/a/v", "2\n")]);
    approve(&d);
    d.write("list", "golden/a\n");
    let key = public("boss");
    let approval = ["--approval", "approval.json", "--approver-key", &key];
    let base = ["gate", "--policy", "policy.toml", "--report", "e.json"];
    let list = ["--repo", "repo", "--changed-files", "list"];
    let (code, out) = d.run(&[&base[..], &list, &approval].concat());
    assert!(code != 0 && out.contains("cannot be bound"), "{out}");
}

/// The lines that an approval binds are parted by line ends, and a file name
/// can have one: the approval of one such file held for two others.
// @req(CP-77)
#[test]
fn an_approval_of_a_name_with_a_line_end_is_one_of_that_file() {
    let odd = format!("golden/a\tsha256:{}\ngolden/b", sha256("bad\n"));
    let d = repository(r#""golden/**""#, &[]);
    d.ok(&["keygen", "--out-dir", "boss"]);
    edit(&d, &[(&odd, "good\n")]);
    d.commit();
    approve(&d);
    let said = with_approval(&d);
    assert_eq!((said.code, said.hits.len()), (0, 1), "{}", said.reasons);
    std::fs::remove_dir_all(d.path("repo/golden")).unwrap();
    let two = [("golden/a", "bad\n"), ("golden/b", "good\n")];
    edit(&d, &two);
    d.commit();
    let said = with_approval(&d);
    assert_eq!((said.code, said.hits.len()), (1, 2), "{}", said.reasons);
    // And one that was made of the ordinary names before still holds.
    let line = |(path, text): &Edit| format!("{path}\tsha256:{}", sha256(text));
    approve_as_before(&d, &two.iter().map(line).collect::<Vec<_>>());
    assert_eq!(with_approval(&d).code, 0);
}

/// `approve` named five links and how many more there were: the approver is
/// told of each.
// @req(CP-77)
#[test]
fn approve_names_every_link() {
    let d = repository(r#""golden/**""#, &[]);
    d.ok(&["keygen", "--out-dir", "boss"]);
    for i in 0..8 {
        let target = format!("-> ../s/{i}");
        edit(&d, &[(&format!("golden/l{i}"), &target)]);
        edit(&d, &[(&format!("s/{i}"), "1\n")]);
    }
    let out = approve(&d);
    for i in 0..8 {
        let (is, leads) = (
            format!("golden/l{i} is a link to s/{i}"),
            format!("golden/l{i} leads to s/{i}"),
        );
        assert!(out.contains(&is) && out.contains(&leads), "{i}: {out}");
    }
}

/// An approval of a link bound its target's name and not its content, which
/// a later commit could change, and the approver was shown a path as of any
/// file.
// @req(CP-77)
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
// @req(CP-77)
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
// @req(CP-77)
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
// @req(CP-77)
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
// @req(CP-77)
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
            "a new rule, and one of the base about fewer",
            every,
            rule("r", "model.exact_match", ""),
            rule("mine", "model.*", low),
            true,
        ),
        (
            "a new rule, and one of the base about another metric",
            every,
            same("metric = \"other\"\nmin = 0.5"),
            other(low),
            true,
        ),
        (
            "CONTROL a new rule about fewer",
            every,
            rule("r", "model.*", low),
            other("min_confidence = 0.6"),
            false,
        ),
        (
            "CONTROL a new rule, and one of the base that still asks for 80%",
            every,
            same(""),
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
// @req(CP-77)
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
    // A name that was moved to the change itself: that is said, and not where
    // there is a change to look at, or where nothing else was asked for.
    let d = replace("nothing");
    d.git(&["branch", "main2", "HEAD"]);
    for (base, edited, told) in [
        ("main2", false, true),
        ("main2", true, false),
        ("HEAD", false, false),
        ("@", false, false),
    ] {
        if edited {
            edit(&d, &[("readme.md", "2\n")]);
        }
        let said = gated(&d, &["--diff", base]);
        let has = said.warnings.contains("no change was looked at");
        assert_eq!(has, told, "{base}, {edited}: {}", said.warnings);
        d.git(&["checkout", "-q", "--", "."]);
    }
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
/// the decision said otherwise; at first still, when it was made at the path
/// where the repository is now, as in a container. Of a report on sources that
/// are not here it was said that it is not about the whole, which nobody knows.
/// A copy of the sources that is tested in another way counted as the top.
// @req(CP-77)
#[test]
fn a_report_of_a_directory_says_which() {
    let d = repository(r#""golden/**""#, &[]);
    project(&d, "repo", "demo");
    project(&d, "repo/tools/x", "other");
    project(&d, "repo/tools/y", "demo");
    d.write("repo/.gitignore", ".wt/\n");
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
    d.write("clone/made.py", "x = 1\n");
    verify("clone", "made.json");
    std::fs::remove_file(d.path("clone/made.py")).unwrap();
    for (dir, out) in [("clone", "conf.json"), ("clone/tools/x", "xconf.json")] {
        let more = "[project]\nname = \"other\"\ntest_command = \"true\"\n";
        d.write(&format!("{dir}/codeproof.toml"), more);
        verify(dir, out);
    }
    std::fs::rename(d.path("clone"), d.path("gone")).unwrap();
    d.git(&["worktree", "add", "-q", ".wt/pr"]);
    verify("repo/.wt/pr", "wt.json");
    d.write("repo/.wt/pr/made.py", "x = 1\n");
    verify("repo/.wt/pr", "wtmade.json");
    // `tools/x` where the repository will be.
    std::fs::rename(d.path("repo"), d.path("kept")).unwrap();
    std::fs::rename(d.path("kept/tools/x"), d.path("repo")).unwrap();
    verify("repo", "mount.json");
    std::fs::rename(d.path("repo"), d.path("kept/tools/x")).unwrap();
    std::fs::rename(d.path("kept"), d.path("repo")).unwrap();
    let (none, unknown) = (
        "no report is about the whole repository",
        "it is not known whether a report is about the whole repository",
    );
    // (case, reports, directories that are named, what the gate warns of)
    let cases: &[(&str, &[&str], &[&str], &str)] = &[
        ("one directory", &["x.json"], &["tools/x"], none),
        ("two", &["x.json", "y.json"], &["tools/x", "tools/y"], none),
        ("another checkout", &["cx.json"], &["tools/x"], none),
        ("one at the path of the top", &["mount.json"], &[], unknown),
        ("a file that is not here", &["made.json"], &[], unknown),
        ("a worktree with one", &["wtmade.json"], &[], unknown),
        (
            "one of each",
            &["x.json", "made.json"],
            &["tools/x"],
            unknown,
        ),
        ("tested in another way", &["conf.json"], &[], ""),
        ("a directory that is", &["xconf.json"], &["tools/x"], none),
        ("CONTROL a worktree", &["wt.json"], &[], ""),
        ("CONTROL the top", &["top.json"], &[], ""),
        ("CONTROL the top elsewhere", &["ctop.json"], &[], ""),
        ("CONTROL both", &["x.json", "top.json"], &["tools/x"], ""),
        ("CONTROL about no source", &["e.json"], &[], ""),
    ];
    for (case, reports, named, warns) in cases {
        let mut args = vec!["gate", "--policy", "policy.toml", "--repo", "repo"];
        args.extend(["--diff", "base", "--decision-out", "decision.json"]);
        for r in *reports {
            args.extend(["--report", r]);
        }
        let (_, out) = d.run(&args);
        let decision = d.json("decision.json");
        let warned = decision["warnings"].to_string();
        for what in [none, unknown] {
            assert_eq!(warned.contains(what), what == *warns, "{case}: {out}");
        }
        assert_eq!(out.contains("was made in"), *warns == unknown, "{case}");
        let evidence = decision["evidence"].to_string();
        for said in [&evidence, &out] {
            let has = said.contains("made with another configuration");
            assert_eq!(has, reports[0].contains("conf"), "{case}: {said}");
        }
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
// @req(CP-77)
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
    let only = json!({"initContainers": bad["containers"]});
    let revision = json!({"revision": 1, "data": of("", "", &bad)});
    let rules = json!({"spec": {"rules": [{"validate": {"pattern":
        {"spec": {"containers": [{"image": "*:*"}]}}}}]}});
    let cases = [
        (
            "initContainers alone",
            of("argoproj.io/v1alpha1", "Rollout", &only),
            "inconclusive",
            "Rollout",
        ),
        (
            "a name like that of a policy engine",
            of("notkyverno.io/v1", "ClusterPolicy", &bad),
            "inconclusive",
            "ClusterPolicy",
        ),
        (
            "CONTROL a policy",
            plain("kyverno.io/v1", "ClusterPolicy", rules.clone()),
            "pass",
            "ClusterPolicy",
        ),
        (
            "CONTROL a constraint",
            plain("constraints.gatekeeper.sh/v1beta1", "K8sImages", rules),
            "pass",
            "K8sImages",
        ),
        (
            "CONTROL what a DaemonSet was before",
            plain("apps/v1", "ControllerRevision", revision),
            "pass",
            "",
        ),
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
// @req(CP-77)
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
            let resized = pointer(two).replace("size 4", "size 5");
            assert_ne!(resized, pointer(two));
            for other in ["three\n".to_string(), pointer("three\n"), resized] {
                d.write("repo/golden/a.bin", &other);
                assert_eq!(with_approval(&d).code, 1, "{made} {other}");
            }
        }
        // Made by 1.0.0-rc.9, of what lay there.
        for form in forms.iter().filter(|_| same) {
            d.write("repo/golden/a.bin", form);
            let line = format!("golden/a.bin\tsha256:{}", sha256(form));
            approve_as_before(&d, &[line]);
            assert_eq!(with_approval(&d).code, 0, "of the release before");
        }
    }
}
