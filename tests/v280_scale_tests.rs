//! v0.28.0: parallel, incremental, monorepo-native (CP-56).
//!
//! Analysis runs on a bounded pool of workers and replays unchanged files
//! from a per-file cache; neither may change a single byte of the result.
//! A monorepo root lists its members, each verified on its own, and
//! `verify --affected` picks the members a change reaches.

use codeproof::analysis_cache::{self, AnalysisCache};
use codeproof::analyzer::{AnalysisOptions, analyze_repo_with, par_map};
use codeproof::config::{CodeProofConfig, WorkspaceConfig};
use codeproof::workspace::{affected_members, validate};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

fn analyses_json(root: &Path, opts: &AnalysisOptions) -> (Vec<u8>, usize, usize) {
    let (_, analyses, stats) = analyze_repo_with(root, &CodeProofConfig::default(), opts).unwrap();
    (
        serde_json::to_vec(&analyses).unwrap(),
        stats.cache_hits,
        stats.cache_misses,
    )
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

// @req(CP-56)
#[test]
fn worker_count_and_cache_never_change_the_analysis() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    codeproof::perf::generate_repo(repo.path(), 301).unwrap();
    let c = Some(cache.path().to_path_buf());
    let (one, h, m) = analyses_json(repo.path(), &AnalysisOptions::new(1, None));
    assert_eq!((h, m), (0, 0), "no cache, no counts");
    let (many, _, _) = analyses_json(repo.path(), &AnalysisOptions::new(7, None));
    let (fill, h, m) = analyses_json(repo.path(), &AnalysisOptions::new(4, c.clone()));
    assert_eq!((h, m), (0, 301));
    let (warm, h, m) = analyses_json(repo.path(), &AnalysisOptions::new(3, c));
    assert_eq!((h, m), (301, 0));
    assert_eq!(one, many);
    assert_eq!(one, fill);
    assert_eq!(one, warm);
    // The generated tests hold findings, so equality is not vacuous.
    let text = String::from_utf8(one).unwrap();
    assert!(text.contains("tautological_assertion"), "{}", &text[..200]);
}

// @req(CP-56)
#[test]
fn a_changed_helper_invalidates_the_unchanged_tests_that_use_it() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = repo.path();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(root.join("app.py"), "def add(a, b):\n    return a + b\n").unwrap();
    fs::write(
        root.join("tests/helpers.py"),
        "def check_sum(x):\n    assert x == 3\n",
    )
    .unwrap();
    fs::write(
        root.join("tests/test_app.py"),
        "from app import add\nfrom helpers import check_sum\n\ndef test_add():\n    check_sum(add(1, 2))\n",
    )
    .unwrap();
    let opts = AnalysisOptions::new(2, Some(cache.path().to_path_buf()));
    let (before, _, _) = analyses_json(root, &opts);
    assert!(!String::from_utf8_lossy(&before).contains("assertionless_test"));

    // The helper stops asserting; the test file itself is unchanged.
    fs::write(
        root.join("tests/helpers.py"),
        "def check_sum(x):\n    print(x)\n",
    )
    .unwrap();
    let (after, hits, misses) = analyses_json(root, &opts);
    let (fresh, _, _) = analyses_json(root, &AnalysisOptions::new(1, None));
    assert_eq!(after, fresh, "the cache replayed a stale analysis");
    assert!(String::from_utf8_lossy(&after).contains("assertionless_test"));
    // app.py is replayed; the helper and the test that sees it are not.
    assert_eq!((hits, misses), (1, 2));
}

