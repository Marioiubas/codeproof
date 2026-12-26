//! 1.0.0-rc.10: what a test puts in the place of its subject, also as an
//! object of the project, and what the static part of the 1.0.0-rc.9 audit
//! found besides (CP-76).
//!
//! The cases are in `fixtures/static/rc10_cases.json`, by subject: small
//! repositories with one test to a file, each with the findings expected in
//! it, as `kind:symbol`. A file that is not named there stays silent. The
//! valid tests come first: they are what the audit and the review of its fixes
//! (`r_…`, `q_…`) held against the rule. `noted` has the files of which the
//! report says that it cannot be told: the valid tests there only call the
//! constructor of the class, or read a property.

use serde_json::Value;
use std::fmt::Write as _;
use std::process::Command;
use std::time::{Duration, Instant};

const HIDDEN: &str = "critical_behavior_hidden_behind_mocks";

struct Repo(tempfile::TempDir);

impl Repo {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn write(&self, path: &str, text: &str) {
        let p = self.0.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn scan(&self) -> Value {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["scan", ".", "--format", "json", "--no-cache"])
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        let err = String::from_utf8_lossy(&o.stderr);
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}\n{err}"))
    }

    /// The limitations of a requirement for each of `tests`, as in
    /// `codeproof.toml`.
    fn limitations(&self, tests: &[&str]) -> Vec<Vec<String>> {
        let mut config = String::from("[project]\nname = \"t\"\n");
        for (i, of) in tests.iter().enumerate() {
            let _ = writeln!(
                config,
                "[[requirements]]\nid = \"N-{i}\"\ntitle = \"t\"\ntests = [{of}]"
            );
        }
        self.write("codeproof.toml", &config);
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["verify", ".", "--skip-tests", "--no-artifact"])
            .args(["--format", "json"])
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&o.stdout).unwrap();
        let all = report["requirements"].as_array().unwrap().iter();
        let all = all.map(|r| r["limitations"].as_array().unwrap().iter());
        all.map(|l| l.map(|l| l.as_str().unwrap().to_string()).collect())
            .collect()
    }
}

const NOTE: &str = " asserts only what its own stand-in gives back; whether the project's code worked on that cannot be told";

/// The findings of a report, as `file kind:symbol`.
fn found(report: &Value) -> Vec<String> {
    let mut all: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let text = |key: &str| f[key].as_str().unwrap_or("");
            format!("{} {}:{}", text("file"), text("kind"), text("symbol"))
        })
        .collect();
    all.sort();
    all
}

/// Scans the repositories of a subject and reports all that differ; gives
/// back how many of their tests hide their subject behind a mock, and of how
/// many.
fn cases(subject: &str) -> (usize, u64) {
    let text = include_str!("../fixtures/static/rc10_cases.json");
    let all: Value = serde_json::from_str(text).unwrap();
    let (mut wrong, mut hidden, mut tests) = (Vec::new(), 0, 0);
    for (name, case) in all[subject].as_object().unwrap() {
        let repo = Repo::new();
        for (path, text) in case["files"].as_object().unwrap() {
            repo.write(path, text.as_str().unwrap());
        }
        let report = repo.scan();
        let mut expected: Vec<String> = Vec::new();
        for (file, all) in case["findings"].as_object().unwrap() {
            let all = all.as_array().unwrap().iter();
            expected.extend(all.map(|f| format!("{file} {}", f.as_str().unwrap())));
        }
        expected.sort_unstable();
        let got = found(&report);
        for f in got.iter().filter(|f| !expected.contains(f)) {
            wrong.push(format!("{name}: not expected: {f}"));
        }
        for f in expected.iter().filter(|f| !got.contains(f)) {
            wrong.push(format!("{name}: missing: {f}"));
        }
        if report["test_cases_found"] != case["tests"] {
            wrong.push(format!("{name}: {} tests", report["test_cases_found"]));
        }
        if let Some(noted) = case.get("noted") {
            let noted: Vec<&str> = noted
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n.as_str().unwrap())
                .collect();
            let files: Vec<&String> = case["files"].as_object().unwrap().keys().collect();
            let quoted: Vec<String> = files.iter().map(|f| format!("\"{f}\"")).collect();
            let quoted: Vec<&str> = quoted.iter().map(String::as_str).collect();
            for (file, all) in files.iter().zip(repo.limitations(&quoted)) {
                let is_noted = all.iter().any(|l| l.contains(NOTE));
                if is_noted != noted.contains(&file.as_str()) {
                    wrong.push(format!("{name}: {file}: noted: {is_noted}"));
                }
                // Of those of the review nothing is left without a word.
                let is_test = file.contains("tests/test_") || file.contains(".test.");
                let silent = !is_noted && !got.iter().any(|f| f.starts_with(file.as_str()));
                if subject.ends_with("_wrong") && name.starts_with("q_") && is_test && silent {
                    wrong.push(format!("{name}: {file}: neither flagged nor noted"));
                }
            }
        }
        hidden += got.iter().filter(|f| f.contains(HIDDEN)).count();
        tests += case["tests"].as_u64().unwrap();
    }
    assert!(wrong.is_empty(), "{subject}:\n{}", wrong.join("\n"));
    (hidden, tests)
}

