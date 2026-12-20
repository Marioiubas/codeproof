//! v0.37.0: the 0.29 symbol-index leftovers (CP-65).
//!
//! - Rust `mod` / `use` resolution: a helper imported by path is credited;
//!   ambiguous module files and shared crate names are abstained on.
//! - tsconfig `paths` and `baseUrl`: an aliased import resolves; an
//!   ambiguous alias or a package `extends` is abstained on.
//! - Warm index reuse: a re-scan whose index contributions are unchanged
//!   replays the index; a contribution or an outside file that resolution
//!   read invalidates it.
//! - `--diff` mutation scoped by `impact`: only mutants in changed
//!   functions that a selected test reaches are tested; the rest are
//!   reported as out of scope.

use codeproof::analyzer::{AnalysisOptions, analyze_repo_with};
use codeproof::config::CodeProofConfig;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let p = root.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}

fn bin() -> String {
    std::env::var("CODEPROOF_FIXTURE_BIN")
        .unwrap_or_else(|_| env!("CARGO_BIN_EXE_codeproof").to_string())
}

fn scan(root: &Path) -> serde_json::Value {
    let out = Command::new(bin())
        .args(["--color", "never", "scan"])
        .arg(root)
        .args(["--format", "json", "--no-cache"])
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)))
}

/// The names of the tests in `file` reported as assertionless.
fn assertionless(report: &serde_json::Value, file: &str) -> BTreeSet<String> {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["file"] == file && f["kind"] == "assertionless_test")
        .map(|f| {
            let m = f["message"].as_str().unwrap();
            m.split('`').nth(1).unwrap_or("").to_string()
        })
        .collect()
}

fn index_json(root: &Path) -> serde_json::Value {
    let out = Command::new(bin())
        .args(["index"])
        .arg(root)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn reasons(index: &serde_json::Value) -> Vec<String> {
    index["abstentions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["reason"].as_str().unwrap().to_string())
        .collect()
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

// ---------------------------------------------------------------------
// Rust `mod` / `use`

const RUST_CALC: &str = "pub fn add(a: i32, b: i32) -> i32 {
    a + b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::checks::check_sum;
    use crate::testing::{checks, check_sum as again};

    #[test]
    fn direct() {
        check_sum(add(1, 2), 3);
    }

    #[test]
    fn through_module() {
        checks::check_sum(add(1, 2), 3);
    }

    #[test]
    fn reexported() {
        again(add(1, 2), 3);
    }

    #[test]
    fn nothing() {
        add(1, 2);
    }
}
";

const RUST_CHECKS: &str = "pub fn check_sum(a: i32, b: i32) {\n    assert_eq!(a, b);\n}\n";

fn rust_crate(root: &Path) {
    write(
        root,
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo-crate\"\nversion = \"0.1.0\"\n",
            ),
            ("src/lib.rs", "pub mod calc;\n#[cfg(test)]\nmod testing;\n"),
            ("src/calc.rs", RUST_CALC),
            (
                "src/testing/mod.rs",
                "pub mod checks;\npub use checks::check_sum;\n",
            ),
            ("src/testing/checks.rs", RUST_CHECKS),
        ],
    );
}

// @req(CP-65)
#[test]
fn rust_use_paths_credit_a_test_support_helper_through_the_index() {
    let dir = tempfile::tempdir().unwrap();
    rust_crate(dir.path());
    // `use` of the function, of its module (`checks::check_sum`), and of a
    // `pub use` re-export under an alias: all three are credited. The test
    // that asserts nothing is still reported.
    let r = scan(dir.path());
    assert_eq!(
        assertionless(&r, "src/calc.rs"),
        BTreeSet::from(["nothing".to_string()]),
        "{r}"
    );
    let ix = index_json(dir.path());
    let rust = &ix["languages"]["rust"];
    assert_eq!(rust["files"], 4);
    assert_eq!(rust["modules"], 4);
    assert_eq!(rust["abstained"], 0, "{ix}");
    // `mod calc;`, `mod testing;`, `mod checks;`, `pub use`, and the four
    // `use` paths of the test module (one is the glob of its own module).
    assert_eq!(rust["imports"], 8);
    assert_eq!(rust["resolved"], 8);
}

// @req(CP-65)
#[test]
fn rust_ambiguous_module_files_are_abstained_on_and_credit_nothing() {
    let dir = tempfile::tempdir().unwrap();
    rust_crate(dir.path());
    // `checks.rs` and `checks/mod.rs` both exist: which one `mod checks;`
    // names is not known, so nothing through it is credited.
    write(dir.path(), &[("src/testing/checks/mod.rs", RUST_CHECKS)]);
    let r = scan(dir.path());
    assert_eq!(
        assertionless(&r, "src/calc.rs"),
        ["direct", "nothing", "reexported", "through_module"]
            .into_iter()
            .map(String::from)
            .collect::<BTreeSet<_>>(),
        "{r}"
    );
    let ix = index_json(dir.path());
    assert!(
        reasons(&ix).iter().all(|r| r == "two files for one module"),
        "{ix}"
    );
    assert_eq!(reasons(&ix).len(), 4, "{ix}");
}

