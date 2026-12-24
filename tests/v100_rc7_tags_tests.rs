//! 1.0.0-rc.7: tags, skips and checks that cannot fail (CP-75, the static
//! part of the 1.0.0-rc.6 audit, its findings T2 to T10).
//!
//! The cases are in `fixtures/static/rc7_tags_cases.json`, by the audit's
//! item: small repositories, each scanned on its own, with every finding
//! expected. Each defect is beside controls that keep their credit.

use codeproof::analyzer::{ScannedFile, analyze_source, unbound_tags};
use codeproof::language::Language;
use codeproof::model::TestCase;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn found(report: &Value) -> Vec<String> {
    let mut all: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let file = Path::new(f["file"].as_str().unwrap());
            format!(
                "{}:{}:{}",
                f["kind"].as_str().unwrap(),
                file.file_name().unwrap().to_string_lossy(),
                f["line"]
            )
        })
        .collect();
    all.sort();
    all
}

/// Scans every case of an audit item and reports all that differ.
fn item(id: &str, at_least: usize) {
    let text = include_str!("../fixtures/static/rc7_tags_cases.json");
    let all: Value = serde_json::from_str(text).unwrap();
    let cases = all[id].as_object().unwrap();
    assert!(cases.len() >= at_least, "{id}: {} cases", cases.len());
    let mut wrong = Vec::new();
    for (name, case) in cases {
        let repo = tempfile::tempdir().unwrap();
        for (path, text) in case["files"].as_object().unwrap() {
            let p = repo.path().join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text.as_str().unwrap()).unwrap();
        }
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["scan", ".", "--format", "json", "--no-cache"])
            .current_dir(repo.path())
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&o.stdout)
            .unwrap_or_else(|e| panic!("{name}: {e}: {}", String::from_utf8_lossy(&o.stderr)));
        let expected: Vec<&str> = case["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap())
            .collect();
        let got = (
            o.status.code().unwrap_or(-1),
            report["test_cases_found"].as_u64(),
            found(&report),
        );
        if got.0 != case["exit"] || got.1 != case["tests"].as_u64() || got.2 != expected {
            wrong.push(format!(
                "{name}: got {got:?}, expected exit {} with {} tests and {expected:?}",
                case["exit"], case["tests"]
            ));
        }
    }
    assert!(wrong.is_empty(), "{id}:\n{}", wrong.join("\n"));
}

// T3: a skip in a set-up hook skips every test the hook applies to, and none
// of them was reported. A skip under a condition, a hook of another group and
// an inherited hook that is overridden stay silent.
// @req(CP-75)
#[test]
fn a_set_up_hook_that_always_skips_skips_its_tests() {
    item("T3", 100);
}

// T4: the panic of a failed assertion is in the result of `join`, and a test
// that waited for many threads or tasks and dropped the results was credited.
// Results that are looked at, and futures nobody spawned, keep their credit.
// @req(CP-75)
#[test]
fn a_thread_whose_result_is_dropped_checks_nothing() {
    item("T4", 56);
}

// T5: testify's mock assertions were not counted, so valid Go tests were
// refused as assertionless.
// @req(CP-75)
#[test]
fn a_go_mock_that_is_checked_is_an_assertion() {
    item("T5", 12);
}

// T6: a marker behind a line also silenced the next one, and so did prose
// that only mentions the marker.
// @req(CP-75)
#[test]
fn a_suppression_covers_the_line_it_stands_for() {
    item("T6", 25);
}

// T7: in `proptest!` a comparison with itself and a check after `return` were
// counted.
// @req(CP-75)
#[test]
fn a_property_that_cannot_fail_checks_nothing() {
    item("T7", 17);
}

// T8: a check under a condition that never holds as written was counted:
// a constant that is `false`, `a != a`, `case false`, a loop of no rounds.
// @req(CP-75)
#[test]
fn a_check_that_never_runs_checks_nothing() {
    item("T8", 59);
}

// T9: the checks of Playwright for .NET, Roslyn, Snapshooter, RuboCop,
// rspec-wait and of several Go libraries were refused as assertionless.
// @req(CP-75)
#[test]
fn the_checks_of_more_libraries_count() {
    item("T9", 33);
}