// @req(CP-56)
#[test]
fn corrupted_or_misplaced_cache_entries_are_misses() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    codeproof::perf::generate_repo(repo.path(), 40).unwrap();
    let opts = AnalysisOptions::new(2, Some(cache.path().to_path_buf()));
    let (good, _, _) = analyses_json(repo.path(), &opts);

    // Truncate every stored analysis.
    let mut entries = Vec::new();
    let mut stack = vec![cache.path().to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "json") {
                entries.push(p);
            }
        }
    }
    assert!(entries.len() >= 40, "{}", entries.len());
    for p in &entries {
        let bytes = fs::read(p).unwrap();
        fs::write(p, &bytes[..bytes.len() / 2]).unwrap();
    }
    let (again, hits, misses) = analyses_json(repo.path(), &opts);
    assert_eq!(again, good);
    assert_eq!((hits, misses), (0, 40));

    // An intact entry stored for another path is not replayed for this one.
    let c = AnalysisCache::new(cache.path()).unwrap();
    let file = codeproof::analyzer::ScannedFile {
        abs_path: repo.path().join("x.py"),
        rel_path: "x.py".to_string(),
        language: codeproof::language::Language::Python,
        source: "def f():\n    return 1\n".to_string(),
    };
    let key = analysis_cache::key(&file, "", "");
    let other = codeproof::analyzer::analyze_source("y.py", file.language, &file.source).unwrap();
    c.put(&key, &other);
    assert!(c.get(&key, "x.py").is_none());
    assert!(c.get(&key, "y.py").is_some());

    // An intact entry copied to another key's place is not replayed there.
    let other_key = analysis_cache::key(&file, "different package", "");
    let find = |k: &str| {
        let mut stack = vec![cache.path().to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                } else if p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy() == format!("{k}.json"))
                {
                    return Some(p);
                }
            }
        }
        None
    };
    let src = find(&key).expect("stored entry");
    let dst = src
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(&other_key[..2])
        .join(format!("{other_key}.json"));
    fs::create_dir_all(dst.parent().unwrap()).unwrap();
    fs::copy(&src, &dst).unwrap();
    assert!(c.get(&other_key, "y.py").is_none());
}

// @req(CP-56)
#[test]
fn old_builds_cache_directories_are_pruned() {
    let cache = tempfile::tempdir().unwrap();
    for (i, name) in [
        "0000000000000001",
        "0000000000000002",
        "0000000000000003",
        "0000000000000004",
    ]
    .iter()
    .enumerate()
    {
        let d = cache.path().join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("last-used"), b"").unwrap();
        let t =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000 + i as u64);
        fs::File::options()
            .write(true)
            .open(d.join("last-used"))
            .unwrap()
            .set_modified(t)
            .unwrap();
    }
    // Something that is not a build directory is never touched.
    fs::create_dir_all(cache.path().join("keep-me")).unwrap();
    AnalysisCache::new(cache.path()).unwrap();
    let mut left: Vec<String> = fs::read_dir(cache.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    left.sort();
    assert_eq!(left.len(), analysis_cache::KEEP_BUILDS + 1, "{left:?}");
    assert!(left.contains(&"keep-me".to_string()));
    // The current build and the two most recent others survive.
    assert!(left.contains(&"0000000000000004".to_string()));
    assert!(left.contains(&"0000000000000003".to_string()));
    assert!(!left.contains(&"0000000000000001".to_string()));
}

// @req(CP-56)
#[test]
fn par_map_returns_results_in_item_order() {
    let items: Vec<u64> = (0..5_000).collect();
    let seq: Vec<u64> = items.iter().map(|x| x * x + 1).collect();
    for jobs in [0, 1, 2, 8, 64] {
        assert_eq!(par_map(&items, jobs, |x| x * x + 1), seq, "jobs {jobs}");
    }
    assert!(par_map(&Vec::<u8>::new(), 4, |x| *x).is_empty());
}

// @req(CP-56)
#[test]
fn the_perf_generator_is_deterministic_and_exact() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    codeproof::perf::generate_repo(a.path(), 77).unwrap();
    codeproof::perf::generate_repo(b.path(), 77).unwrap();
    let list = |root: &Path| -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    let rel = p.strip_prefix(root).unwrap().to_string_lossy().to_string();
                    out.insert(rel, fs::read(&p).unwrap());
                }
            }
        }
        out
    };
    let (la, lb) = (list(a.path()), list(b.path()));
    assert_eq!(la.len(), 77);
    assert_eq!(la, lb);
    let exts: std::collections::BTreeSet<String> = la
        .keys()
        .filter_map(|k| k.rsplit('.').next().map(str::to_string))
        .collect();
    assert_eq!(exts.len(), 7, "{exts:?}");
}

// @req(CP-56)
#[test]
fn the_cli_honours_no_cache_and_jobs() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    codeproof::perf::generate_repo(repo.path(), 30).unwrap();
    let run = |extra: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .env("CODEPROOF_CACHE_DIR", cache.path())
            .env_remove("CODEPROOF_NO_CACHE")
            .args(["--color", "never", "scan"])
            .arg(repo.path())
            .args(["--format", "json", "--fail-on", "none"])
            .args(extra)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let uncached = run(&["--no-cache", "--jobs", "1"]);
    assert!(
        !cache.path().join("analysis").exists(),
        "--no-cache wrote the cache"
    );
    let cached = run(&["--jobs", "3"]);
    assert!(cache.path().join("analysis").exists());
    let warm = run(&[]);
    assert_eq!(uncached, cached);
    assert_eq!(uncached, warm);
}

