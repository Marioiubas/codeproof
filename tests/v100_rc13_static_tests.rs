//! 1.0.0-rc.13: what the static part of the 1.0.0-rc.12 audit found (CP-80).
//!
//! Each test holds a table: the text of a test, and what the report says of
//! it. The valid ones are in the same table, for each rule those that it comes
//! closest to. What the runners do was measured for Python with pytest 9 and
//! for Ruby with Minitest: with a wrong result each case that is reported
//! passes or is not run, and each that is not fails. The cases of Java, Kotlin,
//! C# and JavaScript are judged by what the languages say.

use Want::{Doubted, Gone, Is, Quiet, Stored, Unread};
use serde_json::Value;
use std::fmt::Write as _;
use std::process::Command;
use std::time::{Duration, Instant};

/// What the report says of a test.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    /// Neither a finding nor a note.
    Quiet,
    /// It never runs: something replaces it, or it is never defined.
    Gone,
    /// No finding; its requirement says that something may replace it.
    Doubted,
    /// No finding; its requirement says that a failure goes to a function that
    /// was not read.
    Unread,
    /// No finding; its requirement says that the test only stores its failure.
    Stored,
    /// This finding, and none of another kind but [`BESIDES`].
    Is(&'static str),
}

/// What is found of a test besides, where nothing of it counts.
const BESIDES: &[&str] = &[
    "assertionless_test",
    "disconnected_assertion",
    "ignored_production_return",
];
const EMPTY: Want = Is("assertionless_test");

type Files<'a> = &'a [(&'a str, &'a str)];
type Case<'a> = (&'a str, Want, &'a str);

const PYTHON: Files<'_> = &[
    ("shop/__init__.py", ""),
    ("shop/calc.py", "def refund(a, b):\n    return a - b\n"),
];
const RUBY: Files<'_> = &[("lib/refund.rb", "def refund(a, b)\n  a - b\nend\n")];

const NODE: Files<'_> = &[("src/price.js", "exports.price = async (n) => n * 2;\n")];
const NODE_HEAD: &str = r"const test = require('node:test');
const assert = require('node:assert');
const { price } = require('../src/price');
";
const JAVA: Files<'_> = &[(
    "src/main/java/shop/PriceService.java",
    "package shop;\npublic class PriceService {\n  public int price(int n) { return n * 2; }\n}\n",
)];
const JAVA_HEAD: &str = r"package shop;
import static org.junit.jupiter.api.Assertions.*;
import java.util.*;
import java.util.concurrent.*;
import org.junit.jupiter.api.*;

class CASETest {
  static final Logger log = LoggerFactory.getLogger(CASETest.class);
  @Test void x() throws Throwable {
    ";

struct Repo(tempfile::TempDir);

impl Repo {
    fn new(files: Files<'_>) -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        for (path, text) in files {
            repo.write(path, text);
        }
        repo
    }

    fn write(&self, path: &str, text: &str) {
        let p = self.0.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn run(&self, args: &[&str]) -> Value {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(args)
            .args(["--format", "json"])
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let (out, err) = (
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr),
        );
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}\n{err}"))
    }

    /// The report on a requirement for each file of `paths`.
    fn verify(&self, paths: &[String]) -> Value {
        let mut config = String::from("[project]\nname = \"t\"\n");
        if self.0.path().join("pom.xml").exists() {
            config.push_str("test_command = \"mvn -q test\"\n");
        }
        for path in paths {
            let _ = writeln!(
                config,
                "[[requirements]]\nid = \"{path}\"\ntitle = \"t\"\ntests = [\"{path}\"]"
            );
        }
        self.write("codeproof.toml", &config);
        self.run(&["verify", ".", "--skip-tests", "--no-artifact", "--no-cache"])
    }
}

/// The findings of a report, by their file.
fn found<'r>(report: &'r Value, file: &str) -> Vec<&'r str> {
    let all = report["findings"].as_array().unwrap().iter();
    let mut all: Vec<&str> = all
        .filter(|f| f["file"] == file)
        .map(|f| f["kind"].as_str().unwrap())
        .collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// Puts each case in a file of its own beside `files`, `CASE` in it being its