// Suspected by the audit: an assertion scope nobody disposes, a query nobody
// reads, a task nobody awaits, `if: false`, an empty `let`.
// @req(CP-75)
#[test]
fn a_check_whose_failure_nobody_sees_checks_nothing() {
    item("more", 24);
}

// What the review of the first round found. A name was taken to stand for the
// definition that skips when it had another one too: under `#if` or a build
// constraint, in a nearer `conftest.py`, in a subclass, as a variable, a
// parameter or a method of something else (`Order.pending`). Checks of a
// project's own were credited by their names, and a constant of one test was
// read in the next. Each is beside a control whose skip or check is shown.
// @req(CP-75)
#[test]
fn a_name_that_may_be_something_else_proves_nothing() {
    item("review", 240);
}

// The second review of them. A base suite whose fixture skips until an heir
// provides one was reported although the heir does; Vitest's
// `ctx.skip(condition)`, a skip in a `subTest`, in the message of an `assert`
// or by a method that an included module has, and a Go helper of `p_test` that
// a test of `p` does not see were taken for one that always happens. A
// comment behind a decorator hid it, prose such as `# TODO: remove
// codeproof:ignore[skipped_test]` suppressed, and a marker behind the
// annotation of a Kotlin test named in backticks did not.
// @req(CP-75)
#[test]
fn what_an_heir_provides_or_a_comment_says_is_not_mistaken() {
    item("review2", 60);
}

// The third review. Any subclass, even an empty one, or one of another class
// of the same name, silenced a hook that skips through a method, and a skip in
// the only `subTest` of a test did; so did a comment line before the `true` of
// a constant that leaves a test early. And a shared test that another module
// imports and gives its own fixture, a subclass by another name for its base
// or in Kotlin of a Java class, and a comment among the options of a fixture
// led to findings on tests that run.
// @req(CP-75)
#[test]
fn only_an_heir_that_changes_a_hook_makes_it_undecided() {
    item("review3", 110);
}

// The fourth review. An heir that gets another hook or helper without a
// definition in its body was taken to leave it as it is: by a decorator, class
// keywords, a macro, an import in its body, an assignment in one of its
// methods or from outside, another part of a C# `partial` class or a Ruby
// class that is opened again; so was one whose base is an expression. Each is
// beside heirs that are marked, extended or opened again and change nothing.
// @req(CP-75)
#[test]
fn an_heir_that_may_get_another_hook_makes_it_undecided() {
    item("review4", 85);
}

/// The line that is named, and a part of the reason.
type Idle = Option<(u64, &'static str)>;

/// What `scan` says of a repository of one file on the standard error.
fn notes(path: &str, source: &str) -> (Vec<String>, Value) {
    let repo = tempfile::tempdir().unwrap();
    std::fs::write(repo.path().join(path), source).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["scan", ".", "--format", "json", "--no-cache"])
        .current_dir(repo.path())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&o.stderr)
        .lines()
        .filter(|l| l.contains("codeproof:ignore"))
        .map(str::to_string)
        .collect();
    (said, serde_json::from_slice(&o.stdout).unwrap())
}