fn ws(members: &[&str], deps: &[(&str, &[&str])]) -> WorkspaceConfig {
    WorkspaceConfig {
        members: members.iter().map(|m| m.to_string()).collect(),
        depends_on: deps
            .iter()
            .map(|(k, v)| (k.to_string(), v.iter().map(|s| s.to_string()).collect()))
            .collect(),
    }
}

// @req(CP-56)
#[test]
fn affected_members_follow_dependents_transitively() {
    let w = ws(
        &["a", "b", "c", "d"],
        &[("b", &["a"]), ("c", &["b"]), ("d", &[])],
    );
    let changed = vec!["a/src/x.py".to_string(), "README.md".to_string()];
    let got = affected_members(&w, &changed);
    assert_eq!(got.keys().cloned().collect::<Vec<_>>(), vec!["a", "b", "c"]);
    assert_eq!(got["c"], "depends on b");
    // A path that only shares a prefix with a member is not under it.
    let got = affected_members(&w, &["ab/x.py".to_string()]);
    assert!(got.is_empty(), "{got:?}");
    // Dependency edges pointing at each other terminate.
    let cyc = ws(&["a", "b"], &[("a", &["b"]), ("b", &["a"])]);
    assert_eq!(affected_members(&cyc, &["b/f".to_string()]).len(), 2);
}

// @req(CP-56)
#[test]
fn workspace_members_must_be_plain_directories_inside_it() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("a/b")).unwrap();
    fs::write(root.path().join("file"), "").unwrap();
    assert!(validate(root.path(), &ws(&["a"], &[])).is_ok());
    for bad in [
        ws(&[], &[]),
        ws(&["../a"], &[]),
        ws(&["/etc"], &[]),
        ws(&["a", "a/"], &[]),
        ws(&["missing"], &[]),
        ws(&["file"], &[]),
        ws(&["."], &[]),
        // Spellings `Path::components` hides but git never uses.
        ws(&["a/./b"], &[]),
        ws(&["a//b"], &[]),
        ws(&["a/."], &[]),
        ws(&["a", "a/."], &[]),
        ws(&[" a"], &[]),
        ws(&["a"], &[("a", &["b"])]),
    ] {
        assert!(validate(root.path(), &bad).is_err(), "{bad:?} accepted");
    }
    // Unix only: a symbolic link needs the create-symlink privilege on Windows.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/tmp", root.path().join("link")).unwrap();
        assert!(validate(root.path(), &ws(&["link"], &[])).is_err());
    }
}

fn workspace_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("codeproof.toml"),
        "[workspace]\nmembers = [\"core\", \"api\", \"web\"]\n\n[workspace.depends_on]\napi = [\"core\"]\n",
    )
    .unwrap();
    for m in ["core", "api", "web"] {
        fs::create_dir_all(root.join(m)).unwrap();
        fs::write(
            root.join(m).join("calc.py"),
            "def add(a, b):\n    return a + b\n",
        )
        .unwrap();
        fs::write(
            root.join(m).join("test_calc.py"),
            "from calc import add\n\ndef test_add():\n    assert add(1, 2) == 3\n",
        )
        .unwrap();
        fs::write(
            root.join(m).join("codeproof.toml"),
            format!("[project]\nname = \"{m}\"\ntest_command = \"echo 1 passed\"\n"),
        )
        .unwrap();
    }
    git(root, &["init", "-q"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "init"]);
    dir
}

fn verify_ws(root: &Path, extra: &[&str]) -> (i32, serde_json::Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["--color", "never", "verify"])
        .arg(root)
        .args(["--format", "json", "--no-artifact", "--no-cache"])
        .args(extra)
        .output()
        .unwrap();
    let json = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    (out.status.code().unwrap_or(-1), json)
}

fn member<'a>(report: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    report["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["member"] == name)
        .unwrap()
}