/// name, and holds the report to what the table says of it. `path` has the
/// name of the case for `{}`.
fn judge(files: Files<'_>, path: &str, head: &str, cases: &[Case<'_>]) {
    let repo = Repo::new(files);
    let at = |name: &str| path.replace("{}", name);
    for (name, _, text) in cases {
        repo.write(&at(name), &format!("{head}{text}").replace("CASE", name));
    }
    let paths: Vec<String> = cases.iter().map(|(name, ..)| at(name)).collect();
    let report = repo.verify(&paths);
    let mut wrong = Vec::new();
    for (name, want, _) in cases {
        let path = at(name);
        let mut all = report["requirements"].as_array().unwrap().iter();
        let of = all.find(|r| r["id"] == path.as_str()).unwrap();
        let said = of["limitations"].as_array().unwrap().iter();
        let says = |what: &str| said.clone().any(|l| l.as_str().unwrap().contains(what));
        let notes: Vec<Want> = [
            ("may give its name another meaning", Doubted),
            ("hands a failure to a function that was not read", Unread),
            ("only stores that it failed", Stored),
        ]
        .into_iter()
        .filter_map(|(text, want)| says(text).then_some(want))
        .collect();
        let got = found(&report, &path);
        let findings = report["findings"].as_array().unwrap().iter();
        let gone = findings.clone().any(|f| {
            f["file"] == path.as_str() && f["message"].as_str().unwrap().contains("never runs")
        });
        let only = |kind: &str| {
            got.contains(&kind) && got.iter().all(|k| *k == kind || BESIDES.contains(k))
        };
        let is = match want {
            Quiet => got.is_empty() && notes.is_empty(),
            Gone => gone && only("skipped_test") && notes.is_empty(),
            Is(kind) => only(kind),
            Stored if got.contains(&"assertionless_test") => false,
            noted => got.iter().all(|k| BESIDES.contains(k)) && notes == [*noted],
        };
        if !is || of["matched_tests"].as_array().unwrap().is_empty() {
            wrong.push(format!("{name}: {want:?}, but {got:?}, notes: {notes:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// A Python test whose name was bound again further down kept its credit unless
// that was by `def` or `class`: `test_refund = quick`, `del test_refund` and
// `TestR.test_a = …` went by. What is made of the old test, what only one of two
// branches defines and what is bound in another scope are the controls; what
// cannot be told is a limitation.
// @req(CP-80)
#[test]
fn a_python_test_that_anything_replaces_is_gone() {
    let head = "import pytest\nfrom unittest import mock\nfrom shop.calc import refund\n
def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

class TestR:
    def test_a(self):
        assert refund(5, 3) == 2

";
    judge(
        PYTHON,
        "tests/test_{}.py",
        head,
        &[
            ("assigned", Gone, "test_refund = quick"),
            ("lambda_", Gone, "test_refund = lambda: None"),
            ("annotated", Gone, "test_refund: object = quick"),
            ("annotation_only", Quiet, "test_refund: object"),
            ("tuple_", Gone, "test_refund, other = quick, 1"),
            ("starred", Gone, "[other, *test_refund] = [1, quick]"),
            ("chained", Gone, "test_other = test_refund = quick"),
            ("import_as", Gone, "from os import getcwd as test_refund"),
            ("import_", Gone, "import json as test_refund"),
            ("del_", Gone, "del test_refund"),
            ("del_two", Gone, "x = 1\ndel x, test_refund"),
            ("if_true", Gone, "if True:\n    test_refund = quick"),
            ("second_def", Gone, "def test_refund():\n    pass"),
            (
                "second_def_if",
                Gone,
                "if 1:\n    def test_refund():\n        pass",
            ),
            ("class_name", Gone, "class test_refund:\n    pass"),
            ("second_class", Gone, "class TestR:\n    pass"),
            ("class_attr_out", Gone, "TestR.test_a = lambda self: None"),
            ("class_del_out", Gone, "del TestR.test_a"),
            ("class_gone", Gone, "TestR = None"),
            (
                "class_attr",
                Gone,
                "class TestS:\n    def test_a(self):\n        assert refund(5, 3) == 2\n    test_a = None",
            ),
            ("walrus", Doubted, "(test_refund := quick)"),
            ("for_", Doubted, "for test_refund in (quick,):\n    pass"),
            ("for_none", Doubted, "for test_refund in []:\n    pass"),
            (
                "with_as",
                Doubted,
                "with mock.MagicMock() as test_refund:\n    pass",
            ),
            (
                "except_as",
                Doubted,
                "try:\n    raise ValueError\nexcept ValueError as test_refund:\n    pass",
            ),
            (
                "try_body",
                Doubted,
                "try:\n    test_refund = quick\nfinally:\n    pass",
            ),
            (
                "try_import_later",
                Doubted,
                "try:\n    from nope import test_refund\nexcept ImportError:\n    pass",
            ),
            (
                "finally_",
                Doubted,
                "try:\n    pass\nfinally:\n    test_refund = quick",
            ),
            (
                "with_body",
                Doubted,
                "with mock.MagicMock():\n    test_refund = quick",
            ),
            (
                "match_",
                Doubted,
                "match quick:\n    case test_refund:\n        pass",
            ),
            (
                "match_as",
                Doubted,
                "match quick:\n    case object() as test_refund:\n        pass",
            ),
            (
                "match_star",
                Doubted,
                "match [1, 2]:\n    case [a, *test_refund]:\n        pass",
            ),
            (
                "if_env",
                Doubted,
                "import os\nif os.environ.get(\"X\") is None:\n    test_refund = quick",
            ),
            (
                "main_and",
                Doubted,
                "if __name__ != \"x\" and __name__ == \"__main__\" or quick:\n    test_refund = quick",
            ),
            (
                "name_is_other",
                Doubted,
                "if __name__ == \"tests.test_name\":\n    test_refund = quick",
            ),
            (
                "for_body",
                Doubted,
                "for _ in (1,):\n    test_refund = quick",
            ),
            (
                "kept",
                Doubted,
                "test_basic = test_refund\ntest_refund = quick",
            ),
            (
                "touched",
                Doubted,
                "print(test_refund)\ntest_refund = quick",
            ),
            (
                "default_of",
                Doubted,
                "keep = lambda f=test_refund: f()\ntest_refund = quick",
            ),
            (
                "made_strangely",
                Doubted,
                "test_refund = quick or test_refund",
            ),
            ("globals_", Doubted, "globals()['test_refund'] = quick"),
            (
                "globals_kept",
                Doubted,
                "g = globals()\ng['test_refund'] = quick",
            ),
            (
                "globals_update",
                Doubted,
                "globals().update(test_refund=quick)",
            ),
            ("globals_pop", Doubted, "globals().pop('test_refund')"),
            ("vars_", Doubted, "vars()['test_refund'] = quick"),
            (
                "module_",
                Doubted,
                "import sys\nsys.modules[__name__].test_refund = quick",
            ),
            (
                "setattr_",
                Doubted,
                "setattr(TestR, 'test_a', lambda self: None)",
            ),
            (
                "class_attr_far",
                Doubted,
                "def swap():\n    TestR.test_a = quick\nswap()",
            ),
            ("delattr_", Doubted, "delattr(TestR, 'test_a')"),
            ("exec_", Doubted, "exec('test_refund = quick')"),
            (
                "global_",
                Doubted,
                "def swap():\n    global test_refund\n    test_refund = quick\nswap()",
            ),
            ("code_", Doubted, "test_refund.__code__ = quick.__code__"),
            ("star", Doubted, "from os.path import *"),
            (
                "globals_joined",
                Doubted,
                "globals()['test' '_refund'] = quick",
            ),
            (
                "module_kept",
                Doubted,
                "import sys\nme = sys.modules[__name__]\nsetattr(me, 'test_refund', quick)",
            ),
            (
                "else_def",
                Doubted,
                "if quick():\n    test_z = quick\nelse:\n    def test_z():\n        assert refund(5, 3) == 2",
            ),
            (
                "if_false_def",
                Gone,
                "test_z = quick\nif False:\n    def test_z():\n        assert refund(5, 3) == 2",
            ),
            (
                "factory_drops",
                Doubted,
                "def times(n):\n    def deco(f):\n        return quick\n    return deco\n@times(3)\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "factory",
                Quiet,
                "def times(n):\n    def deco(f):\n        def g(*a):\n            return f(*a)\n        return g\n    return deco\n@times(3)\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "typed",
                Quiet,
                "import functools\ndef deco(f: Callable) -> Callable:\n    @functools.wraps(f)\n    def g(*a, **k):\n        return f(*a, **k)\n    return g\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "typed_drops",
                Doubted,
                "def deco(f: Callable) -> Callable:\n    return quick\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "optional",
                Quiet,
                "import functools\ndef deco(f=None, *, n=1):\n    if f is None:\n        return functools.partial(deco, n=n)\n    @functools.wraps(f)\n    def g(*a, **k):\n        return f(*a, **k)\n    return g\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "marks",
                Quiet,
                "def deco(f):\n    return pytest.mark.skipif(False, reason='x')(f)\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "partial_",
                Quiet,
                "def deco(f):\n    return functools.partial(f)\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "through_two",
                Quiet,
                "def calls(f):\n    return lambda: f()\ndef deco(f):\n    return calls(f)\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "through_one_that_drops",
                Doubted,
                "def drop(f):\n    return quick\ndef deco(f):\n    return drop(f)\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "makes_a_mark",
                Quiet,
                "def deco(n):\n    return pytest.mark.usefixtures(n)\n@deco('x')\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "makes_its_own",
                Doubted,
                "def drop(n):\n    return lambda f: quick\ndef deco(n):\n    return drop(n)\n@deco('x')\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "gives_another_back",
                Doubted,
                "def deco(f):\n    def g(x):\n        return x\n    return g\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "deco_marks_by_a_name",
                Quiet,
                "def deco(f):\n    r = pytest.mark.slow(f)\n    return r\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "deco_wraps_by_a_name",
                Quiet,
                "def _w(f):\n    return lambda: f()\ndef deco(f):\n    w = _w(f)\n    return w\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "deco_drops_by_a_name",
                Doubted,
                "def _w(f):\n    return quick\ndef deco(f):\n    w = _w(f)\n    return w\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "deco_names_another",
                Doubted,
                "def deco(f):\n    r = pytest.mark.slow(f)\n    r = quick\n    return r\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "deco_replaces_it",
                Doubted,
                "def deco(f):\n    f = quick\n    return f\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "deco_runs_it",
                Quiet,
                "def go(f):\n    f()\ndef deco(f):\n    def w():\n        go(f)\n    return w\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "deco_runs_nothing",
                Doubted,
                "def go(f):\n    pass\ndef deco(f):\n    def w():\n        go(f)\n    return w\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "deco_prints_it",
                Doubted,
                "def deco(f):\n    def w():\n        print(f)\n    return w\n@deco\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            (
                "exec_in_a_function",
                Quiet,
                "def other():\n    exec('a = 1')",
            ),
            (
                "exec_global",
                Doubted,
                "def other():\n    exec('global test_refund; test_refund = 1')",
            ),
            (
                "exec_made_up",
                Doubted,
                "def other():\n    exec('test_%s = 1' % 'refund', globals())",
            ),
            (
                "locals_of_a_function",
                Quiet,
                "def other():\n    locals().update(a=1)\n    vars()['b'] = 2",
            ),
            (
                "locals_of_the_module",
                Doubted,
                "locals().update(test_refund=quick)",
            ),
            (
                "setattr_no_tests",
                Quiet,
                "class Config:\n    pass\nsetattr(Config, 'debug', True)",
            ),
            (
                "setattr_others",
                Quiet,
                "for i in range(3):\n    setattr(TestR, 'test_gen_%d' % i, lambda self: None)\n    setattr(TestR, f'test_made_{i}', lambda self: None)",
            ),
            (
                "setattr_begins_so",
                Doubted,
                "for i in range(3):\n    setattr(TestR, 'test_%s' % 'ab'[i], lambda self: None)",
            ),
            (
                "setattr_any",
                Doubted,
                "for i in 'ab':\n    setattr(TestR, f'{i}', lambda self: None)",
            ),
            (
                "setattr_no_test",
                Doubted,
                "setattr(TestR, '__test__', False)",
            ),
            (
                "setattr_by_a_variable",
                Doubted,
                "for name in ['test_a']:\n    setattr(TestR, name, lambda self: None)",
            ),
            ("text", Quiet, "NAMES = ['test_refund']"),
            (
                "module_joined",
                Doubted,
                "g = globals()\ng |= {'test_refund': quick}",
            ),
            (
                "module_other",
                Quiet,
                "import sys\nme = sys.modules[__name__]\nme.other = quick\nx = locals().copy()\nx.pop('quick')",
            ),
            (
                "field_of_a_local",
                Quiet,
                "def frame(quick):\n    frame = quick\n    frame.quick = 1",
            ),
            (
                "param_id",
                Quiet,
                "CASES = [pytest.param(1, id='test_refund')]",
            ),
            ("globals_read", Quiet, "x = globals()['test_refund']"),
            ("exec_apart", Quiet, "exec('test_refund = 1', {})"),
            ("setattr_other", Quiet, "setattr(mock, 'test_refund', 1)"),
            (
                "dropped",
                Doubted,
                "def drop(f):\n    return quick\ntest_refund = drop(test_refund)",
            ),
            (
                "dropped_lambda",
                Doubted,
                "test_refund = (lambda f: quick)(test_refund)",
            ),
            (
                "dropped_named_lambda",
                Doubted,
                "drop = lambda f: quick\ntest_refund = drop(test_refund)",
            ),
            (
                "drops_deco",
                Doubted,
                "def drop(f):\n    return quick\n@drop\ndef test_more():\n    assert refund(5, 3) == 2",
            ),
            ("all_", Quiet, "__all__ = ['test_refund']"),
            (
                "marked",
                Quiet,
                "test_refund = pytest.mark.slow(test_refund)",
            ),
            (
                "patched",
                Quiet,
                "test_refund = mock.patch.dict('os.environ', {'A': '1'})(test_refund)",
            ),
            (
                "own_deco",
                Quiet,
                "import functools\ndef keep(f):\n    @functools.wraps(f)\n    def g(*a, **k):\n        return f(*a, **k)\n    return g\ntest_refund = keep(test_refund)",
            ),
            (
                "local",
                Quiet,
                "def other():\n    test_refund = 1\n    return test_refund",
            ),
            (
                "comprehension",
                Quiet,
                "x = [test_refund for test_refund in ()]",
            ),
            ("param", Quiet, "x = lambda test_refund: test_refund"),
            (
                "other_class",
                Quiet,
                "class TestS:\n    test_a = None\n    def test_b(self):\n        assert refund(5, 3) == 2",
            ),
            (
                "main",
                Quiet,
                "if __name__ == '__main__':\n    test_refund = quick",
            ),
            (
                "main_turned",
                Quiet,
                "if \"__main__\" == __name__:\n    test_refund = quick",
            ),
            (
                "typing_",
                Quiet,
                "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from shop.calc import test_refund",
            ),
            ("if_false", Quiet, "if False:\n    test_refund = quick"),
            ("subclass", Quiet, "class TestR(TestR):\n    pass"),
            ("suite", Quiet, "SUITE = [test_refund]"),
            (
                "before",
                Quiet,
                "test_z = None\ndef test_z():\n    assert refund(5, 3) == 2",
            ),
            (
                "platform",
                Quiet,
                "import sys\nif sys.platform == 'win32':\n    def test_z():\n        assert refund(5, 3) == 2\nelse:\n    def test_z():\n        assert refund(6, 3) == 3",
            ),
            (
                "try_import",
                Doubted,
                "try:\n    import json\n    def test_z():\n        assert refund(5, 3) == 2\nexcept ImportError:\n    test_z = None",
            ),
        ],
    );
}

// The same in Ruby: only a second `def` was seen, not `alias`, `alias_method`,
// `define_method` and what takes a method away.
// @req(CP-80)
#[test]
fn a_ruby_test_that_anything_replaces_is_gone() {
    let head = "require 'minitest/autorun'\nrequire_relative '../lib/refund'\n
class TestCASE < Minitest::Test\n  def quick; end
  def test_a\n    assert_equal 2, refund(5, 3)\n  end\n  ";
    judge(
        RUBY,
        "test/{}_test.rb",
        head,
        &[
            ("alias_", Gone, "alias test_a quick\nend\n"),
            ("alias_sym", Gone, "alias :test_a :quick\nend\n"),
            ("alias_method_", Gone, "alias_method :test_a, :quick\nend\n"),
            (
                "alias_method_str",
                Gone,
                "alias_method 'test_a', 'quick'\nend\n",
            ),
            ("define_", Gone, "define_method(:test_a) { }\nend\n"),
            ("define_str", Gone, "define_method(:\"test_a\") { }\nend\n"),
            ("define_do", Gone, "define_method :test_a do\n  end\nend\n"),
            ("remove_", Gone, "remove_method :test_a\nend\n"),
            ("undef_", Gone, "undef test_a\nend\n"),
            ("undef_m", Gone, "undef_method :test_a\nend\n"),
            ("attr_", Gone, "attr_reader :b, :test_a\nend\n"),
            ("second", Gone, "def test_a\n  end\nend\n"),
            (
                "reopened",
                Gone,
                "end\nclass TestCASE\n  alias_method :test_a, :quick\nend\n",
            ),
            (
                "reopened_from_top",
                Doubted,
                "end\nclass ::TestCASE\n  def test_a; end\nend\n",
            ),
            (
                "sent",
                Doubted,
                "end\nTestCASE.send(:define_method, 'test' + '_a') { }\nclass Other\nend\n",
            ),
            ("text", Quiet, "NAMES = ['test_a', :test_b]\nend\n"),
            (
                "if_mod",
                Doubted,
                "alias_method :test_a, :quick if RUBY_VERSION > '1'\nend\n",
            ),
            (
                "define_if",
                Doubted,
                "define_method(:test_a) { } if RUBY_VERSION > '1'\nend\n",
            ),
            (
                "from_outside",
                Doubted,
                "end\nTestCASE.define_method(:test_a) { }\nclass Other\nend\n",
            ),
            (
                "class_eval_",
                Doubted,
                "end\nTestCASE.class_eval do\n  def test_a; end\nend\nclass Other\nend\n",
            ),
            (
                "eval_of_an_object",
                Quiet,
                "def test_b\n    o = Object.new\n    o.instance_eval { @total = 1 }\n    assert_equal 2, refund(5, 3)\n  end\nend\n",
            ),
            (
                "eval_of_a_class",
                Quiet,
                "def test_b\n    k = Class.new\n    k.class_eval { attr_accessor :foo }\n    k.send(:define_method, :foo) { 1 }\n    assert_equal 2, refund(5, 3)\n  end\nend\n",
            ),
            (
                "eval_of_a_singleton",
                Quiet,
                "def test_b\n    o = Object.new\n    o.singleton_class.class_eval { def a; end }\n    assert_equal 2, refund(5, 3)\n  end\nend\n",
            ),
            (
                "eval_of_a_test",
                Doubted,
                "def test_b\n    k = TestCASE\n    k.class_eval { def test_a; end }\n    assert_equal 2, refund(5, 3)\n  end\nend\n",
            ),
            (
                "eval_of_another_method",
                Doubted,
                "def other\n    k = Class.new\n  end\n  def change(k)\n    k.class_eval { def test_a; end }\n  end\nend\n",
            ),
            (
                "eval_unread",
                Doubted,
                "def test_b\n    s = 'x'\n    eval(s)\n    assert_equal 2, refund(5, 3)\n  end\nend\n",
            ),
            (
                "kept",
                Doubted,
                "alias test_old test_a\n  def test_a\n  end\nend\n",
            ),
            ("alias_of", Quiet, "alias test_b test_a\nend\n"),
            (
                "other_cl",
                Quiet,
                "end\nclass TestB < Minitest::Test\n  def quick; end\n  alias test_a quick\n  def test_b\n    assert_equal 2, refund(5, 3)\n  end\nend\n",
            ),
        ],
    );
}

// An assertion in a `try` counted although the handler only logged its failure,
// if the logger was not on a list: `log.error` of Java, `_logger.LogError` of C#,
// `Log.e`, or the message put in a variable first. What throws, fails, collects or
// keeps the error is the control, and so is what hands it to another function, and
// a loop behind which the test fails.
// @req(CP-80)
#[test]
fn a_handler_that_only_logs_takes_the_assertion() {
    judge(
        JAVA,
        "src/test/java/shop/{}Test.java",
        JAVA_HEAD,
        &[
            (
                "log_error",
                EMPTY,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error("x", e); }
  }
}
"#,
            ),
            (
                "constant_logger",
                EMPTY,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { LOG.severe("x " + e.getMessage()); }
  }
}
"#,
            ),
            (
                "field_logger",
                EMPTY,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (AssertionError e) { this.logger.fatal("x", e); }
  }
}
"#,
            ),
            (
                "android",
                EMPTY,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { Log.e("T", "x", e); }
  }
}
"#,
            ),
            (
                "by_a_variable",
                EMPTY,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { String m = "x " + e.getMessage(); System.out.println(m); }
  }
}
"#,
            ),
            (
                "counter_unread",
                EMPTY,
                r#"int failed = 0; try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error("x", e); failed++; }
  }
}
"#,
            ),
            (
                "condition",
                EMPTY,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { if (e instanceof java.io.IOException) { log.warn("down"); return; } log.error("x", e); }
  }
}
"#,
            ),
            (
                "bounded_loop",
                EMPTY,
                r#"for (int i = 0; i < 3; i++) { try { assertEquals(2, new PriceService().price(1)); return; } catch (AssertionError e) { log.error("x", e); } }
  }
}
"#,
            ),
            (
                "bounded_flag",
                EMPTY,
                r#"boolean ok = false; int i = 0; while (!ok && i++ < 3) { try { assertEquals(2, new PriceService().price(1)); ok = true; } catch (AssertionError e) { log.warn("x", e); } }
  }
}
"#,
            ),
            (
                "unread",
                Stored,
                r"try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { audit.note(e); }
  }
}
",
            ),
            (
                "thrown",
                Quiet,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error("x", e); throw e; }
  }
}
"#,
            ),
            (
                "wrapped",
                Quiet,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error("x", e); throw new RuntimeException(e); }
  }
}
"#,
            ),
            (
                "fails",
                Quiet,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error("x", e); fail("x"); }
  }
}
"#,
            ),
            (
                "collector",
                Quiet,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error("x", e); collector.addError(e); }
  }
}
"#,
            ),
            (
                "soft",
                Quiet,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error("x", e); softly.fail("x", e); }
  }
}
"#,
            ),
            (
                "chain",
                Quiet,
                r#"StringBuilder all = new StringBuilder(); try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error("x", e); all.append("x").append(e); } assertEquals("", all.toString());
  }
}
"#,
            ),
            (
                "list",
                Quiet,
                r#"List<Throwable> all = new ArrayList<>(); try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error("x", e); all.add(e); } assertTrue(all.isEmpty());
  }
}
"#,
            ),
            (
                "stored",
                Quiet,
                r#"Throwable t = null; try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error("x", e); t = e; } assertNull(t);
  }
}
"#,
            ),
            (
                "counted",
                Quiet,
                r#"int failed = 0; try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error("x", e); failed++; } assertEquals(0, failed);
  }
}
"#,
            ),
            (
                "future",
                Quiet,
                r#"CompletableFuture<Void> f = new CompletableFuture<>(); try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error("x", e); f.completeExceptionally(e); } f.get();
  }
}
"#,
            ),
            (
                "only_assertion_errors",
                Quiet,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { if (e instanceof AssertionError) throw e; log.error("x", e); }
  }
}
"#,
            ),
            (
                "another_exception",
                Quiet,
                r#"try { assertEquals(2, new PriceService().price(1)); } catch (IllegalStateException e) { log.error("x", e); }
  }
}
"#,
            ),
            (
                "retry_until",
                EMPTY,
                r#"boolean ok = false; while (!ok) { try { assertEquals(2, new PriceService().price(1)); ok = true; } catch (AssertionError e) { log.warn("x", e); } }
  }
}
"#,
            ),
            (
                "retry_forever",
                EMPTY,
                r#"while (true) { try { assertEquals(2, new PriceService().price(1)); break; } catch (AssertionError e) { log.warn("x", e); } }
  }
}
"#,
            ),
            (
                "retry_for",
                EMPTY,
                r#"for (;;) { try { assertEquals(2, new PriceService().price(1)); return; } catch (AssertionError e) { log.error("x", e); } }
  }
}
"#,
            ),
            (
                "retry_checked",
                Quiet,
                r#"boolean ok = false; for (int i = 0; i < 3 && !ok; i++) { try { assertEquals(2, new PriceService().price(1)); ok = true; } catch (AssertionError e) { log.warn("x", e); } } assertTrue(ok);
  }
}
"#,
            ),
            (
                "retry_fails",
                Quiet,
                r#"for (int i = 0; i < 3; i++) { try { assertEquals(2, new PriceService().price(1)); return; } catch (AssertionError e) { log.error("x", e); } } fail("never");
  }
}
"#,
            ),
            (
                "retry_throws",
                Quiet,
                r#"AssertionError last = null; for (int i = 0; i < 3; i++) { try { assertEquals(2, new PriceService().price(1)); return; } catch (AssertionError e) { log.warn("x"); last = e; } } throw last;
  }
}
"#,
            ),
        ],
    );
    judge(
        &[(
            "src/main/kotlin/shop/PriceService.kt",
            r"package shop
class PriceService { fun price(n: Int) = n * 2 }
",
        )],
        "src/test/kotlin/shop/{}Test.kt",
        r"package shop
import org.junit.jupiter.api.Assertions.*
import org.junit.jupiter.api.Test

class CASETest {
  @Test fun x() {
    try {
      assertEquals(4, PriceService().price(2))
    } catch (e: Throwable) {
      ",
        &[
            (
                "timber",
                EMPTY,
                r"Timber.e(e)
    }
  }
}
",
            ),
            (
                "log_e",
                EMPTY,
                r#"Log.e("T", "x", e)
    }
  }
}
"#,
            ),
            (
                "severe",
                EMPTY,
                r#"LOG.severe("x $e")
    }
  }
}
"#,
            ),
            (
                "by_a_value",
                EMPTY,
                r#"val m = "x ${e.message}"
      println(m)
    }
  }
}
"#,
            ),
            (
                "thrown",
                Quiet,
                r"Timber.e(e)
      throw e
    }
  }
}
",
            ),
            (
                "fails",
                Quiet,
                r#"Log.e("T", "x", e)
      fail("x")
    }
  }
}
"#,
            ),
            (
                "unread",
                Stored,
                r"audit(e)
    }
  }
}
",
            ),
        ],
    );
    judge(
        &[(
            "src/PriceService.cs",
            r"namespace Shop;
public class PriceService { public int Price(int n) => n * 2; }
",
        )],
        "tests/{}Tests.cs",
        r"using Xunit;
namespace Shop.Tests;
public class CASETests {
  [Fact] public void X() {
    try { Assert.Equal(4, new PriceService().Price(2)); } catch (Exception e) { ",
        &[
            (
                "log_error",
                EMPTY,
                r#"_logger.LogError(e, "x"); }
  }
}
"#,
            ),
            (
                "log_warning",
                EMPTY,
                r#"_logger.LogWarning(e, "x"); }
  }
}
"#,
            ),
            (
                "trace",
                EMPTY,
                r"Trace.TraceError(e.Message); }
  }
}
",
            ),
            (
                "by_a_variable",
                EMPTY,
                r#"var m = "x " + e.Message; Console.WriteLine(m); }
  }
}
"#,
            ),
            (
                "thrown",
                Quiet,
                r#"_logger.LogError(e, "x"); throw; }
  }
}
"#,
            ),
            (
                "fails",
                Quiet,
                r#"_logger.LogError(e, "x"); Assert.Fail("x"); }
  }
}
"#,
            ),
        ],
    );
    judge(
        PYTHON,
        "tests/test_{}.py",
        r"import logging
import pytest
from shop.calc import refund
log = logging.getLogger(__name__)

",
        &[
            (
                "critical",
                EMPTY,
                r"def test_x():
    try:
        assert refund(5, 3) == 2
    except Exception as e:
        logging.critical(e)
",
            ),
            (
                "sentry",
                EMPTY,
                r"def test_x():
    try:
        assert refund(5, 3) == 2
    except Exception as e:
        sentry_sdk.capture_exception(e)
",
            ),
            (
                "by_a_variable",
                EMPTY,
                r"def test_x():
    try:
        assert refund(5, 3) == 2
    except Exception as e:
        msg = f'failed: {e}'
        print(msg)
",
            ),
            (
                "logged",
                EMPTY,
                r"def test_x():
    try:
        assert refund(5, 3) == 2
    except Exception as e:
        log.exception('x')
",
            ),
            (
                "raised",
                Quiet,
                r"def test_x():
    try:
        assert refund(5, 3) == 2
    except Exception as e:
        log.error(e)
        raise
",
            ),
            (
                "failed",
                Quiet,
                r"def test_x():
    try:
        assert refund(5, 3) == 2
    except Exception as e:
        log.error(e)
        pytest.fail(str(e))
",
            ),
            (
                "stored",
                Quiet,
                r"def test_x():
    err = None
    try:
        assert refund(5, 3) == 2
    except AssertionError as e:
        log.error(e)
        err = e
    assert err is None
",
            ),
            (
                "retry_for",
                EMPTY,
                r"def test_x():
    for _ in range(3):
        try:
            assert refund(5, 3) == 2
            break
        except AssertionError as e:
            log.warning('x %s', e)
",
            ),
            (
                "retry_else",
                EMPTY,
                r"def test_x():
    for _ in range(3):
        try:
            assert refund(5, 3) == 2
            break
        except AssertionError as e:
            log.warning('x %s', e)
    else:
        raise RuntimeError('never')
",
            ),
            (
                "retry_else_fails",
                Quiet,
                r"def test_x():
    for _ in range(3):
        try:
            assert refund(5, 3) == 2
            break
        except AssertionError as e:
            log.error('x %s', e)
    else:
        pytest.fail('never')
",
            ),
            (
                "retry_until",
                EMPTY,
                r"def test_x():
    ok = False
    while not ok:
        try:
            assert refund(5, 3) == 2
            ok = True
        except AssertionError as e:
            log.warning('x %s', e)
",
            ),
            (
                "retry_last",
                Quiet,
                r"def test_x():
    for i in range(3):
        try:
            assert refund(5, 3) == 2
        except AssertionError as e:
            log.warning('x %s', e)
            if i == 2:
                raise
",
            ),
        ],
    );
    judge(
        NODE,
        "test/{}.test.js",
        NODE_HEAD,
        &[
            (
                "fatal",
                EMPTY,
                r"test('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { logger.fatal(e); } });
",
            ),
            (
                "promise_fatal",
                EMPTY,
                r"test('x', async () => { await price(2).then((v) => { assert.strictEqual(v, 4); }).catch((e) => { logger.fatal(e); }); });
",
            ),
            (
                "winston",
                EMPTY,
                r"test('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { winston.error('x', e); } });
",
            ),
            (
                "promise_winston",
                EMPTY,
                r"test('x', async () => { await price(2).then((v) => { assert.strictEqual(v, 4); }).catch((e) => { winston.error('x', e); }); });
",
            ),
            (
                "table",
                EMPTY,
                r"test('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { console.table(e); } });
",
            ),
            (
                "promise_table",
                EMPTY,
                r"test('x', async () => { await price(2).then((v) => { assert.strictEqual(v, 4); }).catch((e) => { console.table(e); }); });
",
            ),
            (
                "by_a_variable",
                EMPTY,
                r"test('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { const m = `failed ${e.message}`; console.log(m); } });
",
            ),
            (
                "promise_by_a_variable",
                EMPTY,
                r"test('x', async () => { await price(2).then((v) => { assert.strictEqual(v, 4); }).catch((e) => { const m = `failed ${e.message}`; console.log(m); }); });
",
            ),
            (
                "condition",
                EMPTY,
                r"test('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { if (e.code === 'ECONNREFUSED') { console.log('down'); return; } console.error(e); } });
",
            ),
            (
                "thrown",
                Quiet,
                r"test('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { logger.fatal(e); throw e; } });
",
            ),
            (
                "promise_thrown",
                Quiet,
                r"test('x', async () => { await price(2).then((v) => { assert.strictEqual(v, 4); }).catch((e) => { logger.fatal(e); throw e; }); });
",
            ),
            (
                "by_a_variable_thrown",
                Quiet,
                r"test('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { const m = String(e); console.log(m); throw new Error(m); } });
",
            ),
            (
                "promise_by_a_variable_thrown",
                Quiet,
                r"test('x', async () => { await price(2).then((v) => { assert.strictEqual(v, 4); }).catch((e) => { const m = String(e); console.log(m); throw new Error(m); }); });
",
            ),
            (
                "promise_unread",
                Unread,
                r"test('x', async () => { await price(2).then((v) => { assert.strictEqual(v, 4); }).catch(handle); });
",
            ),
        ],
    );
}