// @req(CP-65)
#[test]
fn rust_glob_imports_credit_a_helper_unless_two_globs_bring_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    rust_crate(root);
    let calc = "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    use crate::testing::checks::*;\n\n    #[test]\n    fn globbed() {\n        check_sum(add(1, 2), 3);\n    }\n}\n";
    write(root, &[("src/calc.rs", calc)]);
    let r = scan(root);
    assert!(assertionless(&r, "src/calc.rs").is_empty(), "{r}");

    // Control: a second glob brings a non-asserting `check_sum`; which one
    // the call names is ambiguous, so it is not credited.
    write(
        root,
        &[
            (
                "src/testing/loose.rs",
                "pub fn check_sum(_a: i32, _b: i32) {}\n",
            ),
            (
                "src/testing/mod.rs",
                "pub mod checks;\npub mod loose;\npub use checks::check_sum;\n",
            ),
            (
                "src/calc.rs",
                &calc.replace(
                    "use crate::testing::checks::*;",
                    "use crate::testing::checks::*;\n    use crate::testing::loose::*;",
                ),
            ),
        ],
    );
    let r = scan(root);
    assert_eq!(
        assertionless(&r, "src/calc.rs"),
        BTreeSet::from(["globbed".to_string()]),
        "{r}"
    );
}

// @req(CP-65)
#[test]
fn rust_workspace_crates_resolve_by_unambiguous_name_and_missing_modules_abstain() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        &[
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"app\", \"testing\"]\n",
            ),
            (
                "app/Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
            ),
            (
                "app/src/lib.rs",
                "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n\n#[cfg(windows)]\nmod win;\n",
            ),
            (
                "app/tests/it.rs",
                "use app::add;\nuse test_support::check_sum;\n\n#[test]\nfn adds() {\n    check_sum(add(1, 2), 3);\n}\n",
            ),
            (
                "testing/Cargo.toml",
                "[package]\nname = \"test-support\"\nversion = \"0.1.0\"\n",
            ),
            ("testing/src/lib.rs", RUST_CHECKS),
        ],
    );
    // `test_support` names exactly one package: its helper is credited,
    // and `app::add` resolves to the production function.
    let r = scan(root);
    assert!(assertionless(&r, "app/tests/it.rs").is_empty(), "{r}");
    let ix = index_json(root);
    assert_eq!(ix["languages"]["rust"]["resolved"], 2, "{ix}");
    // `#[cfg(windows)] mod win;` has no file here: abstained, not guessed.
    assert_eq!(
        reasons(&ix),
        ["module file missing (cfg-gated or generated)"],
        "{ix}"
    );

    // Control: a second package with the same library name makes the
    // name ambiguous, so nothing is credited through it.
    write(
        root,
        &[
            (
                "other/Cargo.toml",
                "[package]\nname = \"test_support\"\nversion = \"0.1.0\"\n",
            ),
            (
                "other/src/lib.rs",
                "pub fn check_sum(_a: i32, _b: i32) {}\n",
            ),
        ],
    );
    let r = scan(root);
    assert_eq!(
        assertionless(&r, "app/tests/it.rs"),
        BTreeSet::from(["adds".to_string()]),
        "{r}"
    );
    assert!(reasons(&index_json(root)).contains(&"ambiguous workspace crate".to_string()));
}

// @req(CP-65)
#[test]
fn rust_targets_placed_by_cargo_toml_are_crate_roots() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let files: &[(&str, &str)] = &[
        (
            "crates/core/main.rs",
            "mod flags;\n\nfn main() {\n    flags::parse();\n}\n",
        ),
        (
            "crates/core/flags/mod.rs",
            "mod defs;\n\npub fn parse() {\n    let _ = crate::flags::defs::NAMES;\n}\n",
        ),
        (
            "crates/core/flags/defs.rs",
            "use crate::flags::parse;\n\npub const NAMES: &[&str] = &[];\n",
        ),
    ];
    write(root, files);
    // Control: without a manifest naming `crates/core/main.rs`, no crate
    // root reaches these files, so their paths are abstained on.
    let ix = index_json(root);
    assert!(
        reasons(&ix)
            .iter()
            .all(|r| r == "file is in no crate module tree"),
        "{ix}"
    );
    assert_eq!(reasons(&ix).len(), 3, "{ix}");
    // `[[bin]] path = ...` makes it a crate root: everything resolves.
    write(
        root,
        &[(
            "Cargo.toml",
            "[package]\nname = \"tool\"\nversion = \"0.1.0\"\n\n[[bin]]\nname = \"tool\"\npath = \"crates/core/main.rs\"\n",
        )],
    );
    let ix = index_json(root);
    assert!(reasons(&ix).is_empty(), "{ix}");
    assert_eq!(ix["languages"]["rust"]["resolved"], 3, "{ix}");
}

// ---------------------------------------------------------------------
// tsconfig `paths`

const TS_EXPECT: &str = "import { expect } from 'vitest';\nexport function expectPositive(v: number) {\n  expect(v).toBeGreaterThan(0);\n}\n";
const TS_TEST: &str = "import { test } from 'vitest';\nimport { expectPositive } from '@support/expectations';\nimport { add } from '@/math';\n\ntest('adds', () => {\n  expectPositive(add(1, 2));\n});\n";