// @req(CP-56)
#[test]
fn verify_affected_runs_only_the_members_a_change_reaches() {
    let dir = workspace_repo();
    let root = dir.path();
    let (code, r) = verify_ws(root, &["--affected", "HEAD"]);
    assert_eq!(code, 0, "{r}");
    assert_eq!(r["verdict"], "pass");
    assert!(
        r["members"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["verdict"].is_null())
    );

    fs::write(
        root.join("core/calc.py"),
        "def add(a, b):\n    return a + b + 0\n",
    )
    .unwrap();
    fs::write(root.join("web/new_untracked.py"), "X = 1\n").unwrap();
    let (code, r) = verify_ws(root, &["--affected", "HEAD"]);
    assert_eq!(code, 0, "{r}");
    assert_eq!(member(&r, "core")["verdict"], "pass");
    assert_eq!(member(&r, "api")["reason"], "depends on core");
    assert_eq!(member(&r, "api")["verdict"], "pass");
    // An untracked file is a change too.
    assert_eq!(member(&r, "web")["verdict"], "pass");
    assert_eq!(r["changed_files"], 2);

    // A deleted file affects its member.
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "two"]);
    fs::remove_file(root.join("web/new_untracked.py")).unwrap();
    let (_, r) = verify_ws(root, &["--affected", "HEAD"]);
    assert_eq!(member(&r, "web")["verdict"], "pass");
    assert!(member(&r, "core")["verdict"].is_null());
}

// @req(CP-56)
#[test]
fn a_failing_member_fails_the_workspace() {
    let dir = workspace_repo();
    let root = dir.path();
    // `web` gets a test with no assertion and a threshold that forbids it.
    fs::write(
        root.join("web/test_calc.py"),
        "from calc import add\n\ndef test_add():\n    add(1, 2)\n",
    )
    .unwrap();
    fs::write(
        root.join("web/codeproof.toml"),
        "[project]\nname = \"web\"\ntest_command = \"echo 1 passed\"\n\n[thresholds]\nmax_weak_tests = 0\n",
    )
    .unwrap();
    let (code, r) = verify_ws(root, &[]);
    assert_eq!(r["verdict"], "fail", "{r}");
    assert_eq!(code, 1);
    assert_eq!(member(&r, "web")["verdict"], "fail");
    assert_eq!(member(&r, "core")["verdict"], "pass");
}

// @req(CP-56)
#[test]
fn affected_without_a_workspace_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.py"), "X = 1\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["--color", "never", "verify"])
        .arg(dir.path())
        .args(["--affected", "HEAD", "--no-artifact"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("needs a workspace"));
}

fn scan_json(root: &Path) -> (i32, serde_json::Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["--color", "never", "scan"])
        .arg(root)
        .args(["--format", "json", "--no-cache"])
        .output()
        .unwrap();
    let json = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    (out.status.code().unwrap_or(-1), json)
}

fn kinds(report: &serde_json::Value) -> Vec<String> {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap().to_string())
        .collect()
}

// @req(CP-56)
#[test]
fn package_narrowing_keeps_raw_and_unicode_identifiers() {
    // Narrowing a file's view of the package to the identifiers it
    // mentions must not split names v0.27 saw whole.
    let rust = tempfile::tempdir().unwrap();
    fs::create_dir_all(rust.path().join("src")).unwrap();
    fs::create_dir_all(rust.path().join("tests")).unwrap();
    fs::write(
        rust.path().join("src/lib.rs"),
        "pub fn r#match() { let _x = 1; }\npub fn quiet() { let _y = 2; }\n",
    )
    .unwrap();
    fs::write(
        rust.path().join("tests/it.rs"),
        "#[test]\nfn t1() {\n    r#match();\n    quiet();\n}\n",
    )
    .unwrap();
    let (_, r) = scan_json(rust.path());
    assert!(
        !kinds(&r).contains(&"ignored_production_return".to_string()),
        "{r}"
    );

    let py = tempfile::tempdir().unwrap();
    fs::create_dir_all(py.path().join("pkg")).unwrap();
    fs::write(
        py.path().join("pkg/base.py"),
        "class Base:\n    def han\u{203f}dle(self):\n        raise NotImplementedError\n",
    )
    .unwrap();
    fs::write(
        py.path().join("pkg/sub.py"),
        "from pkg.base import Base\n\nclass Sub(Base):\n    def han\u{203f}dle(self):\n        return 1\n",
    )
    .unwrap();
    let (code, r) = scan_json(py.path());
    assert_eq!(code, 0, "{r}");
    assert!(kinds(&r).is_empty(), "{r}");
}