// A `codeproof:ignore` that covers nothing was silent: whoever had written it
// took the suppression to be in effect. One that is near a finding and does
// not cover it is named, with the reason, also in the test's body or its head
// of several lines and when it is about another rule; one that covers it, that
// covers another finding or that is far away is not.
// @req(CP-75)
#[test]
fn a_suppression_that_is_not_in_effect_is_reported() {
    let skip = "it.skip('a', () => { expect(f(5)).toBe(5); });\n";
    let cases: &[(&str, &str, Idle)] = &[
        (
            "prose",
            "// do not write codeproof:ignore here\n",
            Some((1, "only mentions it")),
        ),
        (
            "behind",
            "f(); // codeproof:ignore[skipped_test]\n",
            Some((1, "behind other code")),
        ),
        (
            "above",
            "// codeproof:ignore[skipped_test]\n\n",
            Some((1, "directly above")),
        ),
        (
            "misspelt",
            "// codeproof:ignore[skiped_test]\n",
            Some((1, "no rule")),
        ),
        ("covers", "// codeproof:ignore[skipped_test]\n", None),
        (
            "covers behind a reason",
            "// flaky, #12 - codeproof:ignore[skipped_test]\n",
            None,
        ),
        (
            "another rule",
            "// codeproof:ignore[hardcoded_secret]\n",
            Some((1, "for another rule")),
        ),
        (
            "another rule, about another line",
            "// codeproof:ignore[hardcoded_secret]\n\n",
            None,
        ),
        (
            "a reason against it",
            "// TODO: remove - codeproof:ignore[skipped_test]\n",
            Some((1, "only mentions it")),
        ),
        ("another word", "// codeproof:ignored\n", None),
        (
            "far away",
            "// codeproof:ignore[skipped_test]\n\n\n\n\n\n",
            None,
        ),
        (
            "no comment",
            "f('do not write codeproof:ignore here');\n",
            None,
        ),
    ];
    for (name, above, expected) in cases {
        let (said, report) = notes("a.test.js", &format!("{above}{skip}"));
        let idle = report["idle_suppressions"].as_array().unwrap();
        match expected {
            Some((line, why)) => {
                assert_eq!(said.len(), 1, "{name}: {said:?}");
                assert!(said[0].contains(why), "{name}: {said:?}");
                assert_eq!(idle.len(), 1, "{name}: {idle:?}");
                assert_eq!(idle[0]["line"], *line, "{name}: {idle:?}");
                assert_eq!(report["findings"].as_array().unwrap().len(), 1, "{name}");
            }
            None => {
                assert!(said.is_empty(), "{name}: {said:?}");
                assert!(idle.is_empty(), "{name}: {idle:?}");
            }
        }
    }
}

