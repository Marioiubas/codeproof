//! 1.0.0-rc.14: which of several definitions a check is (CP-80, the part of
//! the 1.0.0-rc.13 audit on tags and helpers): files that the build leaves
//! out, definitions of one name that disagree, methods that Ruby and Python
//! take away or write again, and panics of Rust that are caught and left.
//!
//! Each test holds a table: a small repository, and what is found. For each
//! form that checks nothing there is a control that does. No tool of these
//! languages is needed.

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

// @req(CP-80)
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

const CSPROJ: &str = "<Project Sdk=\"Microsoft.NET.Sdk\"><ItemGroup><PackageReference Include=\"xunit\" Version=\"2.9.0\" /></ItemGroup></Project>";

fn csharp(test: &str, beside: &[(&str, &str)]) -> Files {
    let mut of = files(&[
        ("tests/Tests.csproj", CSPROJ),
        (
            "Pay.cs",
            "namespace Shop; public static class Pay { public static int Refund(int a, int b) => a - b; }\n",
        ),
    ]);
    let test = format!(
        "using Xunit;\nnamespace Shop.Tests;\npublic class PayTests {{\n  // @req(R1)\n  [Fact] public void Refunds() {{\n    {test}\n  }}\n}}\n"
    );
    of.push(("tests/PayTests.cs".to_string(), test));
    of.extend(files(beside));
    of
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

fn javascript_pair(one: bool, two: bool) -> (Files, [&'static str; 2]) {
    let body = |on| {
        if on {
            "  expect(got).toBe(want);\n"
        } else {
            ""
        }
    };
    let of = files(&[
        ("pay.js", "exports.refund = (a, b) => a - b;\n"),
        (
            "tests/helpers.js",
            &format!(
                "function check(got, want) {{\n{}}}\nmodule.exports = {{ check }};\n",
                body(one)
            ),
        ),
        (
            "tests/helpers.ts",
            &format!(
                "export function check(got: number, want: number) {{\n{}}}\n",
                body(two)
            ),
        ),
        (
            "tests/pay.test.js",
            "const { refund } = require(\"../pay\");\nconst { check } = require(\"./helpers\");\n// @req(R1)\ntest(\"refund\", () => {\n  check(refund(5, 2), 3);\n});\n",
        ),
    ]);
    (of, ["tests/helpers.js:1", "tests/helpers.ts:1"])
}

fn csharp_pair(one: bool, two: bool) -> (Files, [&'static str; 2]) {
    let body = |on| if on { "Assert.Equal(want, got);" } else { "" };
    let text = |on| {
        format!(
            "using Xunit;\nnamespace Shop.Tests;\npublic static class Checks {{ public static void Paid(int got, int want) {{ {} }} }}\n",
            body(on)
        )
    };
    let old = format!("#if NEVER\n{}#endif\n", text(two));
    let of = csharp(
        "Checks.Paid(Pay.Refund(5, 2), 3);",
        &[("tests/Checks.cs", &text(one)), ("tests/Old.cs", &old)],
    );
    (of, ["tests/Checks.cs:3", "tests/Old.cs:4"])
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

const PAIRS: [(&str, Pair); 8] = [
    ("Python's if and else", python_pair),
    ("opposite #[cfg]s", rust_pair),
    ("modules under opposite #[cfg]s", rust_modules),
    ("a Ruby module in two files", ruby_pair),
    ("a Ruby function in two files", ruby_top),
    ("helpers.ts beside helpers.js", javascript_pair),
    ("a C# class, once under #if", csharp_pair),
    ("Go files, once under a tag", go_pair),
];

// @req(CP-80)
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

// @req(CP-80)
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

// @req(CP-80)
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
    let miri = "#[cfg(miri)]\npub fn check(_: i64, _: i64) {}\n\n#[cfg(not(miri))]\npub fn check(got: i64, want: i64) {\n    assert_eq!(got, want);\n}\n";
    let miri = told(&rust(test, &[("tests/support/mod.rs", miri)]));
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
            "never on, in the helper",
            within("#[cfg(any())]\n    assert_eq!(got, want);"),
            EMPTY,
        ),
        case(
            "never on, by a macro",
            within("if cfg!(any()) { assert_eq!(got, want); }"),
            EMPTY,
        ),
        case(
            "on, in the helper",
            within("#[cfg(not(any()))]\n    assert_eq!(got, want);"),
            "",
        ),
        case("empty for Miri", miri, ""),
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
        case("another module", apart("pass", "assert got == want"), EMPTY),
        case("another, empty", apart("assert got == want", "pass"), ""),
    ]);
}