// A test that is given its own object back and asks the code of its class
// (`order.gross`, `order.tax()`), or how the code called a mock, is a valid
// one, however much of it the test made itself: 1.0.0-rc.8 refused some, and
// so did the first fix of what follows: a property that calls the mock, an
// extension function on it, an object that was changed before it was given.
// @req(CP-76)
#[test]
fn a_test_that_reaches_the_code_is_valid() {
    let (hidden, tests) = cases("python_valid");
    assert!(hidden == 0 && tests >= 450, "{hidden} of {tests}");
    let (_, tests) = cases("js_valid");
    assert!(tests >= 285, "{tests}");
}

// `patch.object(service, "get_order", return_value=Order(1, 100))` and an
// assertion of `get_order(1).total` passed since 1.0.0-rc.9, as an object of
// the project was taken for the code whatever its class does; and so did one
// that is compared, a count of the calls that the test made itself, and a test
// that calls nothing but its own mock. The first fix let such tests pass where
// the class is an expression (`module.exports = class …`), and without a word
// where a list of its objects was gone through (`rows.map((o) => o.n)`).
// @req(CP-76)
#[test]
fn an_object_that_the_test_gives_itself_is_no_evidence() {
    let (hidden, _) = cases("python_wrong");
    assert!(hidden >= 72, "{hidden}");
    let (hidden, _) = cases("js_wrong");
    assert!(hidden >= 70, "{hidden}");
}

// Between a test that is certain to say nothing of the code and one that calls
// it nothing was said: 32 of 52 usual forms of the first kind passed without a
// word. The note is one line for a requirement, names three tests at most, and
// is for no test that calls anything of the project but a constructor.
// @req(CP-76)
#[test]
fn a_test_that_may_say_nothing_is_noted_with_its_requirement() {
    let repo = Repo::new();
    repo.write(
        "shop/service.py",
        "class Order:\n    def __init__(self, id, net):\n        self.id = int(id)\n        self.net = net\n\n    def tax(self):\n        return self.net // 5\n\n\ndef get(i):\n    raise RuntimeError('db')\n\n\ndef price(i):\n    return get(i).net * 2\n",
    );
    let test = |name: &str, does: &str| {
        format!(
            "\n\ndef test_{name}():\n    with patch(\"shop.service.get\", return_value=service.Order(1, 5)):\n        {does}\n"
        )
    };
    let gives = "assert service.get(1).id == 1";
    let mut text = String::from("from unittest.mock import patch\nfrom shop import service\n");
    for name in ["a", "b", "c", "d", "e"] {
        text += &test(name, gives);
    }
    text += &test("function", "assert service.price(1) == 10");
    text += &test("beside", &format!("{gives}; service.price(1)"));
    text += &test("method", "assert service.get(1).tax() == 1");
    text += &test(
        "other",
        "o = service.get(1); assert service.Order(2, 3).id == 2",
    );
    text += "\n\ndef test_real():\n    assert service.Order(\"1\", 5).id == 1\n";
    repo.write("tests/test_shop.py", &text);
    let asked = [
        "\"test_a\"",
        "\"test_a\", \"test_b\", \"test_c\"",
        "\"tests/test_shop.py\"",
        "\"test_function\", \"test_beside\", \"test_method\", \"test_other\", \"test_real\"",
    ];
    // Read anew, and from the cache.
    for _ in 0..2 {
        let all = repo.limitations(&asked);
        let notes: Vec<Vec<&str>> = all
            .iter()
            .map(|l| l.iter().filter_map(|l| l.strip_suffix(NOTE)).collect())
            .collect();
        assert_eq!(
            notes,
            [
                vec!["test_a"],
                vec!["Each of test_a, test_b, test_c"],
                vec!["Each of test_a, test_b, test_c, 2 more"],
                vec![],
            ]
        );
    }
    assert!(found(&repo.scan()).is_empty());
}