fn ts_repo(root: &Path, tsconfig: &str) {
    write(
        root,
        &[
            (
                "tsconfig.base.json",
                "{\n  // shared settings\n  \"compilerOptions\": {\n    \"baseUrl\": \".\",\n    \"paths\": {\n      \"@/*\": [\"src/*\"],\n      \"@support/*\": [\"helpers/*\",],\n    },\n  },\n}\n",
            ),
            ("tsconfig.json", tsconfig),
            ("helpers/expectations.ts", TS_EXPECT),
            (
                "src/math.ts",
                "export function add(a: number, b: number) {\n  return a + b;\n}\n",
            ),
            ("test/math.test.ts", TS_TEST),
        ],
    );
}

// @req(CP-65)
#[test]
fn tsconfig_paths_resolve_aliased_imports_through_extends_and_jsonc() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    ts_repo(
        root,
        "{ \"extends\": \"./tsconfig.base\", /* paths come from the base */ \"include\": [\"src\", \"test\"], }\n",
    );
    let ix = index_json(root);
    let js = &ix["languages"]["javascript"];
    // Both aliases resolve (the two `vitest` imports are packages).
    assert_eq!(js["resolved"], 2, "{ix}");
    assert_eq!(js["abstained"], 0, "{ix}");
    // The helper is test support (it imports vitest) reached only through
    // the alias, and is credited.
    let r = scan(root);
    assert!(assertionless(&r, "test/math.test.ts").is_empty(), "{r}");

    // `impact` now follows the alias: a change to `src/math.ts` selects the
    // test because it imports it, not because an import was abstained on.
    git(root, &["init", "-q"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "init"]);
    fs::write(
        root.join("src/math.ts"),
        "export function add(a: number, b: number) {\n  return b + a;\n}\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["impact"])
        .arg(root)
        .args(["--base", "HEAD", "--format", "json"])
        .output()
        .unwrap();
    let r: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["selected"][0]["file"], "test/math.test.ts", "{r}");
    assert_eq!(r["selected"][0]["reason"], "imports src/math.ts", "{r}");
}

// @req(CP-65)
#[test]
fn ambiguous_aliases_and_package_extends_are_abstained_on() {
    // Two substitutions that both exist.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    ts_repo(
        root,
        "{ \"compilerOptions\": { \"paths\": { \"@/*\": [\"src/*\", \"lib/*\"], \"@support/*\": [\"helpers/*\"] } } }\n",
    );
    write(
        root,
        &[(
            "lib/math.ts",
            "export function add(a: number, b: number) {\n  return a - b;\n}\n",
        )],
    );
    let ix = index_json(root);
    assert_eq!(reasons(&ix), ["ambiguous path alias"], "{ix}");

    // An alias whose target does not exist.
    let dir = tempfile::tempdir().unwrap();
    ts_repo(
        dir.path(),
        "{ \"compilerOptions\": { \"paths\": { \"@/*\": [\"generated/*\"], \"@support/*\": [\"helpers/*\"] } } }\n",
    );
    assert_eq!(reasons(&index_json(dir.path())), ["unresolved path alias"]);

    // A configuration extending a package: its `paths` cannot be seen, so
    // no alias resolves. `@/math` is abstained on; `@support/expectations`
    // could as well be a scoped package, and stays external, as before
    // 0.37: either way nothing is credited through it.
    let dir = tempfile::tempdir().unwrap();
    ts_repo(
        dir.path(),
        "{ \"extends\": \"@acme/tsconfig/base.json\" }\n",
    );
    let ix = index_json(dir.path());
    assert_eq!(reasons(&ix), ["tsconfig extends a package"], "{ix}");
    assert_eq!(ix["languages"]["javascript"]["resolved"], 0, "{ix}");
    let r = scan(dir.path());
    assert_eq!(
        assertionless(&r, "test/math.test.ts"),
        BTreeSet::from(["adds".to_string()]),
        "{r}"
    );
}

// @req(CP-65)
#[test]
fn jsonc_comments_and_trailing_commas_are_stripped_outside_strings() {
    let text = "{\n  // a comment\n  \"a\": \"// not a comment\", /* block, */\n  \"b\": [1, 2,],\n  \"c\": \"x,]\",\n}\n";
    let v: serde_json::Value = serde_json::from_str(&codeproof::index::strip_jsonc(text)).unwrap();
    assert_eq!(v["a"], "// not a comment");
    assert_eq!(v["b"], serde_json::json!([1, 2]));
    assert_eq!(v["c"], "x,]");
}

// ---------------------------------------------------------------------
// Warm index reuse

