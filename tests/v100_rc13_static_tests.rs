//! 1.0.0-rc.13: what the static part of the 1.0.0-rc.12 audit found (CP-80).
//!
//! Each test holds a table: the text of a test, and what the report says of
//! it. The valid ones are in the same table, for each rule those that it comes
//! closest to. What the runners do was measured for Python with pytest 9 and
//! for Ruby with Minitest: with a wrong result each case that is reported
//! passes or is not run, and each that is not fails. The cases of Java, Kotlin,
//! C# and JavaScript are judged by what the languages say.

use Want::{Doubted, Gone, Is, Quiet, Replaced, Unread};
use serde_json::Value;
use std::fmt::Write as _;
use std::process::Command;
use std::time::{Duration, Instant};

/// What the report says of a test.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    /// Neither a finding nor a note.
    Quiet,
    /// It never runs, as something replaces it.
    Gone,
    /// No finding; its requirement says that something may replace it.
    Doubted,
    /// No finding; its requirement says that it uses a stand-in for the code.
    Replaced,
    /// No finding; its requirement says that a failure goes to a function that
    /// was not read.
    Unread,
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
            ("in place of what the file imports", Replaced),
            ("hands a failure to a function that was not read", Unread),
        ]
        .into_iter()
        .filter_map(|(text, want)| says(text).then_some(want))
        .collect();
        let got = found(&report, &path);
        let findings = report["findings"].as_array().unwrap().iter();
        let gone = findings.clone().any(|f| {
            f["file"] == path.as_str() && f["message"].as_str().unwrap().contains("replaces it")
        });
        let only = |kind: &str| {
            got.contains(&kind) && got.iter().all(|k| *k == kind || BESIDES.contains(k))
        };
        let is = match want {
            Quiet => got.is_empty() && notes.is_empty(),
            Gone => gone && only("skipped_test") && notes.is_empty(),
            Is(kind) => only(kind),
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
    judge(
        &[
            ("shop/__init__.py", ""),
            (
                "shop/calc.py",
                r"def refund(a, b):
    return a - b
",
            ),
        ],
        "tests/test_{}.py",
        r"import pytest
from unittest import mock
from shop.calc import refund
",
        &[
            (
                "assign",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

test_refund = quick
",
            ),
            (
                "lambda_",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

test_refund = lambda: None
",
            ),
            (
                "annotated",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

test_refund: object = quick
",
            ),
            (
                "annotation_only",
                Quiet,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

test_refund: object
",
            ),
            (
                "tuple_",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

test_refund, other = quick, 1
",
            ),
            (
                "starred",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

[other, *test_refund] = [1, quick]
",
            ),
            (
                "chained",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

test_other = test_refund = quick
",
            ),
            (
                "walrus",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

(test_refund := quick)
",
            ),
            (
                "walrus_if",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

if (test_refund := quick):
    pass
",
            ),
            (
                "for_",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

for test_refund in (quick,):
    pass
",
            ),
            (
                "import_as",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

from os import getcwd as test_refund
",
            ),
            (
                "import_",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

import json as test_refund
",
            ),
            (
                "with_as",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

import contextlib
with contextlib.nullcontext(quick) as test_refund:
    pass
",
            ),
            (
                "except_as",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

try:
    raise ValueError
except ValueError as test_refund:
    pass
",
            ),
            (
                "del_",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

del test_refund
",
            ),
            (
                "del_two",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

x = 1
del x, test_refund
",
            ),
            (
                "if_true",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

if True:
    test_refund = quick
",
            ),
            (
                "try_body",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

try:
    test_refund = quick
finally:
    pass
",
            ),
            (
                "finally_",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

try:
    pass
finally:
    test_refund = quick
",
            ),
            (
                "with_body",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

import contextlib
with contextlib.nullcontext():
    test_refund = quick
",
            ),
            (
                "second_def",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

def test_refund():
    pass
",
            ),
            (
                "second_def_if",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

if 1:
    def test_refund():
        pass
",
            ),
            (
                "second_class",
                Gone,
                r"class TestR:
    def test_a(self):
        assert refund(5, 3) == 2

class TestR:
    pass
",
            ),
            (
                "class_name",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

class test_refund:
    pass
",
            ),
            (
                "class_attr",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

class TestR:
    def test_a(self):
        assert refund(5, 3) == 2
    test_a = None

",
            ),
            (
                "class_attr_out",
                Gone,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

class TestR:
    def test_a(self):
        assert refund(5, 3) == 2

TestR.test_a = lambda self: None
",
            ),
            (
                "class_del_out",
                Gone,
                r"class TestR:
    def test_a(self):
        assert refund(5, 3) == 2

del TestR.test_a
",
            ),
            (
                "class_gone",
                Gone,
                r"class TestR:
    def test_a(self):
        assert refund(5, 3) == 2

TestR = None
",
            ),
            (
                "match_",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

match quick:
    case test_refund:
        pass
",
            ),
            (
                "if_env",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

import os
if os.environ.get('X') is None:
    test_refund = quick
",
            ),
            (
                "for_body",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

for _ in (1,):
    test_refund = quick
",
            ),
            (
                "alias_first",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

test_basic = test_refund
test_refund = quick
",
            ),
            (
                "touched_first",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

print(test_refund)
test_refund = quick
",
            ),
            (
                "made_strangely",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

test_refund = quick or test_refund
",
            ),
            (
                "globals_",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

globals()['test_refund'] = quick
",
            ),
            (
                "globals_update",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

globals().update(test_refund=quick)
",
            ),
            (
                "globals_pop",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

globals().pop('test_refund')
",
            ),
            (
                "vars_",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

vars()['test_refund'] = quick
",
            ),
            (
                "setattr_",
                Doubted,
                r"class TestR:
    def test_a(self):
        assert refund(5, 3) == 2

setattr(TestR, 'test_a', lambda self: None)
",
            ),
            (
                "delattr_",
                Doubted,
                r"class TestR:
    def test_a(self):
        assert refund(5, 3) == 2

delattr(TestR, 'test_a')
",
            ),
            (
                "exec_",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

exec('test_refund = quick')
",
            ),
            (
                "global_",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

def swap():
    global test_refund
    test_refund = quick
swap()
",
            ),
            (
                "star",
                Doubted,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

from os.path import *
",
            ),
            (
                "marked",
                Quiet,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

test_refund = pytest.mark.slow(test_refund)
",
            ),
            (
                "parametrized",
                Quiet,
                r"def test_refund(n):
    assert refund(n, 3) == n - 3
test_refund = pytest.mark.parametrize('n', [4, 5])(test_refund)
",
            ),
            (
                "patched",
                Quiet,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

test_refund = mock.patch.dict('os.environ', {'A': '1'})(test_refund)
",
            ),
            (
                "own_deco",
                Quiet,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

import functools
def keep(f):
    @functools.wraps(f)
    def g(*a, **k):
        return f(*a, **k)
    return g
test_refund = keep(test_refund)
",
            ),
            (
                "before",
                Quiet,
                r"test_refund = None
def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

",
            ),
            (
                "star_before",
                Quiet,
                r"from os.path import *
def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

",
            ),
            (
                "local",
                Quiet,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

def other():
    test_refund = 1
    return test_refund
",
            ),
            (
                "comprehension",
                Quiet,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

x = [test_refund for test_refund in ()]
",
            ),
            (
                "param",
                Quiet,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

x = lambda test_refund: test_refund
",
            ),
            (
                "other_class",
                Quiet,
                r"class TestR:
    def test_a(self):
        assert refund(5, 3) == 2

class TestS:
    test_a = None
    def test_b(self):
        assert refund(5, 3) == 2
",
            ),
            (
                "main",
                Quiet,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

if __name__ == '__main__':
    test_refund = quick
",
            ),
            (
                "if_false",
                Quiet,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

if False:
    test_refund = quick
",
            ),
            (
                "platform",
                Quiet,
                r"import sys
if sys.platform == 'win32':
    def test_refund():
        assert refund(5, 3) == 2
else:
    def test_refund():
        assert refund(6, 3) == 3
",
            ),
            (
                "try_import",
                Quiet,
                r"try:
    import json
    def test_refund():
        assert refund(5, 3) == 2
except ImportError:
    test_refund = None
",
            ),
            (
                "subclass",
                Quiet,
                r"class TestR:
    def test_a(self):
        assert refund(5, 3) == 2

class TestR(TestR):
    pass
",
            ),
            (
                "named_in_text",
                Quiet,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

NAMES = ['test_refund']
",
            ),
            (
                "suite",
                Quiet,
                r"def test_refund():
    assert refund(5, 3) == 2

def quick():
    pass

SUITE = [test_refund]
",
            ),
        ],
    );
}