// @req(CP-56)
#[test]
fn files_outside_every_member_keep_a_workspace_from_passing() {
    let dir = workspace_repo();
    let root = dir.path();
    // A root-level source file nothing verifies.
    fs::write(root.join("bad.py"), "def evil():\n    pass\n").unwrap();
    let (code, r) = verify_ws(root, &[]);
    assert_eq!(r["verdict"], "inconclusive", "{r}");
    assert_eq!(code, 3);
    assert_eq!(r["unowned_files"], 1);
    assert_eq!(r["unowned"][0], "bad.py");

    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "bad"]);
    // A changed document outside the members changes no verdict...
    fs::write(root.join("README.md"), "# docs\n").unwrap();
    let (code, r) = verify_ws(root, &["--affected", "HEAD"]);
    assert_eq!((code, r["verdict"].as_str()), (0, Some("pass")), "{r}");
    // ...but a changed source file, or the workspace config, does.
    fs::write(root.join("bad.py"), "def evil():\n    return 1\n").unwrap();
    let (code, r) = verify_ws(root, &["--affected", "HEAD"]);
    assert_eq!(
        (code, r["verdict"].as_str()),
        (3, Some("inconclusive")),
        "{r}"
    );
    git(root, &["checkout", "--", "bad.py"]);
    let cfg = fs::read_to_string(root.join("codeproof.toml")).unwrap();
    fs::write(root.join("codeproof.toml"), format!("{cfg}\n")).unwrap();
    let (code, r) = verify_ws(root, &["--affected", "HEAD"]);
    assert_eq!(
        (code, r["verdict"].as_str()),
        (3, Some("inconclusive")),
        "{r}"
    );
    assert_eq!(r["unowned"][0], "codeproof.toml");
}

// Unix only: a symbolic link needs the create-symlink privilege on Windows.
// @req(CP-56)
#[cfg(unix)]
#[test]
fn a_symlinked_cache_directory_is_never_pruned_through() {
    let victim = tempfile::tempdir().unwrap();
    for name in [
        "0123456789abcdef",
        "1111111111111111",
        "2222222222222222",
        "3333333333333333",
    ] {
        fs::create_dir_all(victim.path().join(name)).unwrap();
        fs::write(victim.path().join(name).join("data"), "x").unwrap();
    }
    let cache = tempfile::tempdir().unwrap();
    let link = cache.path().join("analysis");
    std::os::unix::fs::symlink(victim.path(), &link).unwrap();
    AnalysisCache::new(&link).unwrap();
    for name in [
        "0123456789abcdef",
        "1111111111111111",
        "2222222222222222",
        "3333333333333333",
    ] {
        assert!(
            victim.path().join(name).join("data").exists(),
            "{name} deleted"
        );
    }
}

// Unix only: a FIFO (`mkfifo`) is a POSIX file type with no Windows
// counterpart in the filesystem.
// @req(CP-56)
#[cfg(unix)]
#[test]
fn a_cache_entry_that_is_not_a_regular_file_is_a_miss() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("m.py"), "def f():\n    return 1\n").unwrap();
    let cache = tempfile::tempdir().unwrap();
    let c = AnalysisCache::new(cache.path()).unwrap();
    let files = codeproof::analyzer::collect_source_files(root.path(), &CodeProofConfig::default())
        .unwrap();
    let key = analysis_cache::key(&files[0], "", "");
    let entry = c.path_of_entry(&key);
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    let made = Command::new("mkfifo").arg(&entry).status().unwrap();
    assert!(made.success());
    // Reading a FIFO would block forever; it must be a miss instead.
    let (tx, rx) = std::sync::mpsc::channel();
    let c2 = c.clone();
    std::thread::spawn(move || {
        let _ = tx.send(c2.get(&key, "m.py").is_none());
    });
    assert_eq!(
        rx.recv_timeout(std::time::Duration::from_secs(20)),
        Ok(true)
    );
}

// @req(CP-56)
#[test]
fn perf_bench_needs_at_least_one_file() {
    let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["bench", "--perf", "--files", "0"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--files must be at least 1"));
}

// Linux only (`ulimit -v` is not enforced on macOS), so not mapped to
// CP-56: a mapped test must run on every CI platform.
#[cfg(target_os = "linux")]
#[test]
fn an_address_space_limit_lowers_parallelism_instead_of_crashing() {
    let root = tempfile::tempdir().unwrap();
    for i in 0..40 {
        fs::write(
            root.path().join(format!("m{i}.py")),
            format!("def f{i}():\n    return {i}\n"),
        )
        .unwrap();
    }
    let script = "ulimit -v 1300000 && exec \"$0\" scan \"$1\" --no-cache --jobs 64";
    let out = Command::new("sh")
        .arg("-c")
        .arg(script)
        .arg(env!("CARGO_BIN_EXE_codeproof"))
        .arg(root.path())
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