// @req(CP-65)
#[test]
fn a_warm_rescan_reuses_the_index_and_a_changed_contribution_invalidates_it() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = repo.path();
    codeproof::perf::generate_repo(root, 60).unwrap();
    let config = CodeProofConfig::default();
    let run = || {
        let opts = AnalysisOptions::new(2, Some(cache.path().to_path_buf()));
        let (_, analyses, stats) = analyze_repo_with(root, &config, &opts).unwrap();
        (serde_json::to_vec(&analyses).unwrap(), stats)
    };
    let fresh = || {
        let (_, analyses, stats) =
            analyze_repo_with(root, &config, &AnalysisOptions::new(1, None)).unwrap();
        assert!(!stats.index_reused);
        serde_json::to_vec(&analyses).unwrap()
    };

    let (first, s) = run();
    assert!(!s.index_reused, "a cold cache has no index");
    let (second, s) = run();
    assert!(s.index_reused, "nothing changed: the index is replayed");
    assert_eq!(first, second);

    // A comment changes the file but not what it contributes.
    let py = root.join("pkg000/mod0.py");
    let mut body = fs::read_to_string(&py).unwrap();
    body.push_str("\n# a comment\n");
    fs::write(&py, &body).unwrap();
    let (warm, s) = run();
    assert!(s.index_reused, "a comment does not change the index");
    assert_eq!(warm, fresh());

    // A new definition does: the index is rebuilt, then replayed again.
    body.push_str("\n\ndef extra0():\n    return 0\n");
    fs::write(&py, &body).unwrap();
    let (warm, s) = run();
    assert!(!s.index_reused, "a changed contribution rebuilds the index");
    assert_eq!(warm, fresh());
    assert!(run().1.index_reused);

    // So does an outside file that resolution read: a `go.mod` appearing
    // above the Go packages changes how their imports resolve.
    fs::write(root.join("go.mod"), "module example.com/gen\n\ngo 1.22\n").unwrap();
    let (warm, s) = run();
    assert!(!s.index_reused, "a new go.mod invalidates the stored index");
    assert_eq!(warm, fresh());
    assert!(run().1.index_reused);
}

// @req(CP-65)
#[test]
fn the_perf_harness_reports_index_time_and_reuse() {
    let report = codeproof::perf::run_perf(40, 2).unwrap();
    let by_name = |n: &str| report.runs.iter().find(|r| r.name == n).unwrap();
    assert!(!by_name("cache fill").index_reused);
    assert!(by_name("warm, no change").index_reused);
    assert!(by_name("warm, comment changed").index_reused);
    assert!(!by_name("warm, one file changed").index_reused);
    assert!(report.identical);
    let text = codeproof::perf::render_perf(&report);
    assert!(text.contains("Index reused"), "{text}");
}

// ---------------------------------------------------------------------
// `--diff` mutation scoped by `impact`

const CALC: &str = "def add(a, b):\n    return a + b\n\n\ndef sub(a, b):\n    return a - b\n\n\ndef unused(a, b):\n    return a * b\n";

fn mutation_repo(root: &Path, test: &str) {
    write(
        root,
        &[
            ("app/calc.py", CALC),
            ("app/other.py", "def mul(a, b):\n    return a * b\n"),
            ("tests/test_calc.py", test),
            (
                "codeproof.toml",
                "[project]\nname = \"m\"\ntest_command = \"true\"\n",
            ),
        ],
    );
    git(root, &["init", "-q"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "init"]);
}

fn mutate_diff(root: &Path) -> serde_json::Value {
    let out = Command::new(bin())
        .args(["--color", "never", "mutate"])
        .arg(root)
        .args(["--diff", "HEAD", "--no-cache", "--format", "json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// `(file, line)` of each tested mutant.
fn mutated(summary: &serde_json::Value) -> BTreeSet<(String, u64)> {
    summary["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["mutant"]["file"].as_str().unwrap().to_string(),
                r["mutant"]["line"].as_u64().unwrap(),
            )
        })
        .collect()
}

const TEST_ADD_SUB: &str = "from app.calc import add, sub\n\n\ndef test_add():\n    assert add(1, 2) == 3\n\n\ndef test_sub():\n    assert sub(3, 2) == 1\n";

// @req(CP-65)
#[test]
fn diff_mutation_tests_only_changed_functions_that_impact_reaches() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    mutation_repo(root, TEST_ADD_SUB);
    // Change every function: `add` and `sub` are reached by the selected
    // test, `unused` is in the same file but no test names it, and
    // `app/other.py` is imported by no test at all.
    fs::write(
        root.join("app/calc.py"),
        CALC.replace("a + b", "b + a")
            .replace("a - b", "(a - b)")
            .replace("a * b", "b * a"),
    )
    .unwrap();
    fs::write(
        root.join("app/other.py"),
        "def mul(a, b):\n    return b * a\n",
    )
    .unwrap();
    let s = mutate_diff(root);
    assert_eq!(s["impact_scoped"], true);
    assert_eq!(
        mutated(&s),
        BTreeSet::from([
            ("app/calc.py".to_string(), 2),
            ("app/calc.py".to_string(), 6)
        ]),
        "{s}"
    );
    let skipped: Vec<(String, u64, String)> = s["out_of_scope"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["file"].as_str().unwrap().to_string(),
                m["line"].as_u64().unwrap(),
                m["reason"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        skipped,
        [
            (
                "app/calc.py".to_string(),
                10,
                "no test selected by impact reaches `unused`".to_string()
            ),
            (
                "app/other.py".to_string(),
                2,
                "impact selects no test for this file".to_string()
            ),
        ],
        "{s}"
    );
    assert_eq!(s["out_of_scope"][0]["function"], "unused");
}

// @req(CP-65)
#[test]
fn diff_mutation_follows_a_test_that_reaches_a_function_through_a_helper() {
    // Control: the test reaches `unused` through a helper of its own, so
    // a diff touching only `unused` mutates it; and a run without
    // `--diff` is not scoped at all.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    mutation_repo(
        root,
        "from app import calc\n\n\ndef product(x):\n    return calc.unused(x, 2)\n\n\ndef test_product():\n    assert product(3) == 6\n",
    );
    fs::write(root.join("app/calc.py"), CALC.replace("a * b", "b * a")).unwrap();
    let s = mutate_diff(root);
    assert_eq!(
        mutated(&s),
        BTreeSet::from([("app/calc.py".to_string(), 10)]),
        "{s}"
    );
    assert!(s.get("out_of_scope").is_none(), "{s}");

    let out = Command::new(bin())
        .args(["--color", "never", "mutate"])
        .arg(root)
        .args(["--no-cache", "--format", "json"])
        .output()
        .unwrap();
    let full: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(full.get("impact_scoped").is_none(), "{full}");
    assert_eq!(mutated(&full).len(), 4, "{full}");
}