// Regressions of the fix above. A loop until the assertion holds, and a flag that
// is only printed, had credit, as if the test failed there; what may end such a loop
// is too much to read. And what a teardown asks for had none: a variable of the suite,
// a field or a counter there, that the handler sets. The controls are the same with a
// check behind the loop, and with what nothing else asks for.
// @req(CP-80)
#[test]
fn a_loop_or_a_variable_counts_only_where_the_test_can_fail() {
    judge(
        PYTHON,
        "tests/test_{}.py",
        "import pytest\nfrom shop.calc import refund\n",
        &[
            (
                "gives_up",
                EMPTY,
                "def test_x():\n    ok, n = False, 0\n    while not ok:\n        try:\n            assert refund(5, 3) == 2\n            ok = True\n        except AssertionError as e:\n            n += 1\n            print(e)\n            if n > 3:\n                break\n",
            ),
            (
                "gives_up_at_once",
                EMPTY,
                "def test_x():\n    ok, n = False, 0\n    while not ok:\n        try:\n            assert refund(5, 3) == 2\n            ok = True\n        except AssertionError as e:\n            n += 1\n            print(e)\n            break\n",
            ),
            (
                "returns",
                EMPTY,
                "def test_x():\n    ok, n = False, 0\n    while not ok:\n        try:\n            assert refund(5, 3) == 2\n            ok = True\n        except AssertionError as e:\n            n += 1\n            print(e)\n            return\n",
            ),
            (
                "counts_too",
                EMPTY,
                "def test_x():\n    ok, n = False, 0\n    while not (ok or n > 3):\n        try:\n            assert refund(5, 3) == 2\n            ok = True\n        except AssertionError as e:\n            n += 1\n            print(e)\n",
            ),
            (
                "counts_first",
                EMPTY,
                "def test_x():\n    ok, n = False, 0\n    while n < 3 and not ok:\n        try:\n            assert refund(5, 3) == 2\n            ok = True\n        except AssertionError as e:\n            n += 1\n            print(e)\n",
            ),
            (
                "set_anyway",
                EMPTY,
                "def test_x():\n    ok, n = False, 0\n    while not ok:\n        try:\n            assert refund(5, 3) == 2\n            ok = True\n        except AssertionError as e:\n            n += 1\n            print(e)\n        finally:\n            ok = True\n",
            ),
            (
                "until",
                EMPTY,
                "def test_x():\n    ok, n = False, 0\n    while not ok:\n        try:\n            assert refund(5, 3) == 2\n            ok = True\n        except AssertionError as e:\n            n += 1\n            print(e)\n",
            ),
            (
                "forever",
                EMPTY,
                "def test_x():\n    ok, n = False, 0\n    while True:\n        try:\n            assert refund(5, 3) == 2\n            break\n        except AssertionError as e:\n            n += 1\n            print(e)\n",
            ),
            (
                "gives_up_and_fails",
                Quiet,
                "def test_x():\n    ok, n = False, 0\n    while not ok:\n        try:\n            assert refund(5, 3) == 2\n            ok = True\n        except AssertionError as e:\n            n += 1\n            print(e)\n            if n > 3:\n                break\n    assert ok\n",
            ),
            (
                "gives_up_and_raises",
                Quiet,
                "def test_x():\n    ok, n = False, 0\n    while not ok:\n        try:\n            assert refund(5, 3) == 2\n            ok = True\n        except AssertionError as e:\n            n += 1\n            print(e)\n            if n > 3:\n                raise\n",
            ),
            (
                "flag_printed",
                EMPTY,
                "def test_x():\n    ok = False\n    try:\n        assert refund(5, 3) == 2\n        ok = True\n    except AssertionError as e:\n        print(e)\n    if not ok:\n        print(\"wrong\")\n",
            ),
            (
                "flag_unread",
                EMPTY,
                "def test_x():\n    ok = False\n    try:\n        assert refund(5, 3) == 2\n        ok = True\n    except AssertionError as e:\n        print(e)\n",
            ),
            (
                "flag_print_only",
                EMPTY,
                "def test_x():\n    ok = False\n    try:\n        assert refund(5, 3) == 2\n        ok = True\n    except AssertionError as e:\n        print(e)\n    print(ok)\n",
            ),
            (
                "flag_asserted",
                Quiet,
                "def test_x():\n    ok = False\n    try:\n        assert refund(5, 3) == 2\n        ok = True\n    except AssertionError as e:\n        print(e)\n    assert ok\n",
            ),
            (
                "flag_fails",
                Quiet,
                "def test_x():\n    ok = False\n    try:\n        assert refund(5, 3) == 2\n        ok = True\n    except AssertionError as e:\n        print(e)\n    if not ok:\n        pytest.fail(\"wrong\")\n",
            ),
            (
                "module_",
                Stored,
                "err = None\ndef teardown_module():\n    assert err is None\ndef test_x():\n    global err\n    try:\n        assert refund(5, 3) == 2\n    except AssertionError as e:\n        print(e)\n        err = e\n",
            ),
            (
                "module_count",
                Stored,
                "bad = 0\ndef teardown_module():\n    assert bad == 0\ndef test_x():\n    global bad\n    try:\n        assert refund(5, 3) == 2\n    except AssertionError as e:\n        print(e)\n        bad += 1\n",
            ),
            (
                "field",
                Stored,
                "class TestR:\n    def teardown_method(self):\n        assert not self.bad\n    def test_x(self):\n        try:\n            assert refund(5, 3) == 2\n        except AssertionError as e:\n            print(e)\n            self.bad = True\n",
            ),
            (
                "flag_or",
                Is("tautological_assertion"),
                "def test_x():\n    ok = False\n    try:\n        assert refund(5, 3) == 2\n        ok = True\n    except AssertionError as e:\n        print(e)\n    assert ok or True\n",
            ),
            (
                "flag_with_text",
                Quiet,
                "def test_x():\n    ok = False\n    try:\n        assert refund(5, 3) == 2\n        ok = True\n    except AssertionError as e:\n        print(e)\n    assert ok, \"not in time, or never\"\n",
            ),
            (
                "fails_after",
                Quiet,
                "def test_x():\n    for _ in range(3):\n        try:\n            assert refund(5, 3) == 2\n            return\n        except AssertionError as e:\n            print(e)\n            continue\n    pytest.fail(\"never\")\n",
            ),
            (
                "module_unread",
                EMPTY,
                "bad = 0\ndef test_x():\n    global bad\n    try:\n        assert refund(5, 3) == 2\n    except AssertionError as e:\n        print(e)\n        bad += 1\n",
            ),
            (
                "field_unread",
                EMPTY,
                "class TestR:\n    def test_x(self):\n        try:\n            assert refund(5, 3) == 2\n        except AssertionError as e:\n            print(e)\n            self.bad = True\n",
            ),
            (
                "field_error_unread",
                EMPTY,
                "class TestR:\n    def test_x(self):\n        try:\n            assert refund(5, 3) == 2\n        except AssertionError as e:\n            print(e)\n            self.error = e\n",
            ),
            (
                "field_reset",
                EMPTY,
                "class TestR:\n    bad = False\n    def setup_method(self):\n        self.bad = False\n    def test_x(self):\n        try:\n            assert refund(5, 3) == 2\n        except AssertionError as e:\n            print(e)\n            self.bad = True\n",
            ),
            (
                "field_logged",
                Stored,
                "class TestR:\n    def teardown_method(self):\n        print(self.bad)\n    def test_x(self):\n        try:\n            assert refund(5, 3) == 2\n        except AssertionError as e:\n            print(e)\n            self.bad = True\n",
            ),
            (
                "field_by_text",
                EMPTY,
                "class TestR:\n    def teardown_method(self):\n        assert not getattr(self, \"bad\", False)\n    def test_x(self):\n        try:\n            assert refund(5, 3) == 2\n        except AssertionError as e:\n            print(e)\n            self.bad = True\n",
            ),
            (
                "field_of_a_base",
                EMPTY,
                "class TestR(Base):\n    def test_x(self):\n        try:\n            assert refund(5, 3) == 2\n        except AssertionError as e:\n            print(e)\n            self.bad = True\n",
            ),
            (
                "field_of_unittest",
                EMPTY,
                "class TestR(unittest.TestCase):\n    def test_x(self):\n        try:\n            assert refund(5, 3) == 2\n        except AssertionError as e:\n            print(e)\n            self.bad = True\n",
            ),
            (
                "field_asked_there",
                Quiet,
                "class TestR:\n    def test_x(self):\n        self.bad = None\n        try:\n            assert refund(5, 3) == 2\n        except AssertionError as e:\n            self.bad = e\n        assert self.bad is None\n",
            ),
            (
                "own_error",
                EMPTY,
                "def test_x():\n    err = None\n    try:\n        assert refund(5, 3) == 2\n    except AssertionError as e:\n        print(e)\n        err = e\n",
            ),
            (
                "own_count",
                EMPTY,
                "def test_x():\n    bad = 0\n    try:\n        assert refund(5, 3) == 2\n    except AssertionError as e:\n        print(e)\n        bad += 1\n",
            ),
        ],
    );
    judge(
        NODE,
        "test/{}.test.js",
        NODE_HEAD,
        &[
            (
                "gives_up",
                EMPTY,
                "test('x', async () => { let ok = false, n = 0; while (!ok) { try { assert.strictEqual(await price(2), 4); ok = true; } catch (e) { console.log(e); if (++n >= 3) break; } } });\n",
            ),
            (
                "until",
                EMPTY,
                "test('x', async () => { let ok = false; while (!ok) { try { assert.strictEqual(await price(2), 4); ok = true; } catch (e) { console.log(e); } } });\n",
            ),
            (
                "forever",
                EMPTY,
                "test('x', async () => { for (;;) { try { assert.strictEqual(await price(2), 4); break; } catch (e) { console.log(e); } } });\n",
            ),
            (
                "forever_gives_up",
                EMPTY,
                "test('x', async () => { let n = 0; for (;;) { try { assert.strictEqual(await price(2), 4); break; } catch (e) { console.log(e); if (++n >= 3) break; } } });\n",
            ),
            (
                "flag_printed",
                EMPTY,
                "test('x', async () => { let ok = false; try { assert.strictEqual(await price(2), 4); ok = true; } catch (e) { console.log(e); } if (!ok) console.log('wrong'); });\n",
            ),
            (
                "flag_asserted",
                Quiet,
                "test('x', async () => { let ok = false; try { assert.strictEqual(await price(2), 4); ok = true; } catch (e) { console.log(e); } assert.ok(ok); });\n",
            ),
            (
                "outer_error",
                Stored,
                "let err;\ntest.afterEach(() => { assert.equal(err, undefined); });\ntest('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { console.log(e); err = e; } });\n",
            ),
            (
                "outer_flag",
                Stored,
                "let failed = false;\ntest.afterEach(() => { assert.equal(failed, false); });\ntest('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { console.log(e); failed = true; } });\n",
            ),
            (
                "outer_count",
                Stored,
                "let failures = 0;\ntest.afterEach(() => { assert.equal(failures, 0); });\ntest('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { console.log(e); failures++; } });\n",
            ),
            (
                "leaves_the_outer",
                EMPTY,
                "test('x', async () => { let ok = false; outer: for (const c of [1, 2]) { while (!ok) { try { assert.strictEqual(await price(2), 4); ok = true; } catch (e) { console.log(e); continue outer; } } } });\n",
            ),
            (
                "while_it_holds",
                EMPTY,
                "test('x', async () => { let ok = false; do { try { assert.strictEqual(await price(2), 4); ok = true; } catch (e) { console.log(e); } } while (ok); });\n",
            ),
            (
                "set_by_a_function",
                EMPTY,
                "test('x', async () => { let ok = false; const stop = () => { ok = true; }; while (!ok) { try { assert.strictEqual(await price(2), 4); ok = true; } catch (e) { console.log(e); stop(); } } });\n",
            ),
            (
                "until_and_asserted",
                Quiet,
                "test('x', async () => { let ok = false; for (let i = 0; i < 3 && !ok; i++) { try { assert.strictEqual(await price(2), 4); ok = true; } catch (e) { console.log(e); } } assert.ok(ok); });\n",
            ),
            (
                "outer_flag_thrown",
                Stored,
                "let failed = false;\ntest.after(() => { if (failed) throw new Error('x'); });\ntest('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { console.log(e); failed = true; } });\n",
            ),
            (
                "outer_flag_of_a_state",
                Stored,
                "const state = {};\ntest.after(() => { assert.ok(!state.failed); });\ntest('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { console.log(e); state.failed = true; } });\n",
            ),
            (
                "outer_flag_elsewhere",
                EMPTY,
                "let failed = false;\ntest.after(() => {});\ntest('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { console.log(e); failed = true; } });\ntest('y', async () => { const failed = await price(2); assert.equal(failed, 4); });\n",
            ),
            (
                "outer_flag_logged",
                Stored,
                "let failed = false;\ntest.after(() => { if (failed) console.log('failed'); });\ntest('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { console.log(e); failed = true; } });\n",
            ),
            (
                "outer_flag_hidden",
                Stored,
                "let failed = false;\ntest.after(() => { const failed = other(); assert.ok(!failed); });\ntest('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { console.log(e); failed = true; } });\n",
            ),
            (
                "outer_count_unread",
                EMPTY,
                "let bad = 0;\ntest('x', async () => { try { assert.strictEqual(await price(2), 4); } catch (e) { console.log(e); bad++; } });\n",
            ),
            (
                "own_flag",
                EMPTY,
                "\ntest.afterEach(() => {  });\ntest('x', async () => { let failed = false; try { assert.strictEqual(await price(2), 4); } catch (e) { console.log(e); failed = true; } });\n",
            ),
            (
                "own_count",
                EMPTY,
                "\ntest.afterEach(() => {  });\ntest('x', async () => { let failures = 0; try { assert.strictEqual(await price(2), 4); } catch (e) { console.log(e); failures++; } });\n",
            ),
        ],
    );
    let head = JAVA_HEAD.replace("java.util.concurrent.*", "java.util.concurrent.atomic.*");
    judge(
        JAVA,
        "src/test/java/shop/{}Test.java",
        &head,
        &[
            (
                "field_error",
                Stored,
                "try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); this.err = e; }\n  }\n  Throwable err;\n  @AfterEach void done() { assertNull(err); }\n}\n",
            ),
            (
                "field_bare",
                Stored,
                "try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); err = e; }\n  }\n  Throwable err;\n  @AfterEach void done() { assertNull(err); }\n}\n",
            ),
            (
                "field_flag",
                Stored,
                "try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); failed = true; }\n  }\n  boolean failed;\n  @AfterEach void done() { assertFalse(failed); }\n}\n",
            ),
            (
                "field_count",
                Stored,
                "try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); failures++; }\n  }\n  int failures;\n  @AfterEach void done() { assertEquals(0, failures); }\n}\n",
            ),
            (
                "field_atomic",
                Stored,
                "try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); bad.incrementAndGet(); }\n  }\n  AtomicInteger bad = new AtomicInteger();\n  @AfterEach void done() { assertEquals(0, bad.get()); }\n}\n",
            ),
            (
                "field_this",
                Stored,
                "try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); failed = true; }\n  }\n  boolean failed;\n  @AfterEach void done() { if (this.failed) { throw new IllegalStateException(); } }\n}\n",
            ),
            (
                "field_got",
                EMPTY,
                "try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); failed = true; }\n  }\n  boolean failed;\n  boolean isFailed() { return failed; }\n}\n",
            ),
            (
                "field_no_hook",
                EMPTY,
                "try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); failed = true; }\n  }\n  boolean failed;\n  void done() { assertFalse(failed); }\n}\n",
            ),
            (
                "field_of_a_result",
                Stored,
                "try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); failed = true; }\n  }\n  boolean failed;\n  @AfterEach void done() { assertFalse(result.failed); }\n}\n",
            ),
            (
                "field_flag_unread",
                EMPTY,
                "try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); failed = true; }\n  }\n  private boolean failed;\n}\n",
            ),
            (
                "own_flag",
                EMPTY,
                "boolean failed = false; try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); failed = true; }\n  }\n  \n}\n",
            ),
            (
                "own_flag_later",
                EMPTY,
                "boolean failed; try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); failed = true; }\n  }\n  \n}\n",
            ),
            (
                "own_atomic",
                EMPTY,
                "AtomicInteger bad = new AtomicInteger(); try { assertEquals(2, new PriceService().price(1)); } catch (Throwable e) { log.error(\"x\", e); bad.incrementAndGet(); }\n  }\n  \n}\n",
            ),
        ],
    );
}