// The same in Ruby: only a second `def` was seen, not `alias`, `alias_method`,
// `define_method` and what takes a method away.
// @req(CP-80)
#[test]
fn a_ruby_test_that_anything_replaces_is_gone() {
    judge(
        &[(
            "lib/refund.rb",
            r"def refund(a, b)
  a - b
end
",
        )],
        "test/{}_test.rb",
        r"require 'minitest/autorun'
require_relative '../lib/refund'
",
        &[
            (
                "alias_",
                Gone,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  alias test_a quick
end
",
            ),
            (
                "alias_sym",
                Gone,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  alias :test_a :quick
end
",
            ),
            (
                "alias_method_",
                Gone,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  alias_method :test_a, :quick
end
",
            ),
            (
                "alias_method_str",
                Gone,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  alias_method 'test_a', 'quick'
end
",
            ),
            (
                "define_",
                Gone,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  define_method(:test_a) { }
end
",
            ),
            (
                "define_do",
                Gone,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  define_method :test_a do
  end
end
",
            ),
            (
                "remove_",
                Gone,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  remove_method :test_a
end
",
            ),
            (
                "undef_",
                Gone,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  undef test_a
end
",
            ),
            (
                "undef_m",
                Gone,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  undef_method :test_a
end
",
            ),
            (
                "attr_",
                Gone,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  attr_reader :b, :test_a
end
",
            ),
            (
                "second",
                Gone,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  def test_a
  end
end
",
            ),
            (
                "reopened",
                Gone,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end

end
class TestRefund
  alias_method :test_a, :quick
end
",
            ),
            (
                "if_mod",
                Doubted,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  alias_method :test_a, :quick if RUBY_VERSION > '1'
end
",
            ),
            (
                "kept",
                Doubted,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  alias test_old test_a
  def test_a
  end
end
",
            ),
            (
                "alias_of",
                Quiet,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end
  alias test_b test_a
end
",
            ),
            (
                "other_cl",
                Quiet,
                r"class TestRefund < Minitest::Test
  def quick; end
  def test_a
    assert_equal 2, refund(5, 3)
  end

end
class TestB < Minitest::Test
  def quick; end
  alias test_a quick
  def test_b
    assert_equal 2, refund(5, 3)
  end
end
",
            ),
        ],
    );
}

