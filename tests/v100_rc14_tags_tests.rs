//! 1.0.0-rc.14: which of several definitions a check is (CP-81, the part of
//! the 1.0.0-rc.13 audit on tags and helpers): files that the build leaves
//! out, definitions of one name that disagree, methods that Ruby and Python
//! take away or write again, and panics of Rust that are caught and left.
//!
//! Each test holds a table: a small repository, and what is found. For each
//! form that checks nothing there is a control that does. No tool of these
//! languages is needed. Where a command is run, that is one of a Unix shell.
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

use codeproof::model::RequirementResult;
use codeproof::verifier::{VerifyOptions, scan_only, verify_project};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

/// The files of a small repository: path and text.
type Files = Vec<(String, String)>;

const EMPTY: &str = "assertionless_test";
const GONE: &str = "skipped_test";
/// Of a test whose own statements leave open whether it runs.
const DOUBT: &str = "doubt";
/// Of a test that checks only by one of two that disagree.
const SPLIT: &str = "split";

fn write(root: &Path, files: &Files) {
    for (path, text) in files {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
}

fn files(of: &[(&str, &str)]) -> Files {
    let own = |(p, t): &(&str, &str)| (p.to_string(), t.to_string());
    of.iter().map(own).collect()
}

/// `R1`, with the tests that have its tag.
fn config(command: &str) -> String {
    format!(
        "[project]\nname = \"p\"\ntest_command = \"{command}\"\n[[requirements]]\nid = \"R1\"\ntitle = \"refunds\"\ntests = [\"R1\"]\n"
    )
}

/// The kinds of what is found in a repository that is tested by `command`.
fn found(files: &Files, command: &str) -> String {
    let repo = tempfile::tempdir().unwrap();
    write(repo.path(), files);
    std::fs::write(repo.path().join("codeproof.toml"), config(command)).unwrap();
    let report = scan_only(repo.path(), None).unwrap();
    assert!(!report.tests.is_empty(), "no test in {files:?}");
    kinds(report.findings.iter().map(|f| f.kind))
}

fn kinds<K: serde::Serialize>(of: impl Iterator<Item = K>) -> String {
    let kinds: BTreeSet<String> = of
        .map(|k| serde_json::to_value(k).unwrap())
        .map(|k| k.as_str().unwrap().to_string())
        .filter(|k| k != "ignored_production_return")
        .collect();
    kinds.into_iter().collect::<Vec<_>>().join(" ")
}

/// What is reported of `R1` where `command` tests it, and of the whole.
fn verified(files: &Files, command: &str) -> (RequirementResult, String) {
    let repo = tempfile::tempdir().unwrap();
    write(repo.path(), files);
    std::fs::write(repo.path().join("codeproof.toml"), config(command)).unwrap();
    let mut o = VerifyOptions::for_path(repo.path().to_path_buf());
    o.use_cache = false;
    o.write_artifact = false;
    let mut report = verify_project(&o).unwrap();
    let kinds = kinds(report.findings.iter().map(|f| f.kind));
    (report.requirements.remove(0), kinds)
}

/// The kinds of what is found, or which limitation the requirement has.
fn told(files: &Files) -> String {
    let (r, mut kinds) = verified(files, "true");
    for (part, name) in [(" checks only by ", SPLIT), ("may not be", DOUBT)] {
        if r.limitations.iter().any(|l| l.contains(part)) {
            kinds = format!("{kinds} {name}").trim().to_string();
        }
    }
    kinds
}

/// Compares each case with what is wanted, and reports all that differ.
fn each(cases: impl IntoIterator<Item = (String, String, String)>) {
    let mut wrong = Vec::new();
    for (name, got, want) in cases {
        if got != want {
            wrong.push(format!("{name}: want {want:?}, got {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn case(name: &str, got: String, want: &str) -> (String, String, String) {
    (name.to_string(), got, want.to_string())
}

const GO_FULL: &str = "\tif got != want {\n\t\tt.Fatal(got)\n\t}\n";

/// A file of the tests of `shop` that has `check`.
fn go_file(top: &str, body: &str) -> String {
    format!(
        "{top}package shop\n\nimport \"testing\"\n\nfunc check(t *testing.T, got, want int) {{\n\tt.Helper()\n{body}}}\n"
    )
}

/// `shop`, whose test checks by `check` alone, with these files beside it.
fn go(beside: &[(&str, String)]) -> Files {
    let mut of = files(&[
        ("go.mod", "module ex.com/shop\n\ngo 1.24\n"),
        (
            "shop.go",
            "package shop\n\nfunc Refund(p, a int) int { return p - a }\n",
        ),
        (
            "shop_test.go",
            "package shop\n\nimport \"testing\"\n\n// @req(R1)\nfunc TestRefund(t *testing.T) {\n\tcheck(t, Refund(5, 2), 3)\n}\n",
        ),
    ]);
    of.extend(beside.iter().map(|(p, t)| (p.to_string(), t.clone())));
    of
}

// @req(CP-81)
// A helper that was emptied kept its credit from another one of its name in a
// file that `go test` never builds.
#[cfg(unix)]
#[test]
fn a_go_file_that_the_run_leaves_out_has_no_part() {
    const PLAIN: &str = "go test ./...";
    let tag = |t: &str| format!("//go:build {t}\n\n");
    let mut cases = Vec::new();
    // The other file: its name, its header, the command, and whether it is
    // built.
    for (path, top, command, built) in [
        ("_old_test.go", String::new(), PLAIN, false),
        (".old_test.go", String::new(), PLAIN, false),
        ("old_plan9_test.go", String::new(), "go test ./...", false),
        ("old_test.go", tag("ignore"), "go test ./...", false),
        ("old_test.go", tag("never"), "go test ./...", false),
        ("old_test.go", tag("integration"), "go test ./...", false),
        (
            "old_test.go",
            tag("integration"),
            "go test -tags integration ./...",
            true,
        ),
        ("old_test.go", tag("!integration"), "go test ./...", true),
    ] {
        let name = format!("{path} {} with {command}", top.trim());
        for (other, body, one) in [("", GO_FULL, EMPTY), (GO_FULL, "", "")] {
            // Beside one that is emptied, and beside one that checks.
            if built {
                let of = go(&[(path, go_file(&top, other))]);
                let want = if other.is_empty() { EMPTY } else { "" };
                cases.push(case(&format!("{name} alone"), found(&of, command), want));
                continue;
            }
            let (left, helpers) = (go_file(&top, body), go_file("", other));
            let of = go(&[(path, left), ("helpers_test.go", helpers)]);
            cases.push(case(&name, found(&of, command), one));
        }
    }
    // With the tag the other of a pair is built.
    let pair = |with: &str, without: &str| {
        go(&[
            ("with_test.go", go_file(&tag("integration"), with)),
            ("without_test.go", go_file(&tag("!integration"), without)),
        ])
    };
    for (command, with, without, want) in [
        ("go test ./...", "", GO_FULL, ""),
        ("go test ./...", GO_FULL, "", EMPTY),
        ("go test -tags integration ./...", "", GO_FULL, EMPTY),
        ("go test -tags integration ./...", GO_FULL, "", ""),
    ] {
        let of = pair(with, without);
        let name = format!("a pair with {command}, {with:?}");
        cases.push(case(&name, found(&of, command), want));
    }
    // A test that is not built has the helpers that are left out with it.
    let mut of = go(&[("old_test.go", go_file(&tag("e2e"), GO_FULL))]);
    let test = of.iter_mut().find(|f| f.0 == "shop_test.go").unwrap();
    test.1 = tag("e2e") + &test.1;
    cases.push(case("a test left out", found(&of, "go test ./..."), ""));

    each(cases);
}

/// A repository in which two definitions of `check` may be the one that runs,
/// with these bodies; and where the two stand.
type Pair = fn(bool, bool) -> (Files, [&'static str; 2]);

fn python_pair(one: bool, two: bool) -> (Files, [&'static str; 2]) {
    let body = |on| if on { "assert got == want" } else { "pass" };
    let helpers = format!(
        "import sys\n\nif sys.platform == \"win32\":\n    def check(got, want):\n        {}\nelse:\n    def check(got, want):\n        {}\n",
        body(one),
        body(two)
    );
    let of = files(&[
        ("pay.py", "def refund(a, b):\n    return a - b\n"),
        ("tests/__init__.py", ""),
        ("tests/helpers.py", &helpers),
        (
            "tests/test_pay.py",
            "from pay import refund\nfrom tests.helpers import check\n\n\n# @req(R1)\ndef test_refund():\n    check(refund(5, 2), 3)\n",
        ),
    ]);
    (of, ["tests/helpers.py:4", "tests/helpers.py:7"])
}

fn rust_pair(one: bool, two: bool) -> (Files, [&'static str; 2]) {
    let body = |on| if on { "assert_eq!(got, want);" } else { "" };
    let helpers = format!(
        "#[cfg(feature = \"full\")]\npub fn check(got: i64, want: i64) {{ {} }}\n\n#[cfg(not(feature = \"full\"))]\npub fn check(got: i64, want: i64) {{ {} }}\n",
        body(one),
        body(two)
    );
    let of = rust(
        "mod support;\nuse support::check;\n\n// @req(R1)\n#[test]\nfn refunds() {\n    check(shop::refund(5, 2), 3);\n}\n",
        &[("tests/support/mod.rs", &helpers)],
    );
    (of, ["tests/support/mod.rs:2", "tests/support/mod.rs:5"])
}

/// The same with the module of the helper written twice.
fn rust_modules(one: bool, two: bool) -> (Files, [&'static str; 2]) {
    let body = |on| if on { "assert_eq!(got, want);" } else { "" };
    let test = format!(
        "#[cfg(feature = \"full\")]\nmod support {{\n    pub fn check(got: i64, want: i64) {{ {} }}\n}}\n#[cfg(not(feature = \"full\"))]\nmod support {{\n    pub fn check(got: i64, want: i64) {{ {} }}\n}}\n\n// @req(R1)\n#[test]\nfn refunds() {{\n    support::check(shop::refund(5, 2), 3);\n}}\n",
        body(one),
        body(two)
    );
    (rust(&test, &[]), ["tests/pay.rs:3", "tests/pay.rs:7"])
}

fn rust(test: &str, beside: &[(&str, &str)]) -> Files {
    let mut of = files(&[
        (
            "Cargo.toml",
            "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        (
            "src/lib.rs",
            "pub fn refund(paid: i64, fee: i64) -> i64 { paid - fee }\n",
        ),
        ("tests/pay.rs", test),
    ]);
    of.extend(files(beside));
    of
}

const RUBY_TEST: &str = "require \"minitest/autorun\"\nrequire_relative \"../pay\"\nrequire_relative \"helpers\"\n\nclass RefundTest < Minitest::Test\n  include Checks\n\n  # @req(R1)\n  def test_refund\n    check(refund(5, 2), 3)\n  end\nend\n";
const RUBY_PAY: &str = "def refund(paid, fee)\n  paid - fee\nend\n";

fn ruby_pair(one: bool, two: bool) -> (Files, [&'static str; 2]) {
    let body = |on| {
        if on {
            "    assert_equal want, got\n"
        } else {
            ""
        }
    };
    let text = |on| {
        format!(
            "module Checks\n  def check(got, want)\n{}  end\nend\n",
            body(on)
        )
    };
    let of = files(&[
        ("pay.rb", RUBY_PAY),
        ("test/helpers.rb", &text(one)),
        ("test/old_helpers.rb", &text(two)),
        ("test/refund_test.rb", RUBY_TEST),
    ]);
    (of, ["test/helpers.rb:2", "test/old_helpers.rb:2"])
}

fn ruby_top(one: bool, two: bool) -> (Files, [&'static str; 2]) {
    let body = |on| if on { "  assert_equal want, got\n" } else { "" };
    let text = |on| format!("def check(got, want)\n{}end\n", body(on));
    let of = files(&[
        ("pay.rb", RUBY_PAY),
        ("test/helpers.rb", &text(one)),
        ("test/old_helpers.rb", &text(two)),
        (
            "test/refund_test.rb",
            &RUBY_TEST.replace("  include Checks\n\n", ""),
        ),
    ]);
    (of, ["test/helpers.rb:1", "test/old_helpers.rb:1"])
}

/// With a command that does not say what is built.
fn go_pair(one: bool, two: bool) -> (Files, [&'static str; 2]) {
    let body = |on| if on { GO_FULL } else { "" };
    let of = go(&[
        ("helpers_test.go", go_file("", body(one))),
        (
            "more_test.go",
            go_file("//go:build integration\n\n", body(two)),
        ),
    ]);
    (of, ["helpers_test.go:5", "more_test.go:7"])
}

const PAIRS: [(&str, Pair); 6] = [
    ("Python's if and else", python_pair),
    ("opposite #[cfg]s", rust_pair),
    ("modules under opposite #[cfg]s", rust_modules),
    ("a Ruby module in two files", ruby_pair),
    ("a Ruby function in two files", ruby_top),
    ("Go files, once under a tag", go_pair),
];

// @req(CP-81)
// Of two definitions of a name one checked something and the other nothing,
// and nobody can tell which runs: the test had full credit. It now says which
// two they are, and where both check nothing has changed.
#[cfg(unix)]
#[test]
fn two_definitions_that_disagree_are_told() {
    let mut wrong = Vec::new();
    for (name, pair) in PAIRS {
        for (one, two) in [(true, true), (true, false), (false, true), (false, false)] {
            let (of, [first, second]) = pair(one, two);
            let (r, kinds) = verified(&of, "true");
            let limits = (r.limitations.iter()).find(|l| l.contains(" checks only by "));
            let (does, not) = if one {
                (first, second)
            } else {
                (second, first)
            };
            let two_places = format!("which checks something at {does} and nothing at {not}.");
            let right = match limits {
                Some(l) => one != two && kinds.is_empty() && l.contains(&two_places),
                None => one == two && kinds == if one { "" } else { EMPTY },
            };
            if !right {
                wrong.push(format!("{name} {one} {two}: {kinds:?} {limits:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// @req(CP-81)
// Such a test has no more than `traced`, though the run names it; and one that
// asserts something itself keeps what it has.
#[cfg(unix)]
#[test]
fn a_test_with_such_a_helper_is_no_more_than_traced() {
    let ran = "running 1 test\ntest refunds ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
    let level = |one, two, more: &str| {
        let (mut of, _) = rust_pair(one, two);
        let test = of.iter_mut().find(|f| f.0 == "tests/pay.rs").unwrap();
        test.1 = test.1.replace(", 3);\n", &format!(", 3);\n{more}"));
        of.push(("ran.txt".to_string(), ran.to_string()));
        let (r, _) = verified(&of, "cat ran.txt # cargo test");
        let level = serde_json::to_value(r.evidence_level).unwrap();
        level.as_str().unwrap().to_string()
    };
    each([
        case("both check", level(true, true, ""), "tested"),
        case("one checks", level(true, false, ""), "traced"),
        case(
            "it asserts as well",
            level(true, false, "    assert_eq!(shop::refund(5, 5), 0);\n"),
            "tested",
        ),
    ]);
}

// @req(CP-81)
// What is certainly off is no definition, and what is told apart by what it
// takes, or by where it stands, is no other one of the same.
#[cfg(unix)]
#[test]
fn what_is_told_apart_is_in_no_doubt() {
    let checks = "pub fn check(got: i64, want: i64) { assert_eq!(got, want); }\n";
    let nothing = "pub fn check(got: i64, want: i64) { let _ = (got, want); }\n";
    let test = "mod support;\nuse support::check;\n\n// @req(R1)\n#[test]\nfn refunds() {\n    check(shop::refund(5, 2), 3);\n}\n";
    let two = |on: &str, one: &str, other: &str| {
        let helpers = format!("{on}\n{one}\n{other}");
        told(&rust(test, &[("tests/support/mod.rs", &helpers)]))
    };
    let java = |one: &str, two: &str| {
        told(&files(&[
            ("pom.xml", "<project></project>"),
            (
                "src/main/java/p/Pay.java",
                "package p;\npublic class Pay { public static int refund(int a, int b) { return a - b; } }\n",
            ),
            (
                "src/test/java/p/Checks.java",
                &format!(
                    "package p;\nimport static org.junit.jupiter.api.Assertions.assertEquals;\nclass Checks {{\n  static void paid(int got, int want) {{ {one} }}\n  static void paid(String got, int want) {{ {two} }}\n}}\n"
                ),
            ),
            (
                "src/test/java/p/PayTest.java",
                "package p;\nimport org.junit.jupiter.api.Test;\nclass PayTest {\n  // @req(R1)\n  @Test void refunds() {\n    Checks.paid(Pay.refund(5, 2), 3);\n  }\n}\n",
            ),
        ]))
    };
    let within = |body: &str| {
        let helpers = format!("pub fn check(got: i64, want: i64) {{\n    {body}\n}}\n");
        told(&rust(test, &[("tests/support/mod.rs", &helpers)]))
    };
    let typed = |stub: &str| {
        let (mut of, _) = python_pair(true, true);
        let helpers = of.iter_mut().find(|f| f.0 == "tests/helpers.py").unwrap();
        helpers.1 = helpers.1.replacen("assert got == want", stub, 1);
        helpers.1 = helpers
            .1
            .replace("import sys", "from typing import TYPE_CHECKING");
        helpers.1 = (helpers.1).replace("sys.platform == \"win32\"", "TYPE_CHECKING");
        told(&of)
    };
    // The other arm says that it does not check.
    let within_pair = |body: &str| {
        let of = under(
            ("feature = \"full\"", REAL),
            ("not(feature = \"full\")", body),
        );
        told(&rust(test, &[("tests/support/mod.rs", &of)]))
    };
    let arms = |on: &str, body: &str| {
        let (mut of, _) = python_pair(true, false);
        let helpers = of.iter_mut().find(|f| f.0 == "tests/helpers.py").unwrap();
        let text = helpers.1.replace(
            "import sys",
            "import sys, pytest\nfrom typing import TYPE_CHECKING",
        );
        let text = text.replace("sys.platform == \"win32\"", on);
        helpers.1 = text.replace("        pass\n", &format!("        {body}\n"));
        told(&of)
    };
    let else_arm = |body: &str| arms("sys.version_info >= (3, 9)", body);
    let not_typed = |body: &str| arms("not TYPE_CHECKING", body);
    let equal = "assertEquals(want, got);";
    let apart = |one: &str, two: &str| {
        let own = |body: &str| format!("def check(got, want):\n    {body}\n");
        told(&files(&[
            ("pay.py", "def refund(a, b):\n    return a - b\n"),
            ("tests/__init__.py", ""),
            ("tests/helpers.py", &own(one)),
            ("tests/old_helpers.py", &own(two)),
            (
                "tests/test_pay.py",
                "from pay import refund\nfrom tests.helpers import check\n\n\n# @req(R1)\ndef test_refund():\n    check(refund(5, 2), 3)\n",
            ),
        ]))
    };
    each([
        case("never on", two("#[cfg(any())]", checks, nothing), EMPTY),
        case("never on, empty", two("#[cfg(any())]", nothing, checks), ""),
        case(
            "none of all",
            two("#[cfg(not(all()))]", checks, nothing),
            EMPTY,
        ),
        case(
            "in a module",
            two("#[cfg(any())]\nmod old {", &format!("{checks}}}"), nothing),
            EMPTY,
        ),
        case(
            "on, in the helper",
            within("#[cfg(not(any()))]\n    assert_eq!(got, want);"),
            "",
        ),
        case("for the type checker", typed("..."), ""),
        case("false", two("#[cfg(false)]", checks, nothing), EMPTY),
        case("not true", two("#[cfg(not(true))]", nothing, checks), ""),
        // No condition for the file.
        case(
            "an attribute under one",
            two(
                "#![cfg_attr(not(feature = \"full\"), allow(dead_code))]",
                nothing,
                &format!("pub mod other {{\n{checks}}}\n"),
            ),
            EMPTY,
        ),
        case(
            "true",
            within("#[cfg(true)]\n    assert_eq!(got, want);"),
            "",
        ),
        case("overloads", java(equal, equal), ""),
        case(
            "one does not compile",
            within_pair("compile_error!(\"x\")"),
            "",
        ),
        case("one panics", within_pair("panic!(\"x\")"), ""),
        case(
            "one does nothing",
            within_pair("let _ = (got, want);"),
            SPLIT,
        ),
        case(
            "Python: one raises",
            else_arm("raise RuntimeError(got)"),
            "",
        ),
        case("Python: one skips", else_arm("pytest.skip(\"no\")"), ""),
        case("Python: one passes", else_arm("pass"), SPLIT),
        case("not for the type checker", not_typed("..."), ""),
        case("another module", apart("pass", "assert got == want"), EMPTY),
        case("another, empty", apart("assert got == want", "pass"), ""),
    ]);
}

const REAL: &str = "assert_eq!(got, want);";

/// Two definitions of `check`, each under its condition and with its body.
fn under(one: (&str, &str), two: (&str, &str)) -> String {
    let own = |(on, body): (&str, &str)| {
        format!("#[cfg({on})]\npub fn check(got: i64, want: i64) {{ {body} }}\n")
    };
    own(one) + &own(two)
}

/// The same with the module that has them, in the file of the test.
fn modules(one: (&str, &str), two: (&str, &str)) -> String {
    let own = |(on, body): (&str, &str)| {
        format!("#[cfg({on})]\nmod support {{ pub fn check(got: i64, want: i64) {{ {body} }} }}\n")
    };
    let test =
        "// @req(R1)\n#[test]\nfn refunds() {\n    support::check(shop::refund(5, 2), 3);\n}\n";
    own(one) + &own(two) + test
}

// @req(CP-81)
// `cfg(test)` was taken to hold wherever a test calls: a helper of the library
// that is real under it and empty without it had full credit in `tests/`,
// where the library is built without it, and the right way round had less.
#[cfg(unix)]
#[test]
fn cfg_test_holds_for_the_tests_of_the_crate_itself() {
    const PAY: &str = "pub fn refund(paid: i64, fee: i64) -> i64 { paid - fee }\n";
    let test = |at: &str| {
        format!(
            "// @req(R1)\n#[test]\nfn refunds() {{\n    {at}check(shop::refund(5, 2), 3);\n}}\n"
        )
    };
    // The helper is of the library; the test in `tests/`, in the library, or
    // in `tests/` with the helper in another crate.
    let library = |helpers: &str| {
        let mut of = rust(&test("shop::"), &[]);
        of[1].1 = format!("{PAY}{helpers}");
        told(&of)
    };
    let unit = |helpers: &str| {
        let test = test("super::").replace("shop::refund", "super::refund");
        let mut of = rust("", &[]);
        of[1].1 = format!("{PAY}{helpers}#[cfg(test)]\nmod tests {{\n{test}}}\n");
        told(&of)
    };
    let other = |helpers: &str| {
        let kit = "[package]\nname = \"test_support\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
        let mut of = rust(
            &test("test_support::"),
            &[
                ("test_support/Cargo.toml", kit),
                ("test_support/src/lib.rs", helpers),
            ],
        );
        of[0].1 += "[workspace]\nmembers = [\"test_support\"]\n[dev-dependencies]\ntest_support = { path = \"test_support\" }\n";
        told(&of)
    };
    const NOTHING: &str = "let _ = (got, want);";
    // The package is a dependency of its own tests: then there are two of the
    // library, and its name is for the one without `test`.
    let itself_by = |helpers: &str, usings: &str, call: &str, top: &str| {
        let mut of = rust("", &[("src/testing.rs", helpers)]);
        of[0].1 += "[dev-dependencies]\nshop = { path = \".\" }\n";
        of[1].1 = format!(
            "{top}{PAY}pub mod testing;\n#[cfg(test)]\nmod tests {{\n    {usings}\n    // @req(R1)\n    #[test]\n    fn refunds() {{\n        {call}(super::refund(5, 2), 3);\n    }}\n}}\n"
        );
        told(&of)
    };
    let itself = |usings: &str, call: &str, top: &str| {
        let with = under(("test", REAL), ("not(test)", NOTHING));
        itself_by(&with, usings, call, top)
    };
    // A path that starts in the crate can lead to the other one of the two.
    const AS_T: &str = "#[cfg(test)]\nuse shop::testing as t;\n";
    const PRELUDE: &str = "#[cfg(test)]\nmod prelude {\n    pub use shop::testing::check;\n}\n";
    let renamed = [
        ("", "super::t::check", AS_T),
        ("", "crate::t::check", AS_T),
        ("use super::t;", "t::check", AS_T),
        (
            "",
            "super::check",
            "#[cfg(test)]\nuse shop::testing::check;\n",
        ),
        ("", "crate::prelude::check", PRELUDE),
        ("", "other::testing::check", "extern crate shop as other;\n"),
    ];
    let mut cases = Vec::new();
    for (usings, call, top) in renamed {
        let name = format!("{call} {usings}");
        cases.push(case(&name, itself(usings, call, top), EMPTY));
        let one = format!("pub fn check(got: i64, want: i64) {{ {REAL} }}\n");
        cases.push(case(&name, itself_by(&one, usings, call, top), ""));
    }
    // Three, of which the run may have the empty one.
    let three = format!(
        "#[cfg(not(test))]\npub fn check(got: i64, want: i64) {{ {NOTHING} }}\n{}",
        under(
            ("all(test, feature = \"full\")", REAL),
            ("all(test, not(feature = \"full\"))", NOTHING)
        )
    );
    let of = itself_by(&three, "", "crate::testing::check", "");
    cases.push(case("three", of, EMPTY));
    let both = under(("test", REAL), ("not(test)", REAL));
    let with = under(("test", REAL), ("not(test)", NOTHING));
    let without = under(("test", NOTHING), ("not(test)", REAL));
    let open = under(
        ("any(test, feature = \"full\")", REAL),
        ("not(any(test, feature = \"full\"))", NOTHING),
    );
    cases.extend([
        case("the library, with it", library(&with), EMPTY),
        case("its own test, with it", unit(&with), ""),
        case("its own test, without it", unit(&without), EMPTY),
        case("its own test, both", unit(&both), ""),
        case("its own test, or a feature", unit(&open), ""),
        case("another crate, with it", other(&with), EMPTY),
        case("another crate, without it", other(&without), ""),
        case("another crate, both", other(&both), ""),
        case("another crate, or a feature", other(&open), SPLIT),
        case("itself", itself("", "shop::testing::check", ""), EMPTY),
        case("::itself", itself("", "::shop::testing::check", ""), EMPTY),
        case(
            "a module of itself",
            itself("use shop::testing;", "testing::check", ""),
            EMPTY,
        ),
        case(
            "itself by another name",
            itself("use shop as s;", "s::testing::check", ""),
            EMPTY,
        ),
        // It has the real one: that is not told from the others.
        case("the crate", itself("", "crate::testing::check", ""), EMPTY),
        case(
            "the crate by its name",
            itself("", "shop::testing::check", "extern crate self as shop;\n"),
            EMPTY,
        ),
    ]);
    each(cases);
}

// @req(CP-81)
// A helper that a module passes on from one of two that a build has was found
// to check nothing. That two disagree is said in place of a credit, not of a
// finding: it stays.
#[cfg(unix)]
#[test]
fn a_helper_that_is_passed_on_from_two_modules_is_still_reported() {
    let passed = |one: &str, two: &str| {
        let (full, not) = ("feature = \"full\"", "not(feature = \"full\")");
        let of = |on: &str, body: &str| {
            format!(
                "#[cfg({on})]\nmod m {{\n    pub fn check(got: i64, want: i64) {{ {body} }}\n}}\n"
            )
        };
        let helpers = format!("{}{}pub use m::check;\n", of(full, one), of(not, two));
        told(&rust(
            "mod support;\n\n// @req(R1)\n#[test]\nfn refunds() {\n    support::check(shop::refund(5, 2), 3);\n}\n",
            &[("tests/support/mod.rs", &helpers)],
        ))
    };
    each([
        case("one is empty", passed(REAL, ""), EMPTY),
        case("the other is", passed("", REAL), EMPTY),
        case("both are", passed("", ""), EMPTY),
        // Not told from the others: the way out is one definition.
        case("none is", passed(REAL, REAL), EMPTY),
    ]);
}

// @req(CP-81)
// What is written for another system is not there on this one: it no longer
// leaves open which of two runs, unless the tests may be built for another.
#[cfg(unix)]
#[test]
fn a_condition_on_the_system_is_settled_for_this_one() {
    let on = std::env::consts::OS;
    let (here, away) = (
        format!("target_os = \"{on}\""),
        format!("not(target_os = \"{on}\")"),
    );
    let test = "mod support;\n\n// @req(R1)\n#[test]\nfn refunds() {\n    support::check(shop::refund(5, 2), 3);\n}\n";
    let seen = |helpers: &str, command: &str, beside: &[(&str, &str)]| {
        let mut of = rust(test, &[("tests/support/mod.rs", helpers)]);
        of.extend(files(beside));
        let (r, kinds) = verified(&of, command);
        let split = r.limitations.iter().any(|l| l.contains(" checks only by "));
        if split { SPLIT.to_string() } else { kinds }
    };
    // It is not what runs Cargo that is asked about here: it ends at once.
    const PLAIN: &str = "cargo test --manifest-path none";
    let mut cases = Vec::new();
    for (here, away) in [
        ("unix", "windows"),
        ("unix", "not(unix)"),
        (&*here, &*away),
        ("target_family = \"unix\"", "target_family = \"windows\""),
    ] {
        for (one, two, want) in [(REAL, "", ""), ("", REAL, EMPTY), (REAL, REAL, "")] {
            let (one, two) = ((here, one), (away, two));
            let name = format!("{one:?} {two:?}");
            cases.push(case(&name, seen(&under(one, two), PLAIN, &[]), want));
        }
    }
    let pair = under(("unix", REAL), ("windows", ""));
    let miri = under(("miri", ""), ("not(miri)", REAL));
    // What a script, another tool or an alias builds for is not known.
    for command in [
        "true",
        "make test",
        "./test.sh",
        "cross test",
        "cargo tst",
        "cargo zigbuild --tests",
        "cargo test --target x86_64-pc-windows-gnu --manifest-path none",
        "CARGO_BUILD_TARGET=x86_64-pc-windows-gnu cargo test --manifest-path none",
        "cargo test --manifest-path none; true",
        "cargo test --manifest-path none\\ntrue",
        "RUSTUP_TOOLCHAIN=stable cargo test --manifest-path none",
    ] {
        cases.push(case(command, seen(&pair, command, &[]), SPLIT));
    }
    for (config, want) in [
        ("[build]\ntarget = \"x86_64-pc-windows-gnu\"\n", SPLIT),
        ("include = \"more.toml\"\n", SPLIT),
        (
            "[alias]\nt = \"test --target x86_64-pc-windows-gnu\"\n",
            SPLIT,
        ),
        ("[build]\njobs = 2\n", ""),
    ] {
        let of = seen(&pair, PLAIN, &[(".cargo/config.toml", config)]);
        cases.push(case(config, of, want));
    }
    for (toolchain, want) in [
        (
            "[toolchain]\nchannel = \"stable-x86_64-pc-windows-gnu\"\n",
            SPLIT,
        ),
        ("[toolchain]\nchannel = \"stable\"\n", ""),
    ] {
        let of = seen(&pair, PLAIN, &[("rust-toolchain.toml", toolchain)]);
        cases.push(case(toolchain, of, want));
    }
    cases.extend([
        case(
            "RUST_LOG=x",
            seen(&pair, &format!("RUST_LOG=x {PLAIN}"), &[]),
            "",
        ),
        case("without Miri", seen(&miri, PLAIN, &[]), ""),
        case("with Miri", seen(&miri, "true miri", &[]), SPLIT),
    ]);
    each(cases);
}

// @req(CP-81)
// A definition that is left out kept its credit by its name: the real `check`
// of a module that no build has, or of the block for type checkers, stood in
// for the empty one that runs.
#[cfg(unix)]
#[test]
fn what_is_left_out_has_no_credit_by_its_name() {
    let typed = |stub: &str, body: &str| {
        let own = |b: &str| format!("    def check(got, want):\n        {b}\n");
        let helpers = format!(
            "from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n{}else:\n{}",
            own(stub),
            own(body)
        );
        let (mut of, _) = python_pair(true, true);
        of.iter_mut().find(|f| f.0 == "tests/helpers.py").unwrap().1 = helpers;
        told(&of)
    };
    let real = "assert got == want";
    let never = |one, two| told(&rust(&modules(("any()", one), ("all()", two)), &[]));
    each([
        case("for the type checker", typed(real, "pass"), EMPTY),
        case("empty for it", typed("pass", real), ""),
        case("real for both", typed(real, real), ""),
        case("a module never built", never(REAL, ""), EMPTY),
        case("an empty one", never("", REAL), ""),
    ]);
}

// @req(CP-81)
// A helper that checks something on another system and skips the test on this
// one was reported as one that checks nothing.
#[cfg(unix)]
#[test]
fn a_go_helper_that_skips_on_this_system_is_no_empty_one() {
    const SKIPS: &str = "\tt.Skip(\"only there\")\n";
    let (there, here) = ("//go:build never\n\n", "//go:build !never\n\n");
    let run = |beside: &[(&str, String)]| found(&go(beside), "go test ./...");
    let windows = |body: &str| {
        run(&[
            ("check_windows_test.go", go_file("", GO_FULL)),
            (
                "check_other_test.go",
                go_file("//go:build !windows\n\n", body),
            ),
        ])
    };
    let tagged = |one: &str, two: &str| {
        run(&[
            ("a_test.go", go_file(there, one)),
            ("b_test.go", go_file(here, two)),
        ])
    };
    let mut of = go(&[
        ("a_test.go", go_file(there, GO_FULL)),
        ("b_test.go", go_file(here, SKIPS)),
    ]);
    of.push(("ran.txt".into(), "=== RUN   TestRefund\n    b_test.go:9: only there\n--- SKIP: TestRefund (0.00s)\nPASS\nok  \tex.com/shop\t0.003s\n".into()));
    let (ran, _) = verified(&of, "cat ran.txt # go test -v ./...");
    let ran = serde_json::to_value(ran.status).unwrap();
    let ran = ran.as_str().unwrap().to_string();
    let through = go_file("", "\treg(t, got, want)\n");
    let reg = |top: &str, body: &str| go_file(top, body).replace("check(", "reg(");
    let through = run(&[
        ("check_test.go", through),
        ("a_test.go", reg(there, GO_FULL)),
        ("b_test.go", reg(here, SKIPS)),
    ]);
    each([
        case("skips here", tagged(GO_FULL, SKIPS), ""),
        case("skips here, as the run says", ran, "not_tested"),
        case("skips there", tagged(SKIPS, GO_FULL), ""),
        case("empty here", tagged(GO_FULL, ""), EMPTY),
        case("skips but on Windows", windows(SKIPS), ""),
        case("empty but on Windows", windows(""), EMPTY),
        case("by another helper", through, ""),
        case(
            "everywhere",
            run(&[("check_test.go", go_file("", SKIPS))]),
            GONE,
        ),
    ]);
}

/// The Ruby test with these lines at the end of its class, after its class,
/// and in the file of its helpers.
fn ruby(inside: &str, after: &str, helpers: &str) -> String {
    told(&files(&[
        ("pay.rb", RUBY_PAY),
        ("test/helpers.rb", helpers),
        (
            "test/refund_test.rb",
            &format!(
                "require \"minitest/autorun\"\nrequire_relative \"../pay\"\nrequire_relative \"helpers\"\n\nclass RefundTest < Minitest::Test\n  def noop\n  end\n\n  # @req(R1)\n  def test_refund\n    assert_equal 3, refund(5, 2)\n  end\n\n{inside}\nend\n{after}\n"
            ),
        ),
    ]))
}

// @req(CP-81)
// `send(:define_method, :test_refund) { }` in the class writes the test again
// just as `define_method(:test_refund) { }` does, and nothing said so. A list
// before `each` is read as well.
#[cfg(unix)]
#[test]
fn a_ruby_method_is_written_again_by_send_and_by_a_list() {
    let mut cases = Vec::new();
    for (line, want) in [
        ("send(:define_method, :test_refund) { }", GONE),
        ("__send__(:define_method, \"test_refund\") { }", GONE),
        ("public_send(:define_method, :test_refund) { }", GONE),
        ("send(:alias_method, :test_refund, :noop)", GONE),
        ("send(:remove_method, :test_refund)", GONE),
        ("send :undef_method, :test_refund", GONE),
        ("[:test_refund].each { |n| alias_method n, :noop }", DOUBT),
        (
            "%i[test_refund].each { |n| send(:alias_method, n, :noop) }",
            DOUBT,
        ),
        ("self.send(\"define_method\", :test_refund) { }", DOUBT),
        // Other tests, and what makes none.
        (
            "{ a: [9, 1], b: [8, 2] }.each do |n, (p, f)|\n  define_method(\"test_case_#{n}\") { assert_equal p - f, refund(p, f) }\nend",
            "",
        ),
        (
            "%w[x y].each { |n| send(:define_method, \"test_gen_#{n}\") { assert_equal 5, refund(10, 5) } }",
            "",
        ),
        (
            "CASES = [[\"test_a\", 1]]\nCASES.each { |n, v| define_method(n) { assert_equal v, refund(v, 0) } }",
            "",
        ),
        (
            "LOAD.each { |n, v| define_method(\"test_#{n}\") { assert_equal v, refund(v, 0) } }",
            "",
        ),
        ("send(:include, Comparable)", ""),
        ("send(:alias_method, :test_again, :test_refund)", ""),
    ] {
        cases.push(case(line, ruby(line, "", "X = 1\n"), want));
    }
    each(cases);
}

// `del Base` keeps a base from running by itself. A class that extends it may have
// emptied what its tests call, so they stay in doubt (as in 1.0.0-rc.13). Without
// `TestCase` the base is no test by itself, and nothing has to be deleted.
// @req(CP-81)
#[cfg(unix)]
#[test]
fn a_base_class_that_is_deleted_leaves_its_tests_in_doubt() {
    let base = |of: &str| {
        format!(
            "class Base{of}:\n    def check(self, a, b):\n        self.assertEqual(a, b)\n\n    # @req(R1)\n    def test_refund(self):\n        self.check(refund(5, 3), 2)\n\n"
        )
    };
    let whole = base("(unittest.TestCase)");
    let small = "class TestSmall(Base):\n    n = 4\n\n";
    let empty = "class TestSmall(Base):\n    def check(self, a, b):\n        pass\n\n";
    let mixed = "class TestSmall(Base, unittest.TestCase):\n    n = 4\n";
    let cases = [
        ("no_del", format!("{whole}{small}"), ""),
        ("extended", format!("{whole}{small}del Base\n"), DOUBT),
        ("emptied", format!("{whole}{empty}del Base\n"), DOUBT),
        ("nobody", format!("{whole}del Base\n"), GONE),
        ("mixin", format!("{}{mixed}", base("")), ""),
    ];
    each(cases.map(|(name, tail, want)| {
        let test = format!("import unittest\nfrom shop.pay import refund\n\n{tail}");
        let files = files(&[
            ("shop/pay.py", "def refund(a, b):\n    return a - b\n"),
            ("tests/test_pay.py", &test),
        ]);
        case(name, told(&files), want)
    }));
}

// A check that one of two definitions leaves out, and one that a release build
// leaves out, vouched for each other: in such a build neither checks.
// @req(CP-81)
#[cfg(unix)]
#[test]
fn two_checks_that_may_be_left_out_do_not_vouch_for_each_other() {
    let two = "#[cfg(feature = \"strict\")]\nfn check(a: i64, b: i64) {\n    assert_eq!(a, b);\n}\n#[cfg(not(feature = \"strict\"))]\nfn check(_a: i64, _b: i64) {}\n";
    let split = "check(refund(5, 3), 2);";
    let debug = "debug_assert_eq!(refund(5, 3), 2);";
    let cases = [
        ("alone", split.to_string(), SPLIT),
        ("with_debug", format!("{split}\n    {debug}"), SPLIT),
        ("behind_debug", format!("{debug}\n    {split}"), SPLIT),
        ("with_a_path", format!("std::{debug}\n    {split}"), SPLIT),
        (
            "with_a_real_one",
            format!("{split}\n    assert_eq!(refund(5, 3), 2);"),
            "",
        ),
        // It has a limitation of its own that starts with the same words.
        ("debug_only", debug.to_string(), SPLIT),
    ];
    let of = |body: &str, more: &str| {
        let test = format!(
            "use shop::refund;\n\n{two}\n{more}\n// @req(R1)\n#[test]\nfn refunds() {{\n    {body}\n}}\n"
        );
        rust(&test, &[])
    };
    each(cases.map(|(name, body, want)| case(name, told(&of(&body, "")), want)));
    // A build that has debug assertions runs them, and there they vouch.
    let own = "fn debug_assert_paid(a: i64, b: i64) {\n    assert_eq!(a, b);\n}\n";
    let paid = "debug_assert_paid(refund(5, 3), 2);";
    let (dev, release) = (
        "`test` profile [unoptimized + debuginfo]",
        "`release` profile [optimized]",
    );
    let levels = [
        ("split_dev", split.to_string(), dev, "traced"),
        ("both_dev", format!("{split}\n    {debug}"), dev, "tested"),
        (
            "both_release",
            format!("{split}\n    {debug}"),
            release,
            "traced",
        ),
        (
            "own_release",
            format!("{split}\n    {paid}"),
            release,
            "tested",
        ),
    ];
    each(levels.map(|(name, body, built, want)| {
        let mut of = of(&body, own);
        let ran = format!("    Finished {built} target(s) in 0.40s\n     Running tests/pay.rs (target/x/pay-0a1b)\n\nrunning 1 test\ntest refunds ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\n");
        of.extend(files(&[("ran.txt", &ran)]));
        let (r, _) = verified(&of, "cat ran.txt # cargo test");
        case(name, r.evidence_level.label().to_string(), want)
    }));
}

// @req(CP-81)
// The project may open the module of Minitest's assertions again, as it may
// its class: an `assert_equal` that is written there is the one that runs.
#[cfg(unix)]
#[test]
fn minitests_assertions_may_be_opened_again() {
    let empty = "  def assert_equal(*) = nil\n";
    let wraps =
        "  alias old_equal assert_equal\n  def assert_equal(a, b, m = nil) = old_equal(a, b, m)\n";
    let method = wraps.replace("alias old_equal", "alias_method :old_equal, :");
    let method = method.replace(": assert_equal", ":assert_equal");
    let supers = "  def assert_equal(a, b, m = nil)\n    super\n  end\n";
    let others = "  def assert_paid(x) = assert(x)\n";
    let mut cases = Vec::new();
    // One of the project's own that has the same last name.
    for own in [
        format!("module Shop\nmodule Assertions\n{empty}end\nend\n"),
        format!("module Shop::Assertions\n{empty}end\n"),
        format!("class Shop::Assertions\n{empty}end\n"),
    ] {
        cases.push(case(&own, ruby("", "", &own), ""));
    }
    for (body, want) in [
        (empty, EMPTY),
        (wraps, ""),
        (&method, ""),
        (supers, ""),
        (others, ""),
    ] {
        for open in ["module Minitest::Assertions", "class Minitest::Test"] {
            // Of the class this is not told since rc.13.
            if open.starts_with("class") && body.contains("alias") {
                continue;
            }
            let text = format!("{open}\n{body}end\n");
            cases.push(case(&text, ruby("", "", &text), want));
        }
        let text = format!("module Minitest\nmodule Assertions\n{body}end\nend\n");
        cases.push(case(&text, ruby("", "", &text), want));
        let text = format!("module Minitest::Assertions\n{body}end\n");
        let name = format!("in the file: {text}");
        cases.push(case(&name, ruby("", &text, ""), want));
        // Nothing requires the file.
        let mut of = files(&[("pay.rb", RUBY_PAY), ("test/fixtures/quiet.rb", &text)]);
        let test = RUBY_TEST.replace("  include Checks\n\n", "");
        let test = test.replace("check(refund(5, 2), 3)", "assert_equal 3, refund(5, 2)");
        of.push((
            "test/refund_test.rb".into(),
            test.replace("require_relative \"helpers\"\n", ""),
        ));
        cases.push(case(&format!("not required: {text}"), told(&of), ""));
    }
    each(cases);
}

/// Statements that leave a caught panic unjudged; `$` is what gives it, and
/// what follows a `*` is written forty times.
const LEFT: &[&str] = &[
    r##"let _ = $;"##,
    r##"if let Err(e) = $ { eprintln!("{e:?}"); }"##,
    r##"match $ { Ok(_) => {} Err(e) => eprintln!("{e:?}") }"##,
    // A name in the text of what writes a line is no use of it, whatever the
    // crate; nor is one in a text for a function of which nothing is known.
    r##"if let Err(e) = $ { error!("{e:?}"); }"##,
    r##"if let Err(e) = $ { dbg!("{e:?}"); }"##,
    r##"if let Err(e) = $ { tracing::error!("{e:?}"); }"##,
    r##"if let Err(e) = $ { tracing::event!(tracing::Level::ERROR, "{e:?}"); }"##,
    r##"if let Err(e) = $ { defmt::error!("{e:?}"); }"##,
    r##"if let Err(e) = $ { note(format!("{e:?}")); }"##,
    r##"$.unwrap_or_else(|e| eprintln!("{e:?}"));"##,
    r##"$.ok();"##,
    r##"let _ = $.ok();"##,
    r##"$.unwrap_or_default();"##,
    r##"$.unwrap_or(());"##,
    r##"drop($);"##,
    r##"std::mem::drop($);"##,
    r##"match $ { Ok(()) => {} Err(e) if e.is::<String>() => eprintln!("s"), Err(_) => eprintln!("o") }"##,
    r##"$.is_err();"##,
    r##"let _ok = $.is_ok();"##,
    r##"let r = $; if let Err(e) = r { eprintln!("{e:?}"); }"##,
    r##"if $.is_err() { eprintln!("x"); }"##,
    r##"let _ = $.map_err(|e| eprintln!("{e:?}"));"##,
    r##"let _ = $.map_err(|e: Box<dyn std::any::Any + Send>| eprintln!("{e:?}"));"##,
    r##"let r = $;"##,
    r##"match $ { Ok(_) => {} Err(e) => { let m = format!("{e:?}"); eprintln!("{m}"); } }"##,
    r##"let _r = $;"##,
    r##"let r = $; if r.is_err() { println!("x") }"##,
    r##"let r = $; * eprintln!("{r:?}");"##,
    r##"$.inspect_err(|e| eprintln!("{e:?}")).ok();"##,
    r##"let h = std::thread::spawn(|| { assert_eq!(refund(100, 5), 95); }); let _ = h.join();"##,
    r##"let h = std::thread::spawn(|| { assert_eq!(refund(100, 5), 95); }); h.join().ok();"##,
    r##"let h = std::thread::spawn(|| { assert_eq!(refund(100, 5), 95); }); if h.join().is_err() { eprintln!("x"); }"##,
    r##"let _ = std::thread::Builder::new().spawn(|| { assert_eq!(refund(100, 5), 95); }).unwrap().join();"##,
    r##"std::thread::scope(|s| { let _ = s.spawn(|| { assert_eq!(refund(100, 5), 95); }).join(); });"##,
    r##"let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| { assert_eq!(refund(100, 5), 95); })).ok();"##,
];

/// Statements that judge it, or give it to what may.
const JUDGED: &[&str] = &[
    r##"$.unwrap();"##,
    r##"$.expect("x");"##,
    r##"assert!($.is_err());"##,
    r##"let r = $; assert!(r.is_err());"##,
    r##"assert_eq!($.ok(), None);"##,
    r##"let n = $.unwrap_or(()); assert_eq!(n, ());"##,
    r##"if let Err(e) = $ { std::panic::resume_unwind(e); }"##,
    r##"$.ok().expect("no panic");"##,
    r##"match $ { Ok(_) => {} Err(e) => panic!("{e:?}") }"##,
    r##"let r = $; assert!(matches!(r, Err(_)));"##,
    r##"let r = $; let s = format!("{r:?}"); assert!(s.contains("Err"));"##,
    r##"let mut errs = Vec::new(); if let Err(e) = $ { errs.push(e); } assert!(errs.is_empty());"##,
    r##"let mut bad = false; if $.is_err() { bad = true; } assert!(!bad);"##,
    r##"if $.is_err() { eprintln!("ok"); } else { panic!("should panic"); }"##,
    r##"$.unwrap_or_else(|e| panic!("{e:?}"));"##,
    r##"$.unwrap_or_else(|e| std::panic::resume_unwind(e));"##,
    r##"$.unwrap_or_else(report);"##,
    r##"let ok = match $ { Ok(_) => true, Err(_) => false }; assert!(ok);"##,
    r##"let Err(e) = $ else { panic!() };"##,
    r##"judge($);"##,
    r##"let r = $; judge(r);"##,
    r##"match $ { Ok(_) => return, Err(_) => {} } panic!("no");"##,
    r##"let e = $.unwrap_err(); assert!(e.is::<String>());"##,
    r##"let r = $; let f = || r.is_ok(); assert!(f());"##,
    r##"let (a, b) = ($, 1); assert!(a.is_ok());"##,
    r##"if let Err(e) = $ { eprintln!("{e:?}"); panic!("x"); }"##,
    r##"if $.is_err() { std::process::exit(1); }"##,
    r##"let r = $; assert!(r.is_ok(), "{r:?}");"##,
    r##"let r = $; println!("{r:?}"); assert!(r.is_ok());"##,
    r##"let r = $; * eprintln!("{r:?}"); r.unwrap();"##,
    r##"dbg!($).unwrap();"##,
    r##"let Err(e) = $ else { return }; std::panic::panic_any(e);"##,
    r##"let h = std::thread::spawn(|| { assert_eq!(refund(100, 5), 95); }); h.join().unwrap();"##,
    r##"let h = std::thread::spawn(|| { assert_eq!(refund(100, 5), 95); }); while !h.is_finished() {} assert!(h.join().is_ok());"##,
    r##"std::thread::scope(|s| { s.spawn(|| { assert_eq!(refund(100, 5), 95); }); });"##,
    r##"std::thread::scope(|s| { let _ = s.spawn(|| { s.spawn(|| { assert_eq!(refund(100, 5), 95); }); }).join(); });"##,
    r##"std::thread::scope(|s| { let h = s.spawn(|| { assert_eq!(refund(100, 5), 95); }); });"##,
    r##"let hs: Vec<_> = (0..2).map(|_| std::thread::spawn(|| { assert_eq!(refund(100, 5), 95); })).collect(); for h in hs { h.join().unwrap(); }"##,
    r##"let x: Option<i32> = Some(1); if let Some(n) = x { println!("{n}"); } assert_eq!(refund(1,1), 0);"##,
];

/// What gives a panic as an error.
const GIVES: [&str; 3] = [
    "std::panic::catch_unwind(|| { assert_eq!(refund(5, 2), 3); })",
    "std::thread::spawn(|| { assert_eq!(refund(5, 2), 3); }).join()",
    "tokio::spawn(async { assert_eq!(refund(5, 2), 3); }).await",
];

// @req(CP-81)
// A caught panic of which nobody asks whether it was one is no check. Only a
// few forms were known: `.ok();`, `drop(…)` and a `match` that only logs had
// full credit.
#[test]
fn a_caught_panic_counts_where_it_is_judged() {
    let mut text = "use shop::*;\n\n".to_string();
    let mut at = Vec::new();
    for (forms, judged) in [(LEFT, false), (JUDGED, true)] {
        for form in forms {
            for gives in GIVES {
                let line = text.matches('\n').count() + 1;
                let body = match form.split_once("* ").filter(|_| form.contains("; * ")) {
                    Some((start, rest)) => {
                        let (often, end) = rest.split_once("; ").unwrap_or((rest, ""));
                        format!("{start}{}{end}", format!("{often};").repeat(40))
                    }
                    None => form.to_string(),
                };
                let body = body.replace("$", gives);
                let body = body.replace("refund(100, 5), 95", "refund(5, 2), 3");
                write!(text, "#[test]\nfn t{line}() {{\n    {body}\n}}\n\n").unwrap();
                at.push((line, body, judged));
            }
        }
    }
    let repo = tempfile::tempdir().unwrap();
    write(repo.path(), &rust(&text, &[]));
    let report = scan_only(repo.path(), None).unwrap();
    assert_eq!(report.tests.len(), at.len());
    let empty = |f: &&codeproof::model::Finding| kinds(std::iter::once(f.kind)) == EMPTY;
    let empty: BTreeSet<usize> = report
        .findings
        .iter()
        .filter(empty)
        .map(|f| f.line)
        .collect();
    let wrong: Vec<_> = (at.iter())
        .filter(|(line, _, judged)| {
            (empty.contains(line) || empty.contains(&(line + 1))) == *judged
        })
        .map(|(_, body, judged)| format!("{judged}: {body}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Whether four times as much takes less than eight times as long, by the
/// best of several rounds: one alone also measures what else runs.
fn grows(name: &str, small: usize, round: impl Fn(usize) -> Duration) {
    let within = |a: Duration, b: Duration| b < a * 8 + Duration::from_millis(500);
    let (mut a, mut b) = (Duration::MAX, Duration::MAX);
    for _ in 0..4 {
        a = a.min(round(small));
        b = b.min(round(small * 4));
        if within(a, b) {
            return;
        }
    }
    panic!("{name}: {small} took {a:?}, four times as many {b:?}");
}

fn timed(files: &Files) -> Duration {
    let repo = tempfile::tempdir().unwrap();
    write(repo.path(), files);
    let start = Instant::now();
    let report = scan_only(repo.path(), None).unwrap();
    let took = start.elapsed();
    assert!(!report.tests.is_empty());
    took
}

// @req(CP-81)
// Each macro of a file asked all globs of the file which are of its module:
// four times the modules took sixteen times as long.
#[test]
fn the_globs_of_a_file_are_read_once() {
    let support =
        "#[macro_export]\nmacro_rules! same { ($a:expr, $b:expr) => { assert_eq!($a, $b) }; }\n";
    grows("modules with a glob", 500, |n| {
        let mut text = String::new();
        for i in 0..n {
            write!(text, "mod m{i} {{\n    use shop::*;\n    #[test]\n    fn t() {{ same!(refund(5, 2), 3); }}\n}}\n").unwrap();
        }
        let mut of = rust(&text, &[]);
        of[1].1 += support;
        timed(&of)
    });
    grows("statements on caught panics", 1_000, |n| {
        let mut text = "use shop::*;\n#[test]\nfn t() {\n".to_string();
        for i in 0..n {
            let gives = GIVES[i % 2];
            writeln!(
                text,
                "    let r{i} = {gives}; let s{i} = r{i}.is_ok(); println!(\"{{s{i}}}\");"
            )
            .unwrap();
        }
        timed(&rust(&(text + "}\n"), &[]))
    });
    grows("a chain of else if", 1_000, |n| {
        let mut text =
            "use shop::*;\n#[test]\nfn t() {\n    let x = refund(5, 2);\n    if x == 0 {}"
                .to_string();
        for i in 1..n {
            write!(text, " else if x == {i} {{}}").unwrap();
        }
        timed(&rust(&(text + "\n    assert_eq!(x, 3);\n}\n"), &[]))
    });
}