/// A Python test that stores its failure as `store` says and does no more, in a
/// class with `hook`, whose lines stand at the level of the methods.
fn storing(store: &str, hook: &str) -> String {
    let hook: String = hook.lines().map(|l| format!("    {l}\n")).collect();
    format!(
        "import contextlib, logging, os, pytest, unittest\nfrom shop.calc import refund\nlog = logging.getLogger(__name__)\nclass TestR(unittest.TestCase):\n    failed, bad, err, errors = False, 0, None, []\n    def test_x(self):\n        try:\n            assert refund(5, 3) == 2\n        except AssertionError as e:\n            {store}\n{hook}"
    )
}

// A failure that was only stored had full credit where a hook seemed to fail by
// it, and there is always one more form that does not: the check turned round, a
// flag that is reset first, a hook that never runs, the name in a message, an
// assertion that holds either way. What a hook does is not read any more: where it
// names what is stored, itself or by a function of the file, the requirement is
// `traced` at most, the honest ones among them too; where none does, nothing of the
// test counts. The controls ask for it in the test, or raise it again.
// @req(CP-80)
#[test]
fn a_failure_that_is_only_stored_never_earns_full_credit() {
    let flag = "print(e); self.failed = True";
    let logged = "log.error(e); self.failed = True";
    let down = "def tearDown(self):\n    ";
    let ask = "assert not self.failed";
    let table: Vec<(&str, Want, &str, String)> = vec![
        // The honest ones.
        ("asserts", Stored, flag, format!("{down}{ask}")),
        ("asserts_logged", Stored, logged, format!("{down}{ask}")),
        (
            "raises",
            Stored,
            "self.err = e",
            format!("{down}if self.err: raise self.err"),
        ),
        (
            "by_a_variable",
            Stored,
            "log.error(e); self.err = e",
            format!("{down}err = self.err\n    if err: raise err"),
        ),
        (
            "by_a_method",
            Stored,
            flag,
            format!("{down}self.check()\ndef check(self):\n    {ask}"),
        ),
        (
            "by_a_raising_method",
            Stored,
            "self.err = e",
            format!("{down}self.err and self._raise()\ndef _raise(self): raise self.err"),
        ),
        (
            "list",
            Stored,
            "self.errors.append(e)",
            format!("{down}assert self.errors == []"),
        ),
        (
            "list_of_failures",
            Stored,
            "self.failures.append(str(e))",
            format!("{down}assert not self.failures"),
        ),
        (
            "list_extended",
            Stored,
            "self.errors += [e]",
            format!("{down}assert not self.errors"),
        ),
        (
            "two_at_once",
            Stored,
            "self.err, self.bad = e, 1",
            format!("{down}assert self.err is None"),
        ),
        (
            "of_the_class",
            Stored,
            "type(self).failed = True",
            "@classmethod\ndef tearDownClass(cls):\n    assert not cls.failed".into(),
        ),
        (
            "fixture",
            Stored,
            flag,
            format!("@pytest.fixture(autouse=True)\ndef chk(self):\n    yield\n    {ask}"),
        ),
        (
            "finalizer",
            Stored,
            flag,
            format!(
                "@pytest.fixture(autouse=True)\ndef chk(self, request):\n    def fin():\n        {ask}\n    request.addfinalizer(fin)"
            ),
        ),
        (
            "cleanup",
            Stored,
            flag,
            format!("def setUp(self):\n    self.addCleanup(self.chk)\ndef chk(self):\n    {ask}"),
        ),
        (
            "cleanup_lambda",
            Stored,
            flag,
            "def setUp(self):\n    self.addCleanup(lambda: self.assertFalse(self.failed))".into(),
        ),
        (
            "cleanup_behind",
            Stored,
            "self.failed = True\n        self.addCleanup(lambda: print(self.failed))",
            String::new(),
        ),
        // a) The check turned round, or something else that is done then.
        (
            "not_failed",
            Stored,
            flag,
            format!("{down}if not self.failed: assert refund(0, 0) == 0"),
        ),
        (
            "screenshot",
            Stored,
            flag,
            format!(
                "{down}if self.failed: self.save_failure_screenshot()\ndef save_failure_screenshot(self): pass"
            ),
        ),
        (
            "prints",
            Stored,
            logged,
            format!("{down}if self.failed: print('test failed')"),
        ),
        (
            "counts",
            Stored,
            flag,
            format!("{down}if self.failed: self.stats.failures += 1"),
        ),
        (
            "skips",
            Stored,
            flag,
            format!("{down}if self.failed: pytest.skip('x')"),
        ),
        (
            "other",
            Stored,
            flag,
            format!("{down}assert self.failed or refund(0, 0) == 0"),
        ),
        // b) Reset, or caught.
        (
            "reset",
            Stored,
            flag,
            format!("{down}self.failed = False\n    {ask}"),
        ),
        (
            "reset_by_setattr",
            Stored,
            flag,
            format!("{down}setattr(self, 'failed', False)\n    {ask}"),
        ),
        (
            "suppressed",
            Stored,
            flag,
            format!("{down}with contextlib.suppress(AssertionError):\n        {ask}"),
        ),
        (
            "returns_first",
            Stored,
            flag,
            format!("{down}return\n    {ask}"),
        ),
        // c) Never run.
        (
            "under_false",
            Stored,
            flag,
            format!("if False:\n    def tearDown(self):\n        {ask}"),
        ),
        (
            "replaced",
            Stored,
            flag,
            format!("{down}{ask}\ndef tearDown(self):\n    pass"),
        ),
        (
            "not_a_hook_here",
            Stored,
            flag,
            format!("def teardown_method(self):\n    {ask}"),
        ),
        (
            "of_a_nested_class",
            Stored,
            flag,
            format!("class In:\n    def tearDown(self):\n        {ask}"),
        ),
        (
            "fixture_unused",
            Stored,
            flag,
            format!("@pytest.fixture\ndef chk(self):\n    yield\n    {ask}"),
        ),
        // d) Only in a message.
        (
            "message",
            Stored,
            flag,
            format!("{down}assert refund(0, 0) == 0, self.failed"),
        ),
        // e) Holds either way.
        (
            "either",
            Stored,
            flag,
            format!("{down}assert self.failed in (True, False)"),
        ),
        (
            "itself",
            Stored,
            flag,
            format!("{down}assert self.failed == self.failed"),
        ),
        ("or_true", Stored, flag, format!("{down}{ask} or True")),
        (
            "at_least_none",
            Stored,
            "print(e); self.bad += 1",
            format!("{down}assert self.bad >= 0"),
        ),
        // f) Of something else.
        (
            "of_another_object",
            Stored,
            flag,
            format!("{down}assert not self.page.failed"),
        ),
        // No hook names it.
        ("no_hook", EMPTY, flag, String::new()),
        ("no_hook_logged", EMPTY, logged, String::new()),
        ("no_hook_error", EMPTY, "self.err = e", String::new()),
        (
            "no_hook_list",
            EMPTY,
            "log.error(e); self.errors.append(e)",
            String::new(),
        ),
        (
            "no_hook_failures",
            EMPTY,
            "self.failures.append(e)",
            String::new(),
        ),
        (
            "another_name",
            EMPTY,
            flag,
            format!("{down}assert not self.has_failed"),
        ),
        (
            "in_a_text",
            EMPTY,
            flag,
            format!("{down}print('failed')  # failed"),
        ),
        (
            "fixture_before",
            EMPTY,
            flag,
            format!("@pytest.fixture(autouse=True)\ndef chk(self):\n    {ask}\n    yield"),
        ),
        (
            "two_steps",
            EMPTY,
            flag,
            format!("{down}self.a()\ndef a(self):\n    self.b()\ndef b(self):\n    {ask}"),
        ),
        (
            "getter",
            EMPTY,
            flag,
            "def is_failed(self):\n    return self.failed".into(),
        ),
        (
            "another_test",
            EMPTY,
            flag,
            format!("def test_y(self):\n    {ask}"),
        ),
        // The test itself asks for it.
        (
            "asked_here",
            Quiet,
            "self.failed = True\n        assert not self.failed",
            format!("{down}{ask}"),
        ),
        (
            "list_asked_here",
            Quiet,
            "self.errors.append(e)\n        assert not self.errors",
            String::new(),
        ),
        (
            "raised",
            Quiet,
            "self.failed = True; raise",
            format!("{down}{ask}"),
        ),
        (
            "handed_on",
            Stored,
            "self.failed = True; self.report(e)",
            format!("{down}{ask}"),
        ),
        (
            "checks_more",
            Quiet,
            "self.failed = True\n        assert refund(6, 3) == 3",
            format!("{down}{ask}"),
        ),
    ];
    let texts: Vec<_> = table
        .iter()
        .map(|(name, want, store, hook)| (*name, *want, storing(store, hook)))
        .collect();
    let cases: Vec<Case<'_>> = texts.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    judge(PYTHON, "tests/test_{}.py", "", &cases);

    let hook = format!("{down}{ask}");
    for (name, store, more, level) in [
        ("stored", flag, "", "traced"),
        ("raised", "self.failed = True; raise", "", "tested"),
        (
            "beside another",
            flag,
            "    def test_y(self):\n        assert refund(6, 3) == 3\n",
            "traced",
        ),
    ] {
        let repo = Repo::new(PYTHON);
        repo.write(
            "tests/test_a.py",
            &format!("{}{more}", storing(store, &hook)),
        );
        let ran = ["x", "y"].map(|t| format!("tests/test_a.py::TestR::test_{t} PASSED\n"));
        repo.write(
            "printed",
            &format!("{}\n==== 2 passed in 0.01s ====\n", ran.concat()),
        );
        repo.write(
            "codeproof.toml",
            "[project]\nname = \"t\"\ntest_command = \"cat printed\"\n[[requirements]]\nid = \"R\"\ntitle = \"t\"\ntests = [\"tests/test_a.py\"]\n",
        );
        let report = repo.run(&["verify", ".", "--no-artifact", "--no-cache"]);
        let of = &report["requirements"][0];
        assert_eq!(of["evidence_level"], level, "{name}: {of:#}");
    }

    judge(
        RUBY,
        "test/{}_test.rb",
        "require \"minitest/autorun\"\nrequire \"refund\"\nclass RefundTest < Minitest::Test\n  def test_x\n    assert_equal 2, refund(5, 3)\n  rescue Minitest::Assertion => e\n    ",
        &[
            (
                "hook",
                Stored,
                "@err = e\n  end\n  def teardown\n    assert_nil @err\n  end\nend\n",
            ),
            (
                "list",
                Stored,
                "@errors << e\n  end\n  def teardown\n    check\n  end\n  def check\n    assert_empty @errors\n  end\nend\n",
            ),
            ("no_hook", EMPTY, "@err = e\n  end\nend\n"),
            ("no_hook_list", EMPTY, "@errors << e\n  end\nend\n"),
            ("raised", Quiet, "@err = e\n    raise\n  end\nend\n"),
        ],
    );
    judge(
        NODE,
        "test/{}.test.js",
        NODE_HEAD,
        &[
            (
                "given_by_name",
                Stored,
                "const errors = [];\nfunction chk() { assert.deepEqual(errors, []); }\ntest.after(chk);\ntest('x', async () => { try { assert.equal(await price(2), 4); } catch (e) { errors.push(e); } });\n",
            ),
            (
                "of_a_promise",
                Stored,
                "let err;\ntest.after(() => { assert.ok(!err); });\ntest('x', async () => { await price(2).then((v) => { assert.equal(v, 4); }).catch((e) => { err = e; }); });\n",
            ),
            (
                "list_no_hook",
                EMPTY,
                "const failures = [];\ntest('x', async () => { try { assert.equal(await price(2), 4); } catch (e) { failures.push(e); } });\n",
            ),
        ],
    );
}