// @req(CP-65)
#[test]
fn verify_diff_reports_mutants_outside_the_impact_scope() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    mutation_repo(root, TEST_ADD_SUB);
    fs::write(root.join("app/calc.py"), CALC.replace("a * b", "b * a")).unwrap();
    let out = Command::new(bin())
        .args(["--color", "never", "verify"])
        .arg(root)
        .args([
            "--diff",
            "HEAD",
            "--mutate",
            "--no-cache",
            "--no-artifact",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    let r: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    let m = &r["mutation"];
    assert_eq!(m["tested"], 0, "{m}");
    assert_eq!(m["out_of_scope"][0]["function"], "unused", "{m}");
}

// @req(CP-65)
#[test]
fn diff_mutation_treats_entry_points_as_reached() {
    // A Rust change selects every test (`impact` does not scope Rust).
    // The integration test only runs the binary, so it names no function:
    // `main` is an entry point, and what it calls is reached; a function
    // nothing calls is not.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let main = "fn main() {\n    compute();\n}\n\nfn compute() -> i32 {\n    1 + 2\n}\n\nfn orphan() -> i32 {\n    3 * 4\n}\n";
    write(
        root,
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"cli\"\nversion = \"0.1.0\"\n",
            ),
            ("src/main.rs", main),
            (
                "tests/cli.rs",
                "#[test]\nfn runs() {\n    let ok = std::process::Command::new(env!(\"CARGO_BIN_EXE_cli\"))\n        .status()\n        .unwrap()\n        .success();\n    assert!(ok);\n}\n",
            ),
            (
                "codeproof.toml",
                "[project]\nname = \"cli\"\ntest_command = \"true\"\n",
            ),
        ],
    );
    git(root, &["init", "-q"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "init"]);
    fs::write(
        root.join("src/main.rs"),
        main.replace("1 + 2", "2 + 1").replace("3 * 4", "4 * 3"),
    )
    .unwrap();
    let s = mutate_diff(root);
    assert_eq!(
        mutated(&s),
        BTreeSet::from([("src/main.rs".to_string(), 6)]),
        "{s}"
    );
    assert_eq!(s["out_of_scope"][0]["function"], "orphan", "{s}");
    assert_eq!(s["out_of_scope"].as_array().unwrap().len(), 1, "{s}");
}

// ---------------------------------------------------------------------
// `--diff` mutation: when in doubt, a mutant stays in scope

/// A committed repository whose `edit` files then change on every line
/// (a trailing space), so every function of them is in the diff.
fn diff_repo(files: &[(&str, &str)], edit: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, files);
    write(
        root,
        &[(
            "codeproof.toml",
            "[project]\nname = \"m\"\ntest_command = \"true\"\n",
        )],
    );
    git(root, &["init", "-q"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "init"]);
    for f in edit {
        let p = root.join(f);
        let text = fs::read_to_string(&p).unwrap();
        let spaced: String = text.lines().map(|l| format!("{l} \n")).collect();
        fs::write(p, spaced).unwrap();
    }
    dir
}