// `expect<number>(x).toBe(4)` was no assertion, and
// `vi.importActual<typeof import("./a")>("./a")` no import of the original.
// @req(CP-76)
#[test]
fn type_arguments_change_nothing() {
    cases("type_arguments");
}

// `test("t", async ({ is }) => is(…))`: tap, tape and ava hand their
// assertions over one by one as well.
// @req(CP-76)
#[test]
fn an_assertion_taken_out_of_its_argument_counts() {
    let (hidden, tests) = cases("destructured_checks");
    assert!(hidden == 0 && tests >= 6, "{hidden} of {tests}");
}

// MockK's `spyk`, `mockkObject`, `mockkStatic` and `mockkConstructor` were
// read as the code even for the very call that the test had answered, and
// `verify` of a call that the test made itself as evidence.
// @req(CP-76)
#[test]
fn a_call_that_the_test_has_answered_is_its_own_in_kotlin() {
    let (hidden, tests) = cases("kotlin");
    assert!(hidden >= 13 && tests >= 120, "{hidden} of {tests}");
}

// A private constructor without a body, and what is declared for the type
// checker alone, are no placeholders; Turbine's `awaitItem()` fails a test.
// @req(CP-76)
#[test]
fn what_is_whole_as_it_is_written_is_not_flagged() {
    cases("written_as_meant");
}

// The place of a word in the lowered sentence was used in the sentence itself:
// a docstring with letters that change their length stopped the scan with a
// panic, or was not read.
// @req(CP-76)
#[test]
fn a_docstring_is_read_whatever_its_letters() {
    for (doc, says) in [
        ("Refund the order and return the receipt", true),
        ("STRA\u{1e9e}E \u{2014}and return the receipt \u{130}", true),
        (
            "GR\u{d6}\u{1e9e}E:\u{a0}return the size in \u{130}zmir",
            true,
        ),
        (
            "Heat to 5 \u{212a},\u{a0}return the time \u{130}\u{130}",
            true,
        ),
        (
            "\u{130}\u{15e}LEM \u{130}PTAL: \u{a0}return the receipt",
            true,
        ),
        // The verb is none of its own there.
        ("STRA\u{1e9e}E \u{2014}return the receipt \u{130}", false),
        ("STRA\u{1e9e}E return the receipt \u{130}", false),
    ] {
        let repo = Repo::new();
        repo.write("shop/a.py", &format!("def f(x):\n    \"\"\"{doc}\"\"\"\n"));
        repo.write(
            "shop/b.py",
            &format!("def g(x):\n    \"\"\"{doc}\"\"\"\n    return x\n"),
        );
        let report = repo.scan();
        let expected: &[&str] = match says {
            true => &["shop/a.py placeholder_impl:f"],
            false => &[],
        };
        assert_eq!(found(&report), expected, "{doc}");
        assert_eq!(report["files_scanned"], 2, "{doc}");
    }
}