// A field that stores the failure (`self.failed = True`, `state["failed"] = True`)
// had full credit when the
// test read it again for anything, be it a screenshot. What the test does with it is
// judged no more than what a hook does: `traced` at most, the honest ones among them
// too. The controls are an assertion about the field, which counts itself, and
// variables of the test, which are read as before.
// @req(CP-80)
#[test]
fn a_field_that_is_read_again_earns_no_more_than_a_hook_that_names_it() {
    let field = "print(e); self.failed = True";
    let own = "print(e); failed = True";
    let error = "print(e); self.err = e";
    let index = "print(e); state[\"failed\"] = True";
    let table = [
        ("does_more", Stored, field, "if self.failed: self.shot()"),
        ("assigns", Stored, field, "x = self.failed"),
        ("deletes", Stored, field, "del self.failed"),
        ("hands_on", Stored, field, "self.chk(self.failed)"),
        (
            "raises",
            Stored,
            field,
            "if self.failed: raise ValueError()",
        ),
        ("the_error", Stored, error, "if self.err: raise self.err"),
        ("the_error_only", Stored, error, "self.chk(self.err)"),
        (
            "list_",
            Stored,
            "self.errors.append(e)",
            "if self.errors: raise self.errors[0]",
        ),
        (
            "of_state",
            Stored,
            "print(e); state.failed = True",
            "x = state.failed",
        ),
        (
            "by_index",
            Stored,
            index,
            "if state[\"failed\"]: self.shot()",
        ),
        ("by_index_whole", Stored, index, "x = state"),
        (
            "by_index_of_a_list",
            Stored,
            "print(e); state[0] = True",
            "if state[0]: self.shot()",
        ),
        (
            "by_index_error",
            Stored,
            "state[\"bad\"].append(e)",
            "if state[\"bad\"]: raise state[\"bad\"][0]",
        ),
        ("by_index_unread", EMPTY, index, "pass"),
        (
            "by_index_asserts",
            Quiet,
            index,
            "assert not state[\"failed\"]",
        ),
        ("prints", EMPTY, field, "print(self.failed)"),
        ("another", EMPTY, field, "x = self.other"),
        ("asserts", Quiet, field, "assert not self.failed"),
        ("own_does_more", Stored, own, "if failed: self.shot()"),
        ("own_raises", Quiet, own, "if failed: raise ValueError()"),
        ("own_error", Quiet, "print(e); err = e", "if err: raise err"),
        ("own_list", Quiet, "bad.append(e)", "if bad: raise bad[0]"),
    ];
    let texts = table.map(|(name, want, store, after)| {
        let store = format!("{store}\n        {after}");
        (name, want, storing(&store, "def shot(self): pass"))
    });
    let cases: Vec<Case<'_>> = texts.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    judge(PYTHON, "tests/test_{}.py", "", &cases);
    let java = |store: &str, after: &str| {
        format!(
            "try {{ assertEquals(2, new PriceService().price(1)); }} catch (Throwable e) {{ log.error(\"x\", e); {store} }}\n    {after}\n  }}\n  boolean failed;\n  void shot() {{}}\n}}\n"
        )
    };
    let field = java("this.failed = true;", "if (this.failed) { shot(); }");
    let bare = java("failed = true;", "if (failed) { shot(); }");
    judge(
        JAVA,
        "src/test/java/shop/{}Test.java",
        JAVA_HEAD,
        &[("OfThis", Stored, &field), ("Bare", Stored, &bare)],
    );
    let node = |store: &str, after: &str| {
        format!(
            "let failed = false; const st = {{ failed: false }};\ntest('x', async () => {{ try {{ assert.equal(await price(2), 4); }} catch (e) {{ console.log(e); {store} }} {after} }});\n"
        )
    };
    let field = node("st.failed = true;", "const x = st.failed;");
    let index = node("st[\"failed\"] = true;", "const x = st[\"failed\"];");
    let bare = node("failed = true;", "if (failed) throw new Error('x');");
    judge(
        NODE,
        "test/{}.test.js",
        NODE_HEAD,
        &[
            ("field", Stored, &field),
            ("index", Stored, &index),
            ("bare", Quiet, &bare),
        ],
    );
}