// @req(CP-80)
// `global using Assert = Quiet;` in another file, and an assertion helper that
// is compiled only with a symbol nobody defines, had full credit.
#[cfg(unix)]
#[test]
fn what_csharp_says_for_the_whole_project_is_read() {
    let quiet = "namespace Shop.Tests;\npublic static class Quiet { public static void Equal(int want, int got) { } }\n";
    let loud = quiet.replace("{ }", "{ if (want != got) throw new System.Exception(); }");
    let equal = "Assert.Equal(3, Pay.Refund(5, 2));";
    let with = |usings: &str, at: &str, quiet: &str| {
        told(&csharp(equal, &[("tests/Quiet.cs", quiet), (at, usings)]))
    };
    let alias = "global using Assert = Shop.Tests.Quiet;\n";
    let conditional = |top: &str, attribute: &str| {
        let text = format!(
            "{top}using System.Diagnostics;\nusing Xunit;\nnamespace Shop.Tests;\npublic static class Checks {{ {attribute} public static void Paid(int want, int got) {{ Assert.Equal(want, got); }} }}\n"
        );
        let call = "Checks.Paid(3, Pay.Refund(5, 2));";
        let mut of = csharp(call, &[("tests/Checks.cs", &text)]);
        // The symbol counts in the file of the call.
        let test = of.iter_mut().find(|f| f.0 == "tests/PayTests.cs").unwrap();
        test.1 = format!("{top}{}", test.1);
        told(&of)
    };
    each([
        case("an alias", with(alias, "tests/Usings.cs", quiet), EMPTY),
        case("one that checks", with(alias, "tests/Usings.cs", &loud), ""),
        case(
            "in another project",
            with(alias, "other/Usings.cs", quiet),
            "",
        ),
        case("no alias", with("", "tests/Usings.cs", quiet), ""),
        case("never", conditional("", "[Conditional(\"NEVER\")]"), SPLIT),
        case(
            "defined there",
            conditional("#define FULL\n", "[Conditional(\"FULL\")]"),
            "",
        ),
        case("DEBUG", conditional("", "[Conditional(\"DEBUG\")]"), ""),
        case(
            "one of two",
            conditional("#define B\n", "[Conditional(\"A\"), Conditional(\"B\")]"),
            "",
        ),
        case(
            "none of two",
            conditional("", "[Conditional(\"A\"), Conditional(\"B\")]"),
            SPLIT,
        ),
        case("without it", conditional("", ""), ""),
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

// @req(CP-80)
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
    let both = under(("test", REAL), ("not(test)", REAL));
    let with = under(("test", REAL), ("not(test)", NOTHING));
    let without = under(("test", NOTHING), ("not(test)", REAL));
    let open = under(
        ("any(test, feature = \"full\")", REAL),
        ("not(any(test, feature = \"full\"))", NOTHING),
    );
    each([
        case("the library, with it", library(&with), EMPTY),
        case("its own test, with it", unit(&with), ""),
        case("its own test, without it", unit(&without), EMPTY),
        case("its own test, both", unit(&both), ""),
        case("its own test, or a feature", unit(&open), ""),
        case("another crate, with it", other(&with), EMPTY),
        case("another crate, without it", other(&without), ""),
        case("another crate, both", other(&both), ""),
        case("another crate, or a feature", other(&open), SPLIT),
    ]);
}

// @req(CP-80)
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
            cases.push(case(&name, seen(&under(one, two), "true", &[]), want));
            let own = told(&rust(&modules(one, two), &[]));
            cases.push(case(&format!("modules {name}"), own, want));
        }
    }
    let pair = under(("unix", REAL), ("windows", ""));
    let target = "[build]\ntarget = \"x86_64-pc-windows-gnu\"\n";
    let within = "pub fn check(got: i64, want: i64) {\n    #[cfg(windows)]\n    assert_eq!(got, want);\n    let _ = (got, want);\n}\n";
    let miri = under(("miri", ""), ("not(miri)", REAL));
    cases.extend([
        case(
            "another target",
            seen(&pair, "true --target x86_64-pc-windows-gnu", &[]),
            SPLIT,
        ),
        case(
            "configured",
            seen(&pair, "true", &[(".cargo/config.toml", target)]),
            SPLIT,
        ),
        case(
            "no target",
            seen(
                &pair,
                "true",
                &[(".cargo/config.toml", "[build]\njobs = 2\n")],
            ),
            "",
        ),
        // The test does check something, there.
        case("a statement", seen(within, "true", &[]), ""),
        case("without Miri", seen(&miri, "true", &[]), ""),
        case("with Miri", seen(&miri, "true miri", &[]), EMPTY),
    ]);
    each(cases);
}

// @req(CP-80)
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