/// Scans what `make` writes for `n` and for `4n`, and checks that the larger
/// scan takes less than twelve times as long: a linear one takes about four
/// times, a quadratic one sixteen. Each counts by its best run of two, or of
/// up to four while that is over the limit: other work on the machine slows
/// some runs, and what is quadratic all of them.
fn scales(what: &str, n: usize, make: impl Fn(&Repo, usize)) {
    static TIMING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _alone = TIMING.lock().unwrap_or_else(|e| e.into_inner());
    let repos = [n, 4 * n].map(|size| {
        let repo = Repo::new();
        make(&repo, size);
        (repo, size)
    });
    let mut best = [Duration::MAX; 2];
    let within = |best: &[Duration; 2]| best[1] < best[0].max(Duration::from_millis(100)) * 12;
    for round in 0..4 {
        for (best, (repo, size)) in best.iter_mut().zip(&repos) {
            let t = Instant::now();
            let report = repo.scan();
            *best = t.elapsed().min(*best);
            assert_eq!(report["test_cases_found"], *size, "{what}");
        }
        if round > 0 && within(&best) {
            break;
        }
    }
    let [small, large] = best;
    eprintln!("{what}: n={n} {small:?}, 4n={} {large:?}", 4 * n);
    assert!(
        within(&best),
        "{what}: {small:?} at n={n} but {large:?} at 4n: super-linear growth"
    );
}

// Each test in a group of its own was set up from the whole file: 8,000
// contexts of Kotest took 13 s, and 4,000 of RSpec longer.
// @req(CP-76)
#[test]
fn many_groups_of_one_test_are_linear() {
    scales("kotest, contexts", 1000, |repo, n| {
        let mut text = String::from(
            "package shop\nimport io.kotest.core.spec.style.FunSpec\nimport io.kotest.matchers.shouldBe\nclass T : FunSpec({\n",
        );
        for i in 0..n {
            let _ = writeln!(
                text,
                "    context(\"c{i}\") {{\n        test(\"t{i}\") {{ price({i}) shouldBe {i} }}\n    }}"
            );
        }
        text.push_str("})\n");
        repo.write("src/test/kotlin/T.kt", &text);
    });
    scales("rspec, contexts", 500, |repo, n| {
        let mut text = String::from("require 'shop'\nRSpec.describe Shop do\n");
        for i in 0..n {
            let _ = writeln!(
                text,
                "  context 'c{i}' do\n    it 't{i}' do\n      expect(Shop.price({i})).to eq({i})\n    end\n  end"
            );
        }
        text.push_str("end\n");
        repo.write("spec/shop_spec.rb", &text);
    });
    scales("nunit, nested classes", 1000, |repo, n| {
        let mut text = String::from("using NUnit.Framework;\npublic class ShopTests {\n");
        for i in 0..n {
            let _ = writeln!(
                text,
                "  public class C{i} {{\n    [Test] public void T{i}() {{ Assert.AreEqual({i}, new Shop().Price({i})); }}\n  }}"
            );
        }
        text.push_str("}\n");
        repo.write("tests/ShopTests.cs", &text);
    });
}

// `a1 = [a0, a0]`, `a2 = [a1, a1]`: each asked again of all that is in it, so
// that 31 such lines took 32 s, and 60 would have taken years. So deep a list
// is not judged; one that is not is.
// @req(CP-76)
#[test]
fn a_list_that_holds_another_twice_is_asked_once() {
    for (n, is_found) in [(3, true), (60, false)] {
        let repo = Repo::new();
        repo.write("shop/service.py", "def get():\n    return 1\n");
        let mut text = String::from(
            "from unittest.mock import patch\nfrom shop import service\n\n\ndef test_all():\n    a0 = [1]\n",
        );
        for i in 1..n {
            let _ = writeln!(text, "    a{i} = [a{0}, a{0}]", i - 1);
        }
        let last = n - 1;
        let _ = writeln!(
            text,
            "    with patch(\"shop.service.get\", return_value=a{last}) as m:\n        assert service.get() == a{last}\n        m.assert_called_once_with()"
        );
        repo.write("tests/test_service.py", &text);
        assert_eq!(!found(&repo.scan()).is_empty(), is_found, "{n}");
    }
}