// Selenium's own pattern, `self.verify(2, total)` with a `tearDown` that asks for
// what `verify` stores, was refused, as was a list that a fixture of `conftest.py`
// gives. Both are in doubt now, as the same code in the test is. Refused as before:
// a helper that no hook speaks for, one that asserts nothing, a call that never runs
// or whose failure is dropped, and a fixture that this file defines without asking.
// @req(CP-80)
#[test]
fn a_helper_that_stores_its_failure_for_a_hook_is_in_doubt() {
    let head =
        "import pytest, unittest\nfrom shop.calc import refund\nclass TestR(unittest.TestCase):\n";
    let verify = "    def verify(self, a, b):\n        try: self.assertEqual(a, b)\n        except AssertionError as e: self.bad.append(str(e))\n";
    let load = "    def verify(self, a, b):\n        try: self.open(a)\n        except OSError as e: self.bad.append(str(e))\n";
    let asserts = "    def verify(self, a, b):\n        self.assertEqual(a, b)\n";
    let down = "    def tearDown(self): self.assertEqual([], self.bad)\n";
    let call = "self.verify(2, refund(5, 3))";
    let table = [
        ("selenium", Stored, call.to_string(), verify, down),
        ("twice", Stored, format!("{call}; {call}"), verify, down),
        ("no_hook", EMPTY, call.into(), verify, ""),
        ("no_assertion", EMPTY, call.into(), load, down),
        (
            "another",
            EMPTY,
            "self.check(refund(5, 3))".into(),
            verify,
            down,
        ),
        ("not_called", EMPTY, "f = self.verify".into(), verify, down),
        (
            "behind_return",
            EMPTY,
            format!("return\n        {call}"),
            verify,
            down,
        ),
        (
            "under_false",
            EMPTY,
            format!("if False: {call}"),
            verify,
            down,
        ),
        (
            "dropped",
            EMPTY,
            format!("try: {call}\n        except Exception: pass"),
            verify,
            down,
        ),
        ("asserts", Quiet, call.into(), asserts, down),
        (
            "beside",
            Quiet,
            format!("{call}\n        assert refund(6, 3) == 3"),
            verify,
            down,
        ),
    ];
    let texts = table.map(|(name, want, body, helper, hook)| {
        let text =
            format!("{head}    bad = []\n    def test_x(self):\n        {body}\n{helper}{hook}");
        (name, want, text)
    });
    let mut cases: Vec<Case<'_>> = texts.iter().map(|(n, w, t)| (*n, *w, t.as_str())).collect();
    let given = |given: &str, first: &str, store: &str| {
        format!(
            "import pytest\nfrom shop.calc import refund\n{given}def test_x({first}):\n    try:\n        assert refund(5, 3) == 2\n    except AssertionError as e:\n        {store}\n"
        )
    };
    let append = "errors.append(e)";
    let here = "@pytest.fixture\ndef errors():\n    return []\n";
    let asks = "@pytest.fixture\ndef errors():\n    all = []\n    yield all\n    assert not all\n";
    let given = [
        ("given", Stored, given("", "tmp_path, errors", append)),
        ("given_typed", Stored, given("", "errors: list", append)),
        (
            "given_state",
            Stored,
            given("", "state", "state.failed = True"),
        ),
        ("given_asks", Stored, given(asks, "errors", append)),
        ("given_here", EMPTY, given(here, "errors", append)),
        (
            "not_given",
            EMPTY,
            given("errors = []\n", "tmp_path", append),
        ),
    ];
    cases.extend(given.iter().map(|(n, w, t)| (*n, *w, t.as_str())));
    judge(PYTHON, "tests/test_{}.py", "", &cases);

    let java = |hook: &str| {
        format!(
            "verifyEq(2, new PriceService().price(1));\n  }}\n  StringBuffer bad = new StringBuffer();\n  void verifyEq(int a, int b) {{ try {{ assertEquals(a, b); }} catch (Error e) {{ bad.append(e.toString()); }} }}\n  {hook}\n}}\n"
        )
    };
    let (hook, none) = (
        java("@AfterEach void done() { assertEquals(\"\", bad.toString()); }"),
        java(""),
    );
    judge(
        JAVA,
        "src/test/java/shop/{}Test.java",
        JAVA_HEAD,
        &[("Hook", Stored, &hook), ("NoHook", EMPTY, &none)],
    );
    // Only Python and Java are read so far.
    judge(
        RUBY,
        "test/{}_test.rb",
        "require \"minitest/autorun\"\nrequire \"refund\"\nclass RefundTest < Minitest::Test\n  def test_x\n",
        &[(
            "hook",
            EMPTY,
            "    verify 2, refund(5, 3)\n  end\n  def verify(a, b)\n    assert_equal a, b\n  rescue Minitest::Assertion => e\n    @bad << e\n  end\n  def teardown\n    assert_empty @bad\n  end\nend\n",
        )],
    );
}