// A test file that imports `refund` and then defines it itself tests its own
// function, and the report said nothing of it.
// @req(CP-80)
#[test]
fn a_stand_in_for_what_a_file_imports_is_named() {
    judge(
        &[
            ("shop/__init__.py", ""),
            (
                "shop/calc.py",
                r"def refund(a, b):
    return a - b
",
            ),
        ],
        "tests/test_{}.py",
        r"import pytest
from shop.calc import refund
",
        &[
            (
                "lambda_",
                Replaced,
                r"refund = lambda a, b: 2
def test_x():
    assert refund(5, 3) == 2
",
            ),
            (
                "def_",
                Replaced,
                r"def refund(a, b):
    return 2
def test_x():
    assert refund(5, 3) == 2
",
            ),
            (
                "fixture",
                Replaced,
                r"@pytest.fixture
def refund():
    return lambda a, b: 2
def test_x(refund):
    assert refund(5, 3) == 2
",
            ),
            (
                "behind",
                Replaced,
                r"def test_x():
    assert refund(5, 3) == 2
refund = lambda a, b: 2
",
            ),
            (
                "wrapped",
                Quiet,
                r"import functools
refund = functools.partial(refund)
def test_x():
    assert refund(5, 3) == 2
",
            ),
            (
                "wrapped_def",
                Quiet,
                r"@pytest.fixture
def refund():
    from shop.calc import refund
    return refund
def test_x(refund):
    assert refund(5, 3) == 2
",
            ),
            (
                "kept",
                Quiet,
                r"old_refund = refund
def refund(a, b):
    return old_refund(a, b)
def test_x():
    assert refund(5, 3) == 2
",
            ),
            (
                "fallback",
                Quiet,
                r"try:
    from shop.calc import refund
except ImportError:
    refund = None
def test_x():
    assert refund(5, 3) == 2
",
            ),
            (
                "not_named",
                Quiet,
                r"from shop.calc import other
other = None
def test_x():
    assert refund(5, 3) == 2
",
            ),
            (
                "pythons",
                Quiet,
                r"from time import sleep
sleep = lambda s: None
def test_x():
    sleep(1)
    assert refund(5, 3) == 2
",
            ),
            (
                "other_scope",
                Quiet,
                r"def test_x():
    assert refund(5, 3) == 2
def helper():
    refund = 1
    return refund
",
            ),
        ],
    );
}