// What is asked of the classes of a project, of the objects a stand-in gives
// and of the answers in a test, is asked once, or looked up.
// @req(CP-76)
#[test]
fn objects_and_answers_are_linear() {
    scales("python, objects", 300, |repo, n| {
        let mut code = String::from("from dataclasses import dataclass\n");
        let mut text = String::from(
            "from unittest.mock import patch\nfrom shop import service\nfrom shop.service import *\n\n\ndef test_all():\n",
        );
        for i in 0..n {
            let _ = writeln!(
                code,
                "\n\n@dataclass\nclass O{i}:\n    a{i}: int = 0\n\n\ndef get{i}():\n    return O{i}(1)"
            );
            let _ = writeln!(
                text,
                "    p{i} = patch.object(service, \"get{i}\", return_value=O{i}({i}))\n    p{i}.start()\n    o{i} = service.get{i}()\n    assert o{i}.a{i} == {i}"
            );
        }
        for i in 1..n {
            let _ = writeln!(
                text,
                "\n\n@patch(\"shop.service.get{i}\", return_value=O{i}({i}))\ndef test_{i}(m):\n    assert service.get{i}() == O{i}({i})\n    assert m.call_count == 1"
            );
        }
        repo.write("shop/service.py", &code);
        repo.write("tests/test_service.py", &text);
    });
    scales("js, objects", 300, |repo, n| {
        let mut code = String::new();
        let mut text = String::from(
            "import { mock, test } from 'node:test';\nimport assert from 'node:assert/strict';\nimport * as s from '../src/s.js';\ntest('all', () => {\n",
        );
        for i in 0..n {
            let _ = writeln!(
                code,
                "export class O{i} {{ constructor(a) {{ this.a = a; }} }}\nexport function get{i}() {{ return new O{i}(1); }}"
            );
            let _ = writeln!(
                text,
                "  const m{i} = mock.method(s, 'get{i}', () => new s.O{i}({i}));\n  const o{i} = s.get{i}();\n  assert.equal(o{i}.a, {i});\n  assert.equal(m{i}.mock.callCount(), 1);"
            );
        }
        text.push_str("});\n");
        for i in 1..n {
            let _ = writeln!(
                text,
                "test('t{i}', () => {{ mock.method(s, 'get{i}', () => new s.O{i}({i})); assert.equal(s.get{i}().a, {i}); }});"
            );
        }
        repo.write("src/s.js", &code);
        repo.write("test/s.test.js", &text);
    });
    scales("python, not certain", 300, |repo, n| {
        repo.write(
            "shop/service.py",
            "class Order:\n    def __init__(self, id):\n        self.id = int(id)\n\n\ndef get(i):\n    raise RuntimeError('db')\n",
        );
        let mut text = String::from(
            "from unittest.mock import patch\nfrom shop import service\n\n\n@patch(\"shop.service.get\", return_value=service.Order(1))\ndef test_all(m):\n",
        );
        for i in 0..n {
            let _ = writeln!(
                text,
                "    o{i} = service.get({i})\n    a{i} = b{i} = o{i}\n    assert a{i}.id == 1"
            );
        }
        for i in 1..n {
            let _ = writeln!(
                text,
                "\n\n@patch(\"shop.service.get\", return_value=service.Order({i}))\ndef test_{i}(m):\n    assert service.get({i}).id == {i}"
            );
        }
        repo.write("tests/test_service.py", &text);
    });
    scales("kotlin, answers", 300, |repo, n| {
        let mut text = String::from(
            "package shop\nimport io.mockk.*\nimport org.junit.jupiter.api.Test\nimport org.junit.jupiter.api.Assertions.*\nclass T {\n  @Test fun all() {\n    val repo = spyk(Repo())\n",
        );
        for i in 0..n {
            let _ = writeln!(
                text,
                "    every {{ repo.find({i}) }} returns {i}\n    val v{i} = repo.find({i})\n    assertEquals({i}, v{i})\n    verify {{ repo.find({i}) }}"
            );
        }
        text.push_str("  }\n");
        for i in 1..n {
            let _ = writeln!(
                text,
                "  @Test fun t{i}() {{\n    mockkObject(Shop)\n    every {{ Shop.find({i}) }} returns {i}\n    assertEquals({i}, Shop.find({i}))\n  }}"
            );
        }
        text.push_str("}\n");
        repo.write("src/test/kotlin/T.kt", &text);
    });
}