// "Has no non-tautological assertions" does not say what is wrong with a test whose
// assertion is there and whose failure is caught. It names the way out now; that of a
// test without an assertion is as it was.
// @req(CP-80)
#[test]
fn the_finding_of_a_lost_failure_names_the_way_out() {
    let repo = Repo::new(PYTHON);
    let path = "tests/test_a.py".to_string();
    let lost = storing("self.failed = True", "def test_y(self):\n    refund(5, 3)");
    repo.write(&path, &lost);
    let report = repo.verify(&[path]);
    let of = |name: &str| {
        let mut all = report["findings"].as_array().unwrap().iter();
        let found = all.find(|f| f["symbol"] == name && f["kind"] == "assertionless_test");
        found.unwrap()["message"].as_str().unwrap().to_string()
    };
    assert_eq!(
        of("test_x"),
        "Test `test_x` has no non-tautological assertions: a failure there is caught and goes no further. Raise the error again where it is caught"
    );
    assert_eq!(
        of("test_y"),
        "Test `test_y` has no non-tautological assertions"
    );
}

// A binding of a test's name that may or may not take place was only a limitation:
// what runs instead has the same name in the results, so the requirement was
// `tested`, and a strict gate accepted it. It is `traced` at most, and a second test
// does not speak for the one in doubt. `min_level = "traced"` asks for no more.
// @req(CP-80)
#[test]
fn a_test_that_may_be_replaced_earns_no_more_than_traced() {
    let test = "from shop.calc import refund\n\ndef quick():\n    pass\n\ndef test_x():\n    assert refund(5, 3) == 2\n";
    let more = "\ndef test_y():\n    assert refund(6, 3) == 3\n";
    let doubt = "\nglobals()['test_x'] = quick\n";
    let deco = "\ndef drop(f):\n    return quick\ntest_x = drop(test_x)\n";
    let keeps = "\ndef keep(f):\n    return f\ntest_x = keep(test_x)\n";
    let loops = "\nfor test_x in [quick]:\n    pass\n";
    let cases = [
        ("plain", String::new(), "tested"),
        ("doubted", doubt.to_string(), "traced"),
        ("dropped", deco.to_string(), "traced"),
        ("loop", loops.to_string(), "traced"),
        ("kept", keeps.to_string(), "tested"),
        ("another", format!("{more}{doubt}"), "traced"),
        ("two", more.to_string(), "tested"),
    ];
    for (name, tail, level) in cases {
        let repo = Repo::new(PYTHON);
        repo.write("tests/test_a.py", &format!("{test}{tail}"));
        repo.write("printed", "tests/test_a.py::test_x PASSED [ 50%]\ntests/test_a.py::test_y PASSED [100%]\n\n==== 2 passed in 0.01s ====\n");
        let config = |min: &str| {
            let top = "[project]\nname = \"t\"\ntest_command = \"cat printed\"\n[[requirements]]\nid = \"R\"\ntitle = \"t\"";
            repo.write(
                "codeproof.toml",
                &format!("{top}\ntests = [\"tests/test_a.py\"]\n{min}"),
            );
            repo.run(&["verify", ".", "--no-artifact", "--no-cache"])
        };
        let report = config("");
        let of = &report["requirements"][0];
        assert_eq!(of["evidence_level"], level, "{name}: {of:#}");
        assert_eq!(of["status"], "verified", "{name}: {of:#}");
        if name == "doubted" {
            let report = config("[requirements.evidence]\nmin_level = \"tested\"\n");
            let of = &report["requirements"][0];
            assert_eq!(of["status"], "inconclusive", "{of:#}");
            let why = of["reasons"].to_string();
            assert!(
                why.contains("a result of its test may not say that it holds"),
                "{why}"
            );
            let report = config("[requirements.evidence]\nmin_level = \"traced\"\n");
            assert_eq!(report["requirements"][0]["status"], "verified");
        }
    }
}

// docs/RULES.md said that a check under a constant that is `false` earns nothing;
// in Python, and for a local variable of JavaScript and Java, it did. One that
// anything else in the file may set is the control.
// @req(CP-80)
#[test]
fn a_check_under_a_name_that_is_false_earns_nothing() {
    judge(
        PYTHON,
        "tests/test_{}.py",
        r"import pytest
from unittest import mock
from shop.calc import refund
",
        &[
            (
                "false",
                EMPTY,
                r"RUN = False
def test_x():
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "zero",
                EMPTY,
                r"RUN = 0
def test_x():
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "no_blanks",
                EMPTY,
                "RUN=0\ndef test_x():\n    if RUN:\n        assert refund(5, 3) == 2\n",
            ),
            (
                "star_below",
                Quiet,
                "RUN = False\nfrom shop.calc import *\ndef test_x():\n    if RUN:\n        assert refund(5, 3) == 2\n",
            ),
            (
                "exec_",
                Doubted,
                "RUN = False\nexec('RUN = True')\ndef test_x():\n    if RUN:\n        assert refund(5, 3) == 2\n",
            ),
            (
                "none",
                EMPTY,
                r"RUN: str | None = None
def test_x():
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "final",
                EMPTY,
                r"from typing import Final
RUN: Final = False
def test_x():
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "local",
                EMPTY,
                r"def test_x():
    RUN = False
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "not_",
                EMPTY,
                r"RUN = True
def test_x():
    if not RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "and_",
                EMPTY,
                r"RUN = False
def test_x(n=1):
    if n and RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "early",
                EMPTY,
                r"RUN = False
def test_x():
    if not RUN:
        return
    assert refund(5, 3) == 2
",
            ),
            (
                "loop",
                EMPTY,
                r"RUN = False
def test_x():
    while RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "true",
                Quiet,
                r"RUN = True
def test_x():
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "or_",
                Quiet,
                r"RUN = False
def test_x(n=1):
    if RUN or n:
        assert refund(5, 3) == 2
",
            ),
            (
                "compared",
                Quiet,
                r"RUN = None
def test_x():
    if RUN is None:
        assert refund(5, 3) == 2
",
            ),
            (
                "called",
                Quiet,
                r"RUN = False
def test_x():
    if bool(RUN) is False:
        assert refund(5, 3) == 2
",
            ),
            (
                "twice",
                Quiet,
                r"import os
RUN = False
RUN = os.name == 'posix'
def test_x():
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "environment",
                Quiet,
                r"import os
RUN = os.environ.get('RUN')
def test_x():
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "try_import",
                Quiet,
                r"try:
    import json
    RUN = True
except ImportError:
    RUN = False
def test_x():
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "set_in_a_try",
                Quiet,
                r"RUN = False
try:
    import json
    RUN = True
except ImportError:
    pass
def test_x():
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "global_",
                Quiet,
                r"RUN = False
def setup_module():
    global RUN
    RUN = True
def test_x():
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "nonlocal_",
                Quiet,
                r"def test_x():
    RUN = False
    def hit():
        nonlocal RUN
        RUN = True
    hit()
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "patched",
                Quiet,
                r"import sys
RUN = False
def test_x(monkeypatch):
    monkeypatch.setattr(sys.modules[__name__], 'RUN', True)
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "patched_path",
                Quiet,
                r"RUN = False
@mock.patch(__name__ + '.RUN', True)
def test_x():
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "parameter",
                Quiet,
                r"RUN = False
@pytest.mark.parametrize('RUN', [True])
def test_x(RUN):
    if RUN:
        assert refund(5, 3) == 2
",
            ),
            (
                "flag_of_a_loop",
                Quiet,
                r"def test_x():
    seen = False
    for n in (1, 2):
        if seen:
            assert refund(5, 3) == 2
        seen = True
",
            ),
        ],
    );
    judge(
        NODE,
        "test/{}.test.js",
        NODE_HEAD,
        &[
            (
                "let_",
                EMPTY,
                r"test('x', async () => { let run = false; if (run) { assert.strictEqual(await price(2), 4); } });
",
            ),
            (
                "set",
                Quiet,
                r"test('x', async () => { let run = false; run = true; if (run) { assert.strictEqual(await price(2), 4); } });
",
            ),
            (
                "callback",
                Quiet,
                r"test('x', async () => { let run = false; [1].forEach(() => { run = true; }); if (run) { assert.strictEqual(await price(2), 4); } });
",
            ),
            (
                "augmented",
                Quiet,
                r"test('x', async () => { let run = false; run ||= true; if (run) { assert.strictEqual(await price(2), 4); } });
",
            ),
            (
                "pattern",
                Quiet,
                r"test('x', async () => { let run = false; [run] = [true]; if (run) { assert.strictEqual(await price(2), 4); } });
",
            ),
            (
                "inner",
                Quiet,
                r"test('x', async () => { let run = true; { let run = false; } if (run) { assert.strictEqual(await price(2), 4); } });
",
            ),
            (
                "of_two_tests",
                Quiet,
                r"test('a', async () => { let run = false; assert.strictEqual(await price(run ? 1 : 0), 0); });
test('x', async () => { let run = true; if (run) { assert.strictEqual(await price(2), 4); } });
",
            ),
        ],
    );
    judge(
        JAVA,
        "src/test/java/shop/{}Test.java",
        r"package shop;
import static org.junit.jupiter.api.Assertions.*;
import java.util.*;
import java.util.concurrent.*;
import org.junit.jupiter.api.*;

class CASETest {
  static final Logger log = LoggerFactory.getLogger(CASETest.class);
  @Test void x() throws Throwable {
    ",
        &[
            (
                "local",
                EMPTY,
                r"boolean run = false; if (run) { assertEquals(2, new PriceService().price(1)); }
  }
}
",
            ),
            (
                "final_",
                EMPTY,
                r"final boolean run = false; if (run) { assertEquals(2, new PriceService().price(1)); }
  }
}
",
            ),
            (
                "set",
                Quiet,
                r"boolean run = false; run = true; if (run) { assertEquals(2, new PriceService().price(1)); }
  }
}
",
            ),
            (
                "ored",
                Quiet,
                r"boolean run = false; run |= true; if (run) { assertEquals(2, new PriceService().price(1)); }
  }
}
",
            ),
            (
                "flag_of_a_loop",
                Quiet,
                r"boolean run = false; for (int i = 0; i < 2; i++) { if (run) { assertEquals(2, new PriceService().price(1)); } run = true; }
  }
}
",
            ),
        ],
    );
}