// @req(CP-80)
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
    let through = go_file("", "\treg(t, got, want)\n");
    let reg = |top: &str, body: &str| go_file(top, body).replace("check(", "reg(");
    let through = run(&[
        ("check_test.go", through),
        ("a_test.go", reg(there, GO_FULL)),
        ("b_test.go", reg(here, SKIPS)),
    ]);
    each([
        case("skips here", tagged(GO_FULL, SKIPS), ""),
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

// @req(CP-80)
// `go env -w` keeps settings in a file: with a tag in there it is not known
// which files are built.
#[cfg(unix)]
#[test]
fn what_go_env_keeps_is_read() {
    let of = go(&[
        ("with_test.go", go_file("//go:build full\n\n", GO_FULL)),
        ("without_test.go", go_file("//go:build !full\n\n", "")),
    ]);
    let repo = tempfile::tempdir().unwrap();
    write(repo.path(), &of);
    std::fs::write(repo.path().join("codeproof.toml"), config("go test ./...")).unwrap();
    let kept = repo.path().join("env");
    let run = |text: &str| {
        std::fs::write(&kept, text).unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["scan", ".", "--format", "json", "--no-cache"])
            .current_dir(repo.path())
            .env("GOENV", &kept)
            .env_remove("GOFLAGS")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(text.contains("\"test_cases_found\": 1"), "{out:?}");
        let has = text.contains(EMPTY);
        if has {
            EMPTY.to_string()
        } else {
            String::new()
        }
    };
    each([
        case("a tag", run("GOFLAGS=-tags=full\n"), ""),
        case("something else", run("GOPROXY=off\n"), EMPTY),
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

// @req(CP-80)
// `send(:define_method, :test_refund) { }` in the class writes the test again
// just as `define_method(:test_refund) { }` does, and nothing said so. A list
// of names in the file is read as well.
#[cfg(unix)]
#[test]
fn a_ruby_method_is_written_again_by_send_and_by_a_list() {
    let mut cases = Vec::new();
    for (line, want) in [
        ("send(:define_method, :test_refund) { }", GONE),
        ("self.send(\"define_method\", :test_refund) { }", GONE),
        ("__send__(:define_method, \"test_refund\") { }", GONE),
        ("public_send(:define_method, :test_refund) { }", GONE),
        ("send(:alias_method, :test_refund, :noop)", GONE),
        ("send(:remove_method, :test_refund)", GONE),
        ("send :undef_method, :test_refund", GONE),
        // Minitest runs what is public.
        ("private :test_refund", GONE),
        ("send(:private, :test_refund)", GONE),
        ("[:test_refund].each { |n| alias_method n, :noop }", DOUBT),
        (
            "%i[test_refund].each { |n| send(:alias_method, n, :noop) }",
            DOUBT,
        ),
        (
            "%w[refund other].each do |n|\n  define_method(\"test_#{n}\") { }\nend",
            DOUBT,
        ),
        (
            "%w[refund].each { |n| define_method(:\"test_#{n}\") { } }",
            DOUBT,
        ),
        (
            "NAMES = %i[test_refund].freeze\nNAMES.each { |n| define_method(n) { } }",
            DOUBT,
        ),
        (
            "[[\"test_refund\", 1]].each { |n, v| define_method(n) { } }",
            DOUBT,
        ),
        (
            "instance_methods(false).grep(/^test_/).each { |m| remove_method m }",
            DOUBT,
        ),
        ("n = :test_refund\nalias_method n, :noop", DOUBT),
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
        ("%i[helper].each { |n| private n }", ""),
        ("private :noop", ""),
        ("private :test_refund\n  public :test_refund", ""),
    ] {
        cases.push(case(line, ruby(line, "", "X = 1\n"), want));
    }
    each(cases);
}

// @req(CP-80)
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
            let text = format!("{open}\n{body}end\n");
            cases.push(case(&text, ruby("", "", &text), want));
        }
        let text = format!("module Minitest\nmodule Assertions\n{body}end\nend\n");
        cases.push(case(&text, ruby("", "", &text), want));
        let text = format!("module Minitest::Assertions\n{body}end\n");
        let name = format!("in the file: {text}");
        cases.push(case(&name, ruby("", &text, ""), want));
    }
    each(cases);
}

// @req(CP-80)
// `del Base` after the classes that extend it is how unittest is kept from
// running a base class: those that are left run its tests, and were in doubt.
#[cfg(unix)]
#[test]
fn a_base_that_loses_its_name_leaves_those_that_extend_it() {
    let base = "class Base(unittest.TestCase):\n    # @req(R1)\n    def test_a(self):\n        self.assertEqual(refund(5, 2), 3)\n\n\n";
    let mut cases = Vec::new();
    for (rest, want) in [
        ("class TestX(Base):\n    pass\n\n\ndel Base\n", ""),
        ("class TestX(Base):\n    pass\n\n\nBase = None\n", ""),
        (
            "class Mid(Base):\n    pass\n\n\nclass TestX(Mid):\n    pass\n\n\ndel Mid, Base\n",
            "",
        ),
        ("del Base\n", GONE),
        (
            "del Base\n\n\nclass TestX(unittest.TestCase):\n    pass\n",
            GONE,
        ),
        (
            "class TestX(Base):\n    pass\n\n\ndel Base\ndel TestX\n",
            DOUBT,
        ),
        ("x = Base\ndel Base\n", DOUBT),
        (
            "class TestX(unittest.TestCase):\n    base = Base\n\n\ndel Base\n",
            DOUBT,
        ),
        (
            "if FLAG:\n    class TestX(Base):\n        pass\n\n\ndel Base\n",
            DOUBT,
        ),
        ("    del test_a\n", GONE),
    ] {
        let base = match rest.starts_with(' ') {
            true => base.trim_end().to_string() + "\n\n",
            false => base.to_string(),
        };
        let of = files(&[
            ("pay.py", "def refund(a, b):\n    return a - b\n"),
            (
                "tests/test_pay.py",
                &format!("import unittest\nfrom pay import refund\n\n\n{base}{rest}"),
            ),
        ]);
        cases.push(case(rest, told(&of), want));
    }
    each(cases);
}

/// Statements that leave a caught panic unjudged; `$` is what gives it.
const LEFT: &[&str] = &[
    r##"let _ = $;"##,
    r##"if let Err(e) = $ { eprintln!("{e:?}"); }"##,
    r##"match $ { Ok(_) => {} Err(e) => eprintln!("{e:?}") }"##,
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
    r##"let r = $; let ok = r.is_ok(); println!("{ok}");"##,
    r##"if $.is_err() { eprintln!("x"); }"##,
    r##"if !$.is_ok() { eprintln!("x"); }"##,
    r##"if let Ok(()) = $ { println!("fine"); } else { println!("bad"); }"##,
    r##"_ = $;"##,
    r##"let _ = $.map_err(|e| eprintln!("{e:?}"));"##,
    r##"let _ = $.map_err(|e: Box<dyn std::any::Any + Send>| eprintln!("{e:?}"));"##,
    r##"let ok = match $ { Ok(_) => true, Err(_) => false }; println!("{ok}");"##,
    r##"match $ { Ok(_) => {} Err(_) => return }"##,
    r##"let Ok(_) = $ else { return };"##,
    r##"let r = $;"##,
    r##"let a = $; let b = a.ok(); let c = b.is_some(); drop(c);"##,
    r##"match $ { Ok(_) => {} Err(e) => { let m = format!("{e:?}"); eprintln!("{m}"); } }"##,
    r##"let _r = $;"##,
    r##"let r = $; if r.is_err() { println!("x") }"##,
    r##"$.inspect_err(|e| eprintln!("{e:?}")).ok();"##,
    r##"let h = std::thread::spawn(|| { assert_eq!(refund(100, 5), 95); }); let _ = h.join();"##,
    r##"let h = std::thread::spawn(|| { assert_eq!(refund(100, 5), 95); }); let r = h.join(); r.ok();"##,
    r##"let h = std::thread::spawn(|| { assert_eq!(refund(100, 5), 95); }); let h2 = h; h2.join().ok();"##,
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
    r##"let h = std::thread::spawn(|| { assert_eq!(refund(100, 5), 95); }); h.join().unwrap();"##,
    r##"let h = std::thread::spawn(|| { assert_eq!(refund(100, 5), 95); }); while !h.is_finished() {} assert!(h.join().is_ok());"##,
    r##"std::thread::scope(|s| { s.spawn(|| { assert_eq!(refund(100, 5), 95); }); });"##,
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

// @req(CP-80)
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
                let body = form.replace("$", gives);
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

// @req(CP-80)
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
    // What is made of one result is made of the one before: each was judged by
    // all ways that lead to it.
    grows("layers of one variable", 6, |n| {
        let mut text = format!(
            "use shop::*;\n#[test]\nfn t() {{\n    let v0 = {};\n",
            GIVES[0]
        );
        for i in 0..7 {
            let line = format!("    let v{} = v{i}.as_ref();\n", i + 1);
            text += &line.repeat(n);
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
    grows("names made of a list", 1_000, |n| {
        let mut text = "class PayTest < Minitest::Test\n".to_string();
        for i in 0..n {
            write!(text, "  def test_a{i}\n    assert_equal 3, refund(5, 2)\n  end\n  %w[x{i} y{i}].each {{ |n| define_method(\"test_#{{n}}\") {{ assert_equal 3, refund(5, 2) }} }}\n").unwrap();
        }
        let test = text + "end\n";
        timed(&files(&[("pay.rb", RUBY_PAY), ("test/pay_test.rb", &test)]))
    });
}