// The most likely places of a marker that covers nothing were not looked at:
// the skip call in the body, and the lines of a head that is written over
// several. And one that did suppress a finding was called idle when the next
// test had one that it does not cover.
// @req(CP-75)
#[test]
fn a_suppression_in_the_body_is_named_and_one_in_effect_is_not() {
    const M: &str = "codeproof:ignore[skipped_test]";
    let py = "import pytest\nfrom pay import f\n\n\n";
    let go = "package p\n\nimport \"testing\"\n\nfunc TestA(t *testing.T) {\n";
    let kt = "import org.junit.jupiter.api.*\nclass ATest {\n  @Test\n";
    // The file, its text, how many findings are left and the lines named.
    let cases: &[(&str, String, usize, &[u64])] = &[
        (
            "test_a.py",
            format!("{py}def test_a():\n    pytest.skip('x')  # {M}\n    assert f(5) == 5\n"),
            1,
            &[6],
        ),
        (
            "test_a.py",
            format!("{py}def test_a():\n    # {M}\n    pytest.skip('x')\n    assert f(5) == 5\n"),
            1,
            &[6],
        ),
        (
            "a_test.go",
            format!("{go}\tt.Skip(\"x\") // {M}\n\tif f(5) != 5 {{\n\t\tt.Fatal()\n\t}}\n}}\n"),
            1,
            &[6],
        ),
        (
            "a.test.js",
            format!("it.skip(\n  'a', // {M}\n  () => {{ expect(f(5)).toBe(5); }});\n"),
            1,
            &[2],
        ),
        (
            "test_a.py",
            format!(
                "{py}@pytest.mark.skip\ndef test_a(\n    tmp_path,\n):  # {M}\n    assert f(5) == 5\n"
            ),
            1,
            &[8],
        ),
        (
            "ATest.kt",
            format!(
                "{kt}  @Disabled(\"x\")\n  fun `a b`() {{\n    // {M}\n    Assertions.assertEquals(5, f(5))\n  }}\n}}\n"
            ),
            1,
            &[6],
        ),
        // In effect, with another finding close below.
        (
            "test_a.py",
            format!(
                "{py}@pytest.mark.skip\ndef test_a():  # {M}\n    assert f(5) == 5\n@pytest.mark.skip\ndef test_b():\n    assert f(5) == 5\n"
            ),
            1,
            &[],
        ),
        (
            "a.test.js",
            format!(
                "// {M}\nit.skip('a', () => {{ expect(f(5)).toBe(5); }});\nit.skip('b', () => {{ expect(f(5)).toBe(5); }});\n"
            ),
            1,
            &[],
        ),
        (
            "a.rs",
            format!(
                "#[test]\n#[ignore] // {M}\nfn a() {{ assert_eq!(f(5), 5); }}\n#[test]\n#[ignore]\nfn b() {{ assert_eq!(f(5), 5); }}\n"
            ),
            1,
            &[],
        ),
        // About something else in the body.
        (
            "test_a.py",
            format!(
                "{py}def test_a():\n    pytest.skip('x')\n    f(1)  # codeproof:ignore[weak_oracle]\n    # never write codeproof:ignore\n    assert f(5) == 5\n"
            ),
            1,
            &[],
        ),
    ];
    let mut wrong = Vec::new();
    for (path, source, left, named) in cases {
        let (_, report) = notes(path, source);
        let idle = report["idle_suppressions"].as_array().unwrap();
        let lines: Vec<u64> = idle.iter().filter_map(|i| i["line"].as_u64()).collect();
        let findings = report["findings"].as_array().unwrap().len();
        if lines != *named || findings != *left {
            wrong.push(format!("{source}: {findings} findings, {idle:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn tests(path: &str, language: Language, source: &str) -> Vec<TestCase> {
    analyze_source(path, language, source).unwrap().tests
}

fn unbound(path: &str, language: Language, source: &str) -> Vec<(String, &'static str)> {
    let f = ScannedFile {
        abs_path: path.into(),
        rel_path: path.into(),
        language,
        source: source.into(),
    };
    unbound_tags(&[f], &tests(path, language, source))
        .into_iter()
        .map(|t| (t.id, t.why))
        .collect()
}

// T10: a tag whose list goes on in the next line of the comment lost all its
// requirements without a word, and the tag of a commented-out C# test with an
// expression body went to the next test.
// @req(CP-75)
#[test]
fn a_tag_over_several_lines_binds_or_is_reported() {
    let go = "func TestCharge(t *testing.T) {\n\tif Charge(5) != 5 {\n\t\tt.Fatal(\"x\")\n\t}\n}\n";
    // The comment, the requirements the test is about, those reported.
    let cases: &[(&str, &[&str], &[&str])] = &[
        ("// @req(AA-1, AA-2)\n", &["AA-1", "AA-2"], &[]),
        ("// @req(AA-1,\n//      AA-2)\n", &["AA-1", "AA-2"], &[]),
        (
            "// @req(\n//   AA-1,\n//   AA-2,\n// )\n",
            &["AA-1", "AA-2"],
            &[],
        ),
        (
            "/*\n * @req(AA-1,\n *      AA-2)\n */\n",
            &["AA-1", "AA-2"],
            &[],
        ),
        (
            "// @req(AA-1,\n//      AA-2) and\n// @req(AA-3)\n",
            &["AA-1", "AA-2", "AA-3"],
            &[],
        ),
        // Never closed.
        ("// @req(AA-1,\n// charges the card\n", &[], &["AA-1"]),
        ("// @req(AA-1, AA-2\n", &[], &["AA-1", "AA-2"]),
        // Apart from the test.
        (
            "// @req(AA-1,\n//      AA-2)\n\n// Another remark.\n\n\n",
            &[],
            &["AA-1", "AA-2"],
        ),
        // About tags.
        ("// Every test has a @req(\n// that names it.\n", &[], &[]),
    ];
    let mut wrong = Vec::new();
    for (comment, about, reported) in cases {
        let source = format!("package pay\n\nimport \"testing\"\n\n{comment}{go}");
        let got = &tests("pay_test.go", Language::Go, &source)[0].requirement_ids;
        let lost = unbound("pay_test.go", Language::Go, &source);
        let lost: Vec<&str> = lost.iter().map(|(id, _)| id.as_str()).collect();
        if got != about || lost != *reported {
            wrong.push(format!("{comment}: about {got:?}, reported {lost:?}"));
        }
    }
    let kept = "  [Fact] public void Charge() => Assert.Equal(5, Pay.Charge(5));\n";
    for old in [
        "// [Fact] public void Refund() => Assert.Equal(5, Pay.Refund(5));",
        "// public void Refund() => Assert.Equal(5, Pay.Refund(5));",
        "// public async Task Refund() => await Check(5);",
        "// public void Refund() { Assert.Equal(5, Pay.Refund(5)); }",
    ] {
        let source = format!("public class T {{\n  // @req(AA-1)\n  {old}\n{kept}}}\n");
        let got = &tests("T.cs", Language::CSharp, &source)[0].requirement_ids;
        let lost = unbound("T.cs", Language::CSharp, &source);
        if !got.is_empty() || lost.len() != 1 {
            wrong.push(format!("{old}: about {got:?}, reported {lost:?}"));
        }
    }
    // The control: a remark that is no code.
    let source =
        format!("public class T {{\n  // @req(AA-1)\n  // The amount maps to => five.\n{kept}}}\n");
    let got = &tests("T.cs", Language::CSharp, &source)[0].requirement_ids;
    if got != &["AA-1"] {
        wrong.push(format!("a remark: about {got:?}"));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A file of `n` tests in which `n` also measures what stands around them.
type Shape = (&'static str, Language, fn(usize) -> String);

fn rep(n: usize, f: impl Fn(usize) -> String) -> String {
    (0..n).map(f).collect()
}

fn js_tests(n: usize, between: &str) -> String {
    rep(n, |i| {
        format!("it(\"t{i}\", () => {{ expect(f({i})).toBe({i}); }});{between}")
    })
}

const SHAPES: &[Shape] = &[
    ("ids.test.js", Language::JavaScript, |n| {
        let ids: Vec<String> = (0..n).map(|i| format!("P-{i}")).collect();
        format!("// @req({})\n{}\n", ids.join(","), js_tests(n, " "))
    }),
    ("rows.test.js", Language::JavaScript, |n| {
        let ids = rep(n, |i| format!("// @req(P-{i})\n"));
        format!("{ids}{}\n", js_tests(n, " "))
    }),
    ("suite.test.js", Language::JavaScript, |n| {
        let ids = rep(n, |i| format!("// @req(P-{i})\n"));
        format!("{ids}describe(\"a\", () => {{\n{}}});\n", js_tests(n, "\n"))
    }),
    ("describe.test.js", Language::JavaScript, |n| {
        let name = "A".repeat(n * 60);
        format!("describe(\"{name}\", () => {{\n{}}});\n", js_tests(n, "\n"))
    }),
    ("test_a.py", Language::Python, |n| {
        let name = "A".repeat(n * 60);
        let tests = rep(n, |i| {
            format!("    def test_{i}(self):\n        assert f({i}) == {i}\n")
        });
        format!("class Test{name}:\n{tests}")
    }),
    ("src/lib.rs", Language::Rust, |n| {
        let name = "a".repeat(n * 60);
        let tests = rep(n, |i| {
            format!("#[test]\nfn t{i}() {{ assert_eq!(f({i}), {i}); }}\n")
        });
        format!("#[cfg(test)]\nmod {name} {{\n{tests}}}\n")
    }),
    ("Deep.cs", Language::CSharp, |n| {
        let name: Vec<String> = (0..n).map(|i| format!("N{i}")).collect();
        let tests = rep(n, |i| {
            format!("[Fact] public void T{i}() {{ Assert.Equal({i}, P.F({i})); }}\n")
        });
        format!(
            "namespace {};\npublic class T {{\n{tests}}}\n",
            name.join(".")
        )
    }),
    ("T.kt", Language::Kotlin, |n| {
        let name = "a".repeat(n * 60);
        let tests = rep(n, |i| {
            format!("@Test fun t{i}() {{ assertEquals({i}, f({i})) }}\n")
        });
        format!("package {name}\nclass T {{\n{tests}}}\n")
    }),
    ("a_test.rb", Language::Ruby, |n| {
        let name = "A".repeat(n * 60);
        let tests = rep(n, |i| {
            format!("def test_{i}\n  assert_equal {i}, f({i})\nend\n")
        });
        format!("class {name} < Minitest::Test\n{tests}end\n")
    }),
    ("a_test.go", Language::Go, |n| {
        let runs = rep(n, |i| {
            format!("func TestS{i}(t *testing.T) {{ suite.Run(t, new(S)) }}\n")
        });
        let tests = rep(n, |i| {
            format!("func (s *S) Test{i}() {{ s.Equal({i}, F({i})) }}\n")
        });
        format!(
            "package a\n\nimport (\n\t\"testing\"\n\n\t\"github.com/stretchr/testify/suite\"\n)\n\n\
             type S struct{{ suite.Suite }}\n\n{runs}{tests}"
        )
    }),
];

/// The bytes of all that is kept of each test.
fn kept(tests: &[TestCase]) -> usize {
    tests
        .iter()
        .flat_map(|t| {
            [&t.scope, &t.titles, &t.requirement_ids, &t.reported_as]
                .into_iter()
                .flatten()
        })
        .map(|s| s.len() + std::mem::size_of::<String>())
        .sum()
}

// T2: what each test keeps of the comments and suites around it was bounded
// in depth alone. A long name, or many requirements, around many tests was
// kept once for each of them: 177 KB took 703 MB and 10 s, 551 KB of Ruby
// all there was. No requirement is lost without a word for the bound.
// @req(CP-75)
#[test]
fn what_a_test_keeps_of_its_surroundings_is_bounded() {
    let mut wrong = Vec::new();
    for (path, language, shape) in SHAPES {
        let mut size = |n: usize| {
            let source = shape(n);
            let tests = tests(path, *language, &source);
            assert!(tests.len() >= n, "{path}: {} tests", tests.len());
            let bound: BTreeSet<String> = tests
                .iter()
                .flat_map(|t| t.requirement_ids.iter().cloned())
                .collect();
            let lost: BTreeSet<String> = unbound(path, *language, &source)
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            let named = (0..n).map(|i| format!("P-{i}")).filter(|id| {
                source.contains(&format!("{id},")) || source.contains(&format!("{id})"))
            });
            for id in named {
                if !bound.contains(&id) && !lost.contains(&id) {
                    wrong.push(format!("{path}: {id} of {n} is lost"));
                    break;
                }
            }
            kept(&tests)
        };
        let (small, large) = (size(500), size(2000));
        // Four times the size: 4 when linear, 16 when quadratic. A bound
        // that the smaller file does not reach yet makes it a little more.
        if large > 2000 * 12_000 || (large > 2_000_000 && large > small * 8) {
            wrong.push(format!("{path}: {small} bytes, then {large}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// @req(CP-75)
#[test]
fn few_requirements_above_few_tests_all_bind() {
    // The control for the bound: nothing below it is left out.
    let ids: Vec<String> = (0..150).map(|i| format!("P-{i}")).collect();
    let source = format!(
        "// @req({})\ndescribe(\"{}\", () => {{\n{}}});\n",
        ids.join(","),
        "a long name ".repeat(50),
        js_tests(40, "\n")
    );
    let all = tests("a.test.js", Language::JavaScript, &source);
    assert_eq!(all.len(), 40);
    for t in &all {
        assert_eq!(t.requirement_ids.len(), 150, "{}", t.name);
        assert_eq!(t.scope, ["a long name ".repeat(50)], "{}", t.name);
    }
    assert!(unbound("a.test.js", Language::JavaScript, &source).is_empty());
    let one_line = format!("// @req({})\n{}\n", ids.join(","), js_tests(40, " "));
    for t in tests("a.test.js", Language::JavaScript, &one_line) {
        assert_eq!(t.requirement_ids.len(), 150, "{}", t.name);
    }
}

/// The shapes above, and those of the rules that are new.
const GROWING: &[Shape] = &[
    ("chain_test.rb", Language::Ruby, |n| {
        // The one that skips comes last.
        let chain = rep(n, |i| format!("  def h{i}\n    h{}\n  end\n", i + 1));
        format!(
            "class ATest < Minitest::Test\n  def setup\n    h0\n  end\n{chain}\
             \x20 def h{n}\n    skip\n  end\n  def test_a\n    assert_equal 5, f(5)\n  end\nend\n"
        )
    }),
    ("spec/groups_spec.rb", Language::Ruby, |n| {
        rep(n, |i| {
            format!(
                "describe \"g{i}\" do\n  def h{i}; skip; end\n  before {{ h{i} }}\n\
                 \x20 it \"a\" do\n    expect(f(5)).to eq(5)\n  end\nend\n"
            )
        })
    }),
    ("heads_test.py", Language::Python, |n| {
        rep(n, |i| {
            format!(
                "@pytest.mark.skip(\n    reason=\"x\",\n)  # codeproof:ignore[skipped_test]\n\
                 def test_{i}():\n    assert f({i}) == {i}\n"
            )
        })
    }),
    ("carriers_test.go", Language::Go, |n| {
        let tests = rep(n, |i| {
            format!(
                "type T{i} struct{{ *testing.T }}\n\nfunc (t T{i}) Fatal(a ...any) {{}}\n\n\
                 func Test{i}(t *testing.T) {{\n\tx := T{i}{{t}}\n\tif F({i}) != {i} {{\n\t\tx.Fatal()\n\t}}\n}}\n"
            )
        });
        format!("package a\n\nimport \"testing\"\n\n{tests}")
    }),
    ("test_hooks.py", Language::Python, |n| {
        let classes = rep(n, |i| {
            format!(
                "class B{}(B{i}):\n    def setUp(self):\n        super().setUp()\n        go{i}(self)\n\
                 def go{i}(t):\n    go{}(t)\n",
                i + 1,
                i + 1
            )
        });
        format!(
            "import unittest\nclass B0(unittest.TestCase):\n    pass\n{classes}\
             class TestA(B{n}):\n    def test_a(self):\n        self.assertEqual(f(1), 1)\n"
        )
    }),
    ("tests/handles.rs", Language::Rust, |n| {
        let spawn = rep(n, |i| {
            format!("    hs.push(std::thread::spawn(|| {{ assert_eq!(f({i}), {i}); }}));\n")
        });
        let join = rep(n, |_| {
            "    for h in &mut hs { let _ = h.join(); }\n".to_string()
        });
        format!("#[test]\nfn t() {{\n    let mut hs = vec![];\n{spawn}{join}}}\n")
    }),
    ("tests/props.rs", Language::Rust, |n| {
        let checks = rep(n, |i| {
            format!("        if y > {i} {{ prop_assert_eq!(f(y), y); }}\n")
        });
        format!("proptest! {{\n    #[test]\n    fn p(y in 0..9i32) {{\n{checks}    }}\n}}\n")
    }),
    ("consts_test.go", Language::Go, |n| {
        let consts = rep(n, |i| format!("const c{i} = false\n"));
        let tests = rep(n, |i| {
            format!("func Test{i}(t *testing.T) {{ if c{i} && F({i}) != {i} {{ t.Fatal() }} }}\n")
        });
        format!("package a\n\nimport \"testing\"\n\n{consts}{tests}")
    }),
    ("mocks_test.go", Language::Go, |n| {
        let tests = rep(n, |i| {
            format!(
                "func Test{i}(t *testing.T) {{\n\tm := NewStore(t)\n\tm.On(\"Save\", {i}).Return(nil)\n\tRun(m)\n\tm.AssertExpectations(t)\n}}\n"
            )
        });
        format!("package a\n\nimport \"testing\"\n\n{tests}")
    }),
    ("spec/lets_spec.rb", Language::Ruby, |n| {
        let lets = rep(n, |i| format!("  let(:c{i}) {{ [] }}\n"));
        let tests = rep(n, |i| {
            format!("  it \"t{i}\" do\n    c{i}.each {{ |x| expect(f(x)).to eq(x) }}\n  end\n")
        });
        format!("RSpec.describe \"a\" do\n{lets}{tests}end\n")
    }),
    ("markers.rs", Language::Rust, |n| {
        rep(n, |i| {
            format!("// codeproof:ignore[placeholder_impl]\npub fn f{i}() {{ todo!() }}\n")
        })
    }),
    ("open_tags_test.go", Language::Go, |n| {
        let ids = rep(n, |i| format!("// @req(P-{i},\n//   P-{i}0,\n"));
        format!(
            "package a\n\nimport \"testing\"\n\n{ids}func TestA(t *testing.T) {{ t.Fatal() }}\n"
        )
    }),
];

// @req(CP-75)
#[test]
fn the_new_rules_are_linear_in_the_size_of_a_file() {
    let mut slow = Vec::new();
    for (path, language, shape) in SHAPES.iter().chain(GROWING) {
        let took = |n: usize| {
            let source = shape(n);
            let start = Instant::now();
            analyze_source(path, *language, &source).unwrap();
            start.elapsed()
        };
        let small = took(500);
        let large = took(2000);
        // Four times the size: 4 when linear, 16 when quadratic. A shared
        // machine may stall either: what is over is measured again.
        let over = |s: Duration, l: Duration| {
            l > Duration::from_millis(1500) && l.as_secs_f64() > s.as_secs_f64() * 9.0
        };
        if over(small, large) {
            let (small, large) = (took(500), took(2000));
            if over(small, large) {
                slow.push(format!("{path}: {small:?}, then {large:?}"));
            }
        }
    }
    assert!(slow.is_empty(), "{}", slow.join("\n"));
}

type Files<'a> = &'a dyn Fn(usize) -> Vec<ScannedFile>;

fn file(rel_path: String, source: String) -> ScannedFile {
    ScannedFile {
        abs_path: Path::new("/repo").join(&rel_path),
        rel_path,
        language: Language::Python,
        source,
    }
}

// What a `conftest.py` has was handed whole to each test file below it, and
// what skips was found by reading all of it again until nothing changed.
// @req(CP-75)
#[test]
fn what_the_files_of_a_repository_share_is_read_once() {
    let fixtures = |n: usize| -> Vec<ScannedFile> {
        let all = rep(n, |i| {
            format!("@pytest.fixture\ndef f{i}():\n    pytest.skip()\n\n")
        });
        let conftest = file(
            "tests/conftest.py".into(),
            format!("import pytest\n\n{all}"),
        );
        let tests = (0..n).map(|i| {
            let source = format!("def test_{i}(f{i}):\n    assert g({i}) == {i}\n");
            file(format!("tests/d{}/test_{i}.py", i % 50), source)
        });
        std::iter::once(conftest).chain(tests).collect()
    };
    let classes = |n: usize| -> Vec<ScannedFile> {
        let head = "import unittest\n\nclass C0(unittest.TestCase):\n    def setUp(self):\n        self.need()\n";
        let base = file(
            "tests/base.py".into(),
            format!("{head}    def need(self):\n        self.skipTest(\"x\")\n"),
        );
        let tests = (0..n).map(|i| {
            let source = format!(
                "from base import C0\n\nclass Test{i}(C0):\n    def test_a(self):\n        self.assertEqual(g({i}), {i})\n"
            );
            file(format!("tests/test_{i}.py"), source)
        });
        std::iter::once(base).chain(tests).collect()
    };
    let shapes: [(&str, Files); 2] = [("fixtures", &fixtures), ("classes", &classes)];
    for (name, shape) in shapes {
        let took = |n: usize| {
            let files = shape(n);
            let start = Instant::now();
            let index = codeproof::analyzer::PackageIndex::build(&files, 1);
            let seen = files.iter().filter_map(|f| index.for_file(f)).count();
            assert_eq!(seen, files.len(), "{name}");
            start.elapsed()
        };
        let over = |s: Duration, l: Duration| {
            l > Duration::from_millis(1500) && l.as_secs_f64() > s.as_secs_f64() * 9.0
        };
        let (small, large) = (took(300), took(1200));
        if over(small, large) {
            let (small, large) = (took(300), took(1200));
            assert!(!over(small, large), "{name}: {small:?}, then {large:?}");
        }
    }
}

// A requirement, a class name or a marker of great length is read once.
// @req(CP-75)
#[test]
fn a_finding_does_not_repeat_a_name_of_great_length() {
    let name = "a".repeat(300_000);
    let source =
        format!("package a\n\nimport \"testing\"\n\nfunc Test{name}(t *testing.T) {{ F() }}\n");
    let all = analyze_source("a_test.go", Language::Go, &source).unwrap();
    assert!(!all.findings.is_empty());
    for f in &all.findings {
        assert!(f.symbol.len() < 1_000, "symbol: {} bytes", f.symbol.len());
        assert!(
            f.message.len() < 3_000,
            "message: {} bytes",
            f.message.len()
        );
    }
}