// `t['throws'](…)` is `t.throws(…)`, and had a finding. A name that is computed,
// one that checks nothing and one that compares a constant are the controls.
// @req(CP-80)
#[test]
fn a_method_by_its_literal_name_is_that_method() {
    judge(
        &[
            (
                "src/price.js",
                r"exports.sync = (n) => n * 2;
",
            ),
            (
                "package.json",
                r#"{"devDependencies":{"tape":"5"}}
"#,
            ),
        ],
        "test/{}.test.js",
        r"const test = require('tape');
const { sync } = require('../src/price');
const m = 'equal';
",
        &[
            (
                "throws",
                Quiet,
                r"test('x', (t) => { t['throws'](() => sync(-1)); t.end(); });
",
            ),
            (
                "double",
                Quiet,
                r#"test('x', (t) => { t["throws"](() => sync(-1)); t.end(); });
"#,
            ),
            (
                "equal",
                Quiet,
                r"test('x', (t) => { t['equal'](sync(2), 4); t.end(); });
",
            ),
            (
                "computed",
                EMPTY,
                r"test('x', (t) => { t[m](sync(2), 4); t.end(); });
",
            ),
            (
                "comment",
                EMPTY,
                r"test('x', (t) => { t['comment'](sync(2)); t.end(); });
",
            ),
            (
                "end",
                EMPTY,
                r"test('x', (t) => { sync(2); t['end'](); });
",
            ),
            (
                "constant",
                Is("tautological_assertion"),
                r"test('x', (t) => { t['equal'](1, 1); t.end(); });
",
            ),
        ],
    );
}

// Commons Lang's `NotImplementedException` was a placeholder in C# alone, and the
// `remove()` of an anonymous iterator, which has to throw, was one. WebTestClient's
// `expectStatus()` with nothing behind it was an assertion.
// @req(CP-80)
#[test]
fn java_has_the_same_placeholders_and_no_empty_expectation() {
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "src/main/java/shop/NotWritten.java",
            r"package shop;
class NotWritten {
  int price(int n) { throw new NotImplementedException(); }
}
",
            &["placeholder_impl"],
        ),
        (
            "src/main/java/shop/NotWrittenPath.java",
            r#"package shop;
class NotWrittenPath {
  int price(int n) { throw new org.apache.commons.lang3.NotImplementedException("price"); }
}
"#,
            &["placeholder_impl"],
        ),
        (
            "src/main/java/shop/Answers501.java",
            r"package shop;
class Answers501 {
  int price(int n) { throw new HttpNotImplementedException(); }
}
",
            &[],
        ),
        (
            "src/main/java/shop/Unsupported.java",
            r"package shop;
class Unsupported {
  int price(int n) { throw new UnsupportedOperationException(); }
}
",
            &["placeholder_impl"],
        ),
        (
            "src/main/java/shop/Anonymous.java",
            r"package shop;
class Anonymous {
  Iterator<Integer> all() {
    return new Iterator<>() {
      public boolean hasNext() { return false; }
      public Integer next() { return 1; }
      public void remove() { throw new UnsupportedOperationException(); }
    };
  }
}
",
            &[],
        ),
        (
            "src/main/kotlin/shop/Kt.kt",
            "package shop\nclass Kt { fun price(n: Int): Int = throw NotImplementedException() }\n",
            &["placeholder_impl"],
        ),
    ];
    let repo = Repo::new(&[]);
    for (path, text, _) in cases {
        repo.write(path, text);
    }
    let report = repo.run(&["scan", ".", "--no-cache"]);
    for (path, _, want) in cases {
        assert_eq!(found(&report, path), *want, "{path}");
    }
    judge(
        JAVA,
        "src/test/java/shop/{}Test.java",
        r"package shop;
import static org.junit.jupiter.api.Assertions.*;
import java.util.*;
import java.util.concurrent.*;
import org.junit.jupiter.api.*;

class CASETest {
  static final Logger log = LoggerFactory.getLogger(CASETest.class);
  @Test void x() throws Throwable {
    ",
        &[
            (
                "nothing",
                EMPTY,
                r#"client.get().uri("/x").exchange().expectStatus();
  }
}
"#,
            ),
            (
                "by_a_variable",
                Quiet,
                r#"var s = client.get().uri("/x").exchange().expectStatus(); s.isOk();
  }
}
"#,
            ),
            (
                "header",
                EMPTY,
                r#"client.get().uri("/x").exchange().expectHeader();
  }
}
"#,
            ),
            (
                "is_ok",
                Quiet,
                r#"client.get().uri("/x").exchange().expectStatus().isOk();
  }
}
"#,
            ),
        ],
    );
}

// What replaces a test, what a name holds, the handlers around an assertion and
// the mocks of a file are each read in one pass over it: rc.12 looked through the
// whole file for each mock in a handler, and copied all mocks of a Java class for
// each of its tests.
// @req(CP-80)
#[test]
fn what_is_new_is_read_in_linear_time() {
    scales("names bound again", 350, |repo, n| {
        let mut all = String::from("from shop import refund\nrefund = None\nRUN = False\n");
        for i in 0..n {
            let _ = writeln!(
                all,
                "def test_{i}():\n    if RUN:\n        assert refund({i})\ntest_{i} = test_{}\nclass TestA:\n    def test_a(self):\n        assert refund({i})",
                i / 2
            );
        }
        repo.write("tests/test_x.py", &all);
    });
    scales("handlers of one test", 300, |repo, n| {
        let mut all = String::from("def test_x():\n    ok = False\n");
        for i in 0..n {
            let _ = writeln!(
                all,
                "    while not ok:\n        try:\n            assert refund({i})\n            ok = True\n        except AssertionError as e:\n            m{i} = str(e)\n            log.error(m{i})"
            );
        }
        repo.write("tests/test_x.py", &all);
    });
    scales("fields that nobody asks for", 300, |repo, n| {
        let mut all = String::from("class TestA(Base):\n");
        for i in 0..n {
            let _ = writeln!(
                all,
                "    def test_{i}(self):\n        try:\n            assert refund({i})\n        except AssertionError as e:\n            self.bad{i} = e"
            );
        }
        repo.write("tests/test_x.py", &all);
    });
    scales("hooks that ask for a field", 300, |repo, n| {
        let mut all = String::new();
        for i in 0..n {
            let _ = writeln!(
                all,
                "class TestA{i}:\n    def teardown_method(self):\n        assert not self.bad\n    def test_{i}(self):\n        try:\n            assert refund({i})\n        except AssertionError as e:\n            self.bad = True"
            );
        }
        repo.write("tests/test_x.py", &all);
    });
    scales("helpers that store for a hook", 250, |repo, n| {
        let mut all =
            String::from("class TestA:\n    def teardown_method(self): print(self.bad)\n");
        let mut calls = String::from("    def test_all(self):\n        return\n");
        for i in 0..n {
            let _ = writeln!(
                all,
                "    def verify{i}(self, a):\n        try:\n            assert refund(a)\n        except AssertionError as e:\n            self.bad = e\n    def test_{i}(self):\n        self.verify{i}({i})"
            );
            let _ = writeln!(calls, "        self.verify{i}({i})");
        }
        repo.write("tests/test_x.py", &format!("{all}{calls}"));
    });
    scales("mocks as handlers", 350, |repo, n| {
        let mut all = String::from("const { price } = require('../src/price');\n");
        for i in 0..n {
            let _ = writeln!(
                all,
                "const f{i} = jest.fn();\ntest('x{i}', async () => {{ await price({i}).then(v => {{ expect(v).toBe(4); }}).catch(f{i}); }});"
            );
        }
        repo.write("test/x.test.js", &all);
    });
    scales("mocks of a Java class", 300, |repo, n| {
        let mut all = String::from("class XTest {\n");
        for i in 0..n {
            let _ = writeln!(
                all,
                "  @Mock Repo r{i};\n  @Test void x{i}() {{ when(r{i}.find({i})).thenReturn({i}); int a = r{i}.find({i}); assertEquals({i}, a); }}"
            );
        }
        repo.write("src/test/java/XTest.java", &format!("{all}}}\n"));
    });
}

/// Holds the time for four times as much to less than six times as long: linear
/// work takes four times.
fn scales(what: &str, n: usize, make: impl Fn(&Repo, usize)) {
    let repos = [n, 4 * n].map(|n| {
        let repo = Repo::new(&[]);
        make(&repo, n);
        repo
    });
    let time = |repo: &Repo| {
        let start = Instant::now();
        repo.run(&["scan", ".", "--no-cache"]);
        start.elapsed()
    };
    // Both are timed at once, again and again: what else the machine does makes
    // one round slow, what is quadratic makes each.
    let mut seen = Vec::new();
    for _ in 0..8 {
        let (small, large) = (time(&repos[0]), time(&repos[1]));
        if large < small * 6 || large < Duration::from_secs(1) {
            return;
        }
        seen.push((small, large));
    }
    panic!("{what}: for {n} and for four times as much: {seen:?}");
}