/// `(function, reason)` of every out-of-scope mutant.
fn skipped(summary: &serde_json::Value) -> BTreeSet<(String, String)> {
    summary["out_of_scope"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            (
                m["function"].as_str().unwrap_or("").to_string(),
                m["reason"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn only_unused_skipped(summary: &serde_json::Value, name: &str) {
    assert_eq!(
        skipped(summary),
        BTreeSet::from([(
            name.to_string(),
            format!("no test selected by impact reaches `{name}`")
        )]),
        "{summary}"
    );
}

// @req(CP-65)
#[test]
fn diff_mutation_keeps_methods_called_through_a_protocol_in_scope() {
    // Each method below runs under a test that never writes its name: a
    // trait, an interface, an operator, a formatting or sorting protocol,
    // or a default export imported under another name. Each stays in
    // scope; the never-referenced plain function beside it is skipped.

    // Go: methods with a receiver, called through `fmt.Stringer` and
    // `sort.Interface`.
    let go = diff_repo(
        &[
            ("go.mod", "module example.com/m\n\ngo 1.21\n"),
            (
                "money/money.go",
                "package money\n\nimport \"fmt\"\n\ntype Money struct{ C int }\n\nfunc (m Money) String() string {\n\treturn fmt.Sprintf(\"%d\", m.C+0)\n}\n\ntype ByC []Money\n\nfunc (b ByC) Len() int           { return len(b) }\nfunc (b ByC) Less(i, j int) bool { return b[i].C < b[j].C }\nfunc (b ByC) Swap(i, j int)      { b[i], b[j] = b[j], b[i] }\n\nfunc Unused(a int) int {\n\treturn a * 2\n}\n",
            ),
            (
                "money/money_test.go",
                "package money\n\nimport (\n\t\"fmt\"\n\t\"sort\"\n\t\"testing\"\n)\n\nfunc TestS(t *testing.T) {\n\tx := ByC{{2}, {1}}\n\tsort.Sort(x)\n\tif fmt.Sprint(x[0]) != \"1\" {\n\t\tt.Fatal(\"x\")\n\t}\n}\n",
            ),
        ],
        &["money/money.go"],
    );
    only_unused_skipped(&mutate_diff(go.path()), "Unused");

    // Rust: `impl Read for Ones`, called through `read_to_string`.
    let rs = diff_repo(
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"ones\"\nversion = \"0.1.0\"\n",
            ),
            (
                "src/lib.rs",
                "use std::io::Read;\n\npub struct Ones;\n\nimpl Read for Ones {\n    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {\n        buf[0] = 48 + 1;\n        Ok(1)\n    }\n}\n\npub fn unused(a: i32) -> i32 {\n    a * 2\n}\n",
            ),
            (
                "tests/t.rs",
                "use std::io::Read;\n\n#[test]\nfn reads() {\n    let mut s = String::new();\n    let _ = ones::Ones.take(2).read_to_string(&mut s);\n    assert_eq!(s, \"11\");\n}\n",
            ),
        ],
        &["src/lib.rs"],
    );
    only_unused_skipped(&mutate_diff(rs.path()), "unused");

    // Kotlin: `operator fun plus` used as `a + b`, and `override`s.
    let kt = diff_repo(
        &[
            (
                "src/main/kotlin/V.kt",
                "package m\n\ndata class V(val x: Int) {\n    operator fun plus(o: V): V {\n        return V(x + o.x)\n    }\n}\n\nclass Cmp : Comparator<String> {\n    override fun compare(a: String, b: String): Int {\n        return a.length - b.length\n    }\n}\n\nfun unused(a: Int): Int {\n    return a * 2\n}\n",
            ),
            (
                "src/test/kotlin/VTest.kt",
                "package m\n\nimport kotlin.test.Test\nimport kotlin.test.assertEquals\n\nclass VTest {\n    @Test\n    fun adds() {\n        assertEquals(V(3), V(1) + V(2))\n        assertEquals(listOf(\"a\", \"bb\"), listOf(\"bb\", \"a\").sortedWith(Cmp()))\n    }\n}\n",
            ),
        ],
        &["src/main/kotlin/V.kt"],
    );
    only_unused_skipped(&mutate_diff(kt.path()), "unused");

    // Java: a `Comparator` without `@Override`, handed to `List.sort`.
    let java = diff_repo(
        &[
            (
                "src/main/java/m/ByLen.java",
                "package m;\n\nimport java.util.Comparator;\n\npublic class ByLen implements Comparator<String> {\n    public int compare(String a, String b) {\n        return a.length() - b.length();\n    }\n}\n",
            ),
            (
                "src/main/java/m/Util.java",
                "package m;\n\npublic class Util {\n    public static int unused(int a) {\n        return a * 2;\n    }\n}\n",
            ),
            (
                "src/test/java/m/ByLenTest.java",
                "package m;\n\nimport org.junit.jupiter.api.Test;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nimport java.util.*;\n\nclass ByLenTest {\n    @Test\n    void sorts() {\n        List<String> l = new ArrayList<>(List.of(\"bb\", \"a\"));\n        l.sort(new ByLen());\n        assertEquals(\"a\", l.get(0));\n        assertEquals(0, Util.class.hashCode() * 0);\n    }\n}\n",
            ),
        ],
        &["src/main/java/m/ByLen.java", "src/main/java/m/Util.java"],
    );
    only_unused_skipped(&mutate_diff(java.path()), "unused");

    // Ruby: operators, a setter, a bang method and `coerce`.
    let rb = diff_repo(
        &[
            (
                "lib/money.rb",
                "class Money\n  attr_reader :c\n\n  def initialize(c)\n    @c = c\n  end\n\n  def +(other)\n    Money.new(c + other.c)\n  end\n\n  def <<(x)\n    @c = @c + x\n  end\n\n  def ===(o)\n    c == o + 0\n  end\n\n  def coerce(n)\n    [Money.new(n + 0), self]\n  end\n\n  def c=(v)\n    @c = v + 0\n  end\n\n  def save!\n    @c = 1 + 0\n  end\n\n  def unused\n    c * 2\n  end\nend\n",
            ),
            (
                "test/money_test.rb",
                "require \"minitest/autorun\"\nrequire_relative \"../lib/money\"\n\nclass MoneyTest < Minitest::Test\n  def test_add\n    m = Money.new(1) + Money.new(2)\n    m << 1\n    m.c = 3\n    m.save!\n    assert_equal 1, m.c\n  end\nend\n",
            ),
        ],
        &["lib/money.rb"],
    );
    only_unused_skipped(&mutate_diff(rb.path()), "unused");

    // JavaScript: `export default function compute`, imported as `calc`.
    let js = diff_repo(
        &[
            (
                "src/calc.js",
                "export default function compute(a, b) {\n  return a + b;\n}\n\nexport function unused(a, b) {\n  return a * b;\n}\n",
            ),
            (
                "test/calc.test.js",
                "import calc from '../src/calc.js';\n\ntest('c', () => {\n  expect(calc(1, 2)).toBe(3);\n});\n",
            ),
        ],
        &["src/calc.js"],
    );
    only_unused_skipped(&mutate_diff(js.path()), "unused");
}

// @req(CP-65)
#[test]
fn diff_mutation_keeps_a_file_with_dynamic_dispatch_in_scope() {
    // `getattr(self, "do_" + cmd)()` calls `do_add` without writing its
    // name: every function of the file is in scope. A module the test
    // imports but never calls into is still skipped.
    let py = diff_repo(
        &[
            ("app/__init__.py", ""),
            (
                "app/shell.py",
                "class Shell:\n    def run(self, cmd):\n        return getattr(self, \"do_\" + cmd)()\n\n    def do_add(self):\n        return 1 + 2\n",
            ),
            ("app/other.py", "def unused(a):\n    return a * 3\n"),
            (
                "tests/test_shell.py",
                "from app.shell import Shell\nfrom app import other\n\n\ndef test_add():\n    assert Shell().run(\"add\") == 3\n",
            ),
        ],
        &["app/shell.py", "app/other.py"],
    );
    let s = mutate_diff(py.path());
    only_unused_skipped(&s, "unused");
    assert!(
        mutated(&s).contains(&("app/shell.py".to_string(), 6)),
        "{s}"
    );

    // Ruby `send` and JavaScript `obj[name]()` likewise.
    let rb = diff_repo(
        &[
            (
                "lib/shell.rb",
                "class Shell\n  def run(cmd)\n    send(\"do_#{cmd}\")\n  end\n\n  def do_add\n    1 + 2\n  end\nend\n",
            ),
            (
                "test/shell_test.rb",
                "require_relative \"../lib/shell\"\n\nclass ShellTest < Minitest::Test\n  def test_add\n    assert_equal 3, Shell.new.run(\"add\")\n  end\nend\n",
            ),
        ],
        &["lib/shell.rb"],
    );
    assert!(skipped(&mutate_diff(rb.path())).is_empty());
    let js = diff_repo(
        &[
            (
                "src/shell.js",
                "export class Shell {\n  run(cmd) {\n    return this['do_' + cmd]();\n  }\n\n  do_add() {\n    return 1 + 2;\n  }\n}\n",
            ),
            (
                "test/shell.test.js",
                "import { Shell } from '../src/shell.js';\n\ntest('add', () => {\n  expect(new Shell().run('add')).toBe(3);\n});\n",
            ),
        ],
        &["src/shell.js"],
    );
    assert!(skipped(&mutate_diff(js.path())).is_empty());
}

// @req(CP-65)
#[test]
fn diff_mutation_resolves_workspace_packages_and_modules_of_the_repository() {
    // An npm workspace package imported by name, and a Go module of a
    // `go.work` workspace imported by its module path, are this
    // repository's code: impact selects the test that imports them.
    let js = diff_repo(
        &[
            (
                "package.json",
                "{\"name\": \"root\", \"private\": true, \"workspaces\": [\"packages/*\"]}",
            ),
            (
                "packages/calc/package.json",
                "{\"name\": \"@acme/calc\", \"main\": \"src/index.js\"}",
            ),
            ("packages/app/package.json", "{\"name\": \"@acme/app\"}"),
            (
                "packages/calc/src/index.js",
                "export function add(a, b) {\n  return a + b;\n}\n\nexport function unused(a, b) {\n  return a * b;\n}\n",
            ),
            (
                "packages/app/test/add.test.js",
                "import { add } from '@acme/calc';\n\ntest('a', () => {\n  expect(add(1, 2)).toBe(3);\n});\n",
            ),
        ],
        &["packages/calc/src/index.js"],
    );
    let s = mutate_diff(js.path());
    only_unused_skipped(&s, "unused");
    let index = index_json(js.path());
    assert_eq!(index["languages"]["javascript"]["resolved"], 1, "{index}");

    let go = diff_repo(
        &[
            ("go.work", "go 1.21\n\nuse (\n\t./a\n\t./b\n)\n"),
            (
                "a/go.mod",
                "module example.com/a\n\ngo 1.21\n\nrequire example.com/b v0.0.0\n\nreplace example.com/b => ../b\n",
            ),
            ("b/go.mod", "module example.com/b\n\ngo 1.21\n"),
            (
                "b/calc/calc.go",
                "package calc\n\nfunc Add(a, b int) int {\n\treturn a + b\n}\n\nfunc Unused(a int) int {\n\treturn a * 2\n}\n",
            ),
            (
                "a/a_test.go",
                "package a\n\nimport (\n\t\"testing\"\n\n\t\"example.com/b/calc\"\n)\n\nfunc TestAdd(t *testing.T) {\n\tif calc.Add(1, 2) != 3 {\n\t\tt.Fatal(\"x\")\n\t}\n}\n",
            ),
        ],
        &["b/calc/calc.go"],
    );
    only_unused_skipped(&mutate_diff(go.path()), "Unused");
}

// @req(CP-65)
#[test]
fn diff_mutation_keeps_a_file_no_test_selects_in_scope_after_an_abstention() {
    // No test imports `app/other.py`, but an import elsewhere could not be
    // resolved, so a test may reach it that way: its mutants stay in
    // scope. Without the abstention the file is skipped.
    let files = |test_js: &'static str| {
        [
            ("app/__init__.py", ""),
            ("app/other.py", "def mul(a, b):\n    return a * b\n"),
            ("tests/test_x.py", "def test_x():\n    assert 1 == 1\n"),
            ("web/x.test.js", test_js),
        ]
    };
    let abstained = diff_repo(
        &files(
            "import { y } from './missing.js';\n\ntest('y', () => {\n  expect(y).toBe(1);\n});\n",
        ),
        &["app/other.py"],
    );
    let s = mutate_diff(abstained.path());
    assert!(skipped(&s).is_empty(), "{s}");
    assert!(
        mutated(&s).contains(&("app/other.py".to_string(), 2)),
        "{s}"
    );
    let clean = diff_repo(
        &files("test('y', () => {\n  expect(1).toBe(1);\n});\n"),
        &["app/other.py"],
    );
    assert_eq!(
        skipped(&mutate_diff(clean.path())),
        BTreeSet::from([(
            String::new(),
            "impact selects no test for this file".to_string()
        )])
    );
}

// @req(CP-65)
#[test]
fn a_helper_defined_twice_in_one_file_is_credited_to_neither_definition() {
    // `src/testing.rs` defines `check_sum` at the top level (no assertion)
    // and again in its inline test module (asserting). `calc.rs` imports
    // the top-level one: `lax` asserts nothing and is reported.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
            ),
            ("src/lib.rs", "pub mod calc;\n#[cfg(test)]\nmod testing;\n"),
            (
                "src/testing.rs",
                "pub fn check_sum(a: i32, b: i32) {\n    let _ = (a, b);\n}\n\n#[cfg(test)]\nmod tests {\n    fn check_sum(a: i32, b: i32) {\n        assert_eq!(a, b);\n    }\n\n    #[test]\n    fn own() {\n        check_sum(1, 1);\n    }\n}\n",
            ),
            (
                "src/calc.rs",
                "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    use crate::testing::check_sum;\n\n    #[test]\n    fn lax() {\n        check_sum(add(1, 2), 3);\n    }\n}\n",
            ),
        ],
    );
    let report = scan(root);
    assert!(
        assertionless(&report, "src/calc.rs").contains("lax"),
        "{report}"
    );

    // Python: a free `check` and a method `check` in one module.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        &[
            ("app/__init__.py", ""),
            ("app/calc.py", "def add(a, b):\n    return a + b\n"),
            (
                "tests/test_calc.py",
                "from app.calc import add\n\n\nclass Checker:\n    def check(self, a, b):\n        assert a == b\n\n\ndef check(a, b):\n    return a == b\n\n\ndef test_lax():\n    check(add(1, 2), 3)\n",
            ),
        ],
    );
    let report = scan(root);
    assert!(
        assertionless(&report, "tests/test_calc.py").contains("test_lax"),
        "{report}"
    );

    // JavaScript: likewise.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        &[
            (
                "src/calc.js",
                "export function add(a, b) {\n  return a + b;\n}\n",
            ),
            (
                "test/calc.test.js",
                "import { add } from '../src/calc.js';\n\nclass Checker {\n  check(a, b) {\n    expect(a).toBe(b);\n  }\n}\n\nfunction check(a, b) {\n  return a === b;\n}\n\ntest('lax', () => {\n  check(add(1, 2), 3);\n});\n",
            ),
        ],
    );
    let report = scan(root);
    assert!(
        assertionless(&report, "test/calc.test.js").contains("lax"),
        "{report}"
    );
}