// An assertion in a `try` counted although the handler only logged its failure,
// if the logger was not on a list: `log.error` of Java, `_logger.LogError` of C#,
// `Log.e`, or the message put in a variable first. And a loop that runs until the
// assertion holds had a finding. What throws, fails, collects or keeps the error
// is the control; what hands it to a function that was not read is a limitation.
// @req(CP-80)
#[test]
fn a_handler_that_only_logs_takes_the_assertion() {
    judge(
        &[(
            "src/main/java/shop/PriceService.java",
            r"package shop;
public class PriceService {
  public int price(int n) { return n * 2; }
}
",
        )],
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
                Unread,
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
                Quiet,
                r#"boolean ok = false; while (!ok) { try { assertEquals(2, new PriceService().price(1)); ok = true; } catch (AssertionError e) { log.warn("x", e); } }
  }
}
"#,
            ),
            (
                "retry_forever",
                Quiet,
                r#"while (true) { try { assertEquals(2, new PriceService().price(1)); break; } catch (AssertionError e) { log.warn("x", e); } }
  }
}
"#,
            ),
            (
                "retry_for",
                Quiet,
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
                Unread,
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
        &[
            ("shop/__init__.py", ""),
            (
                "shop/calc.py",
                r"def refund(a, b):
    return a - b
",
            ),
        ],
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
                Quiet,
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
                "retry_until",
                Quiet,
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
        &[(
            "src/price.js",
            r"exports.price = async (n) => n * 2;
",
        )],
        "test/{}.test.js",
        r"const test = require('node:test');
const assert = require('node:assert');
const { price } = require('../src/price');
",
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
                r"test('x', async () => { await price(2).then((v) => { assert.strictEqual(v, 4); }).catch((e) => { handle(e); }); });
",
            ),
        ],
    );
}

// docs/RULES.md said that a check under a constant that is `false` earns nothing;
// in Python, and for a local variable of JavaScript and Java, it did. One that
// anything else in the file may set is the control.
// @req(CP-80)
#[test]
fn a_check_under_a_name_that_is_false_earns_nothing() {
    judge(
        &[
            ("shop/__init__.py", ""),
            (
                "shop/calc.py",
                r"def refund(a, b):
    return a - b
",
            ),
        ],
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
        &[(
            "src/price.js",
            r"exports.price = async (n) => n * 2;
",
        )],
        "test/{}.test.js",
        r"const test = require('node:test');
const assert = require('node:assert');
const { price } = require('../src/price');
",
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
        &[(
            "src/main/java/shop/PriceService.java",
            r"package shop;
public class PriceService {
  public int price(int n) { return n * 2; }
}
",
        )],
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
        &[(
            "src/main/java/shop/PriceService.java",
            r"package shop;
public class PriceService {
  public int price(int n) { return n * 2; }
}
",
        )],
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
    scales("names bound again", 1_000, |repo, n| {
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
    scales("handlers of one test", 700, |repo, n| {
        let mut all = String::from("def test_x():\n    ok = False\n");
        for i in 0..n {
            let _ = writeln!(
                all,
                "    while not ok:\n        try:\n            assert refund({i})\n            ok = True\n        except AssertionError as e:\n            m{i} = str(e)\n            log.error(m{i})"
            );
        }
        repo.write("tests/test_x.py", &all);
    });
    scales("mocks as handlers", 1_000, |repo, n| {
        let mut all = String::from("const { price } = require('../src/price');\n");
        for i in 0..n {
            let _ = writeln!(
                all,
                "const f{i} = jest.fn();\ntest('x{i}', async () => {{ await price({i}).then(v => {{ expect(v).toBe(4); }}).catch(f{i}); }});"
            );
        }
        repo.write("test/x.test.js", &all);
    });
    scales("mocks of a Java class", 700, |repo, n| {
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