// @req(CP-65)
#[test]
fn no_impact_scope_mutates_every_changed_line() {
    // The escape hatch for reach the name-based analysis cannot see
    // (reflection, cross-file dynamic dispatch): `--no-impact-scope`
    // mutates every changed line, as 0.36 did, and skips nothing.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    mutation_repo(root, TEST_ADD_SUB);
    fs::write(
        root.join("app/calc.py"),
        CALC.replace("a + b", "b + a")
            .replace("a - b", "(a - b)")
            .replace("a * b", "b * a"),
    )
    .unwrap();
    fs::write(
        root.join("app/other.py"),
        "def mul(a, b):\n    return b * a\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--color", "never", "mutate"])
        .arg(root)
        .args([
            "--diff",
            "HEAD",
            "--no-cache",
            "--format",
            "json",
            "--no-impact-scope",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_ne!(s["impact_scoped"], true, "{s}");
    assert!(
        s["out_of_scope"].as_array().is_none_or(|a| a.is_empty()),
        "{s}"
    );
    let m = mutated(&s);
    // Control: the mutants scoping skips (calc.py:10 `unused`, other.py:2)
    // are tested here.
    assert!(m.contains(&("app/calc.py".to_string(), 10)), "{s}");
    assert!(m.contains(&("app/other.py".to_string(), 2)), "{s}");
}
