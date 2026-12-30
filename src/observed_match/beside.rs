//! What the text of a test file beside the project says of the tests that it
//! has. That it has none of a name is said only of a file that visibly has
//! tests of its own and takes none from elsewhere: all else can have any.

use crate::language::Language;
use regex::Regex;
use std::collections::BTreeSet;
use std::sync::LazyLock;

fn pattern(any: &[&str]) -> Regex {
    Regex::new(&any.join("|")).expect("a valid pattern")
}

/// A test that is written there: `def test_x`, `test('x'`, `it "x"`, `@Test`.
static OWN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&[
        r"(?m)^\s*(?:async\s+)?def\s+test",
        r#"(?m)(?:^|[;{(])\s*(?:test|it|specify|scenario)(?:\.\w+)*\s*\(?\s*['"`]"#,
        r"@(?:[\w.]+\.)?(?:Test|ParameterizedTest|RepeatedTest)\b",
        r"\[(?:Fact|Theory|Test|TestCase|TestMethod)\b|\bfunction\s+test",
    ])
});

/// Titles that are made, and tests that are written elsewhere.
static MADE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&[
        r#"\$\{|#\{|\.each\b|\\['"`ux]|['"`]\s*\+|\+\s*['"`]"#,
        r#"\b(?:test|it|describe|context|suite)(?:\.\w+)*\(\s*[^'"`\s)]"#,
        // `{ test: t }`, `test as t`
        r"\b(?:test|it)\s*(?::|\bas\b)\s*\w",
        r#"['"](?:\./|[^'"\s]*(?:/tests?/|spec|shared|common|helper|suite|contract))[^'"]*['"]"#,
        // `import '../x.js'`, `import('../x.js')`, `require('../x')();`
        r#"\bimport\s*(?:\(|['"])|(?m:^)\s*(?:await\s+)?require\(\s*['"]|\brequire\([^()]*\)(?:\.\w+)*\("#,
        r"\b(?:extends|implements|partial|include|include_examples|it_behaves_like|require_relative|define_method|eval)\b",
        r"\b\w+_eval\b|\bClass\.new\b|\bconst_set\b|(?m:^)\s*(?:prepend|extend)\s+[A-Z:]",
        r"(?i)displayname|TestFactory|\bclass\s+\w+(?:<[^>{]*>)?(?:\([^)]*\))?\s*:",
    ])
});

/// Names in a file of Python that come from elsewhere.
static OPEN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&[
        r"\bimport\s*\(?\s*\*",
        r"\b(?:globals|locals|vars|exec|eval)\s*\(|\btype\s*\(\s*['\x22]|setattr__|\bsetattr\b|__dict__|\bsys\.modules\b|\bload_tests\b",
    ])
});

/// The names in a file that says what each of its tests is called.
pub(super) enum Named {
    /// Python: its words.
    Words(BTreeSet<String>),
    /// Its text, with `_` for each space.
    Text(String),
}

impl Named {
    /// None for a file that can have any test, for all that is seen.
    pub(super) fn read(text: &str, lang: Language) -> Option<Self> {
        let from_elsewhere = match lang {
            Language::Python => OPEN.is_match(text) || takes_over_python(text),
            Language::Ruby => MADE.is_match(text) || takes_over_ruby(text),
            _ => MADE.is_match(text) || calls_imported(text),
        };
        if from_elsewhere || !OWN.is_match(text) {
            return None;
        }
        let words = || text.split(|c: char| !c.is_alphanumeric() && c != '_');
        Some(match lang {
            Language::Python => Self::Words(words().map(String::from).collect()),
            _ => Self::Text(text.replace(' ', "_")),
        })
    }

    pub(super) fn has(&self, name: &str) -> bool {
        match self {
            Self::Words(words) => words.contains(name),
            // Rails calls `test "refund it"` `test_refund_it`.
            Self::Text(text) => {
                let plain = name.replace(' ', "_");
                name.contains("${") || text.contains(plain.trim_start_matches("test_"))
            }
        }
    }
}

/// A class above another that is known to have no test.
fn is_bare(base: &str) -> bool {
    const BARE: &[&str] = &[
        "",
        "object",
        "Object",
        "Test",
        "TestCase",
        "IsolatedAsyncioTestCase",
        "SimpleTestCase",
        "TransactionTestCase",
        "IntegrationTest",
        "Spec",
        "Struct",
        "Exception",
        "ABC",
        "Enum",
        "Protocol",
        "NamedTuple",
        "TypedDict",
        "dict",
        "list",
        "str",
        "int",
    ];
    let name = base.trim().rsplit(['.', ':']).next().unwrap_or(base);
    BARE.contains(&name) || name.ends_with("Error")
}

/// `from cases import TestShared`, `class TestWeb(Shared)`, and a function of
/// another file that is called when the file is read.
fn takes_over_python(text: &str) -> bool {
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&[
            r"(?m)^[ \t]*(?:from[ \t]+([\w.]+)[ \t]+)?import[ \t]+(?:\(([^)]*)\)|((?:[^\n\\]|\\\n)*))",
        ])
    });
    static CLASS: LazyLock<Regex> =
        LazyLock::new(|| pattern(&[r"\bclass\s+\w+\s*(?:\[[^\]]*\]\s*)?\(([^)]*)\)"]));
    static CALL: LazyLock<Regex> =
        LazyLock::new(|| pattern(&[r"(?m)^(?:\w+\s*=\s*)?(\w+)(?:\.\w+)*\("]));
    const KNOWN: &[&str] = &[
        "pytest",
        "unittest",
        "sys",
        "os",
        "logging",
        "warnings",
        "random",
        "asyncio",
        "django",
        "pathlib",
        "decimal",
        "datetime",
        "re",
        "json",
        "collections",
    ];
    let bases = |c: regex::Captures<'_>| {
        let mut bases = c[1].split(',').filter(|b| !b.contains('='));
        !bases.all(is_bare)
    };
    if CLASS.captures_iter(text).any(bases) {
        return true;
    }
    let mut given: BTreeSet<&str> = BTreeSet::new();
    for c in IMPORT.captures_iter(text) {
        let names = c.get(2).or(c.get(3)).map_or("", |m| m.as_str());
        let names = names.lines().map(|l| l.split('#').next().unwrap_or(l));
        for one in names.flat_map(|l| l.split(',')) {
            let one = one.trim().trim_end_matches('\\');
            let path = c.get(1).map_or(one, |m| m.as_str());
            let name = one.split_whitespace().last().unwrap_or("");
            // pytest runs what is called like a test, wherever it is from.
            let is_test = name.starts_with("Test") || name.starts_with("test");
            if c.get(1).is_some() && is_test && !is_bare(name) && name != "TestClient" {
                return true;
            }
            let top = path.split(['.', ' ']).next().unwrap_or(path);
            if !KNOWN.contains(&top) {
                given.insert(name.split('.').next().unwrap_or(name));
            }
        }
    }
    CALL.captures_iter(text)
        .filter_map(|c| c.get(1))
        .any(|name| given.contains(name.as_str()))
}

/// `class ShopTest < Cases`, and a file that can open the class again.
fn takes_over_ruby(text: &str) -> bool {
    static CLASS: LazyLock<Regex> =
        LazyLock::new(|| pattern(&[r"\bclass\s+[\w:]+\s*<\s*([\w:.]+)"]));
    static REQUIRE: LazyLock<Regex> =
        LazyLock::new(|| pattern(&[r#"(?m)^\s*(?:require|load)\b\s*\(?\s*(?:['"]([\w/.-]*))?"#]));
    const KNOWN: &[&str] = &[
        "minitest",
        "test/unit",
        "rspec",
        "json",
        "date",
        "time",
        "set",
        "stringio",
        "tempfile",
        "tmpdir",
        "fileutils",
        "bigdecimal",
        "yaml",
        "securerandom",
        "ostruct",
        "uri",
        "pathname",
    ];
    let is_known = |path: &str| {
        let rest = KNOWN.iter().find_map(|k| path.strip_prefix(k));
        rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
    };
    CLASS.captures_iter(text).any(|c| !is_bare(&c[1])) || { REQUIRE.captures_iter(text) }
        .any(|c| c.get(1).is_none_or(|p| !is_known(p.as_str())))
}

/// `const { run } = require('../cases'); run();`: a function of another file
/// that is called where the tests are declared, and not in one of them.
fn calls_imported(text: &str) -> bool {
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&[
            r#"\bimport\s+([^'";]+?)\s+from\s*['"]([^'"]+)['"]"#,
            r#"\b(?:const|let|var)\s+([^=;]+?)=[^;\n]*?\brequire\(\s*['"]([^'"]+)['"]"#,
        ])
    });
    static CALL: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&[r"(?m)(?:^|[;{}])[ \t]*(?:(?:new|await|void)\s+)*([\w$]+)(?:\??\.[\w$]+)*\s*\("])
    });
    const KNOWN: &[&str] = &[
        "assert",
        "fs",
        "path",
        "util",
        "vitest",
        "chai",
        "sinon",
        "mocha",
        "@jest/globals",
    ];
    let mut given: BTreeSet<&str> = BTreeSet::new();
    for c in IMPORT.captures_iter(text) {
        let (names, from) = (c.get(1).or(c.get(3)), c.get(2).or(c.get(4)));
        let (Some(names), Some(from)) = (names, from) else {
            continue;
        };
        if from.as_str().starts_with("node:") || KNOWN.contains(&from.as_str()) {
            continue;
        }
        let word = |c: char| !c.is_alphanumeric() && c != '_' && c != '$';
        given.extend(names.as_str().split(word).filter(|w| !w.is_empty()));
    }
    let calls = CALL.captures_iter(text).filter_map(|c| c.get(1));
    let calls = calls.filter(|name| given.contains(name.as_str()));
    is_one_outside_of_tests(text, calls.map(|name| name.start()))
}

/// Whether one of these places, in their order, is in no test and in no other
/// function, by the lines before it that are less far in.
fn is_one_outside_of_tests(text: &str, places: impl Iterator<Item = usize>) -> bool {
    static INNER: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&[
            r"\b(?:test|it|before|after|beforeEach|afterEach|beforeAll|afterAll|setup|teardown)(?:\.\w+)*\s*\(",
        ])
    });
    static OUTER: LazyLock<Regex> =
        LazyLock::new(|| pattern(&[r"\b(?:describe|context|suite)(?:\.\w+)*\s*\("]));
    let is_inner = |line: &str| {
        let is_function = line.contains("=>") || line.contains("function");
        INNER.is_match(line) || is_function && !OUTER.is_match(line)
    };
    let mut places = places.peekable();
    // How far in the lines are that this one is in, and whether in a test.
    let mut around: Vec<(usize, bool)> = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        if line.trim().is_empty() {
            continue;
        }
        let depth = line.len() - line.trim_start().len();
        while around.pop_if(|(d, _)| *d >= depth).is_some() {}
        let inside = around.last().is_some_and(|(_, inside)| *inside);
        while let Some(place) = places.next_if(|p| *p < at) {
            // Behind the end of a test on this line it is in none.
            let before = &line[..place - start];
            let is_open = before.matches('{').count() > before.matches('}').count();
            if !inside && !(is_open && is_inner(before)) {
                return true;
            }
        }
        around.push((depth, inside || is_inner(line)));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn can(lang: Language, text: &str) -> bool {
        Named::read(text, lang).is_none_or(|t| t.has("test_refund") || t.has("refund"))
    }

    #[test]
    fn a_file_of_python_that_takes_tests_over_can_have_any() {
        let own = "def test_other():\n    assert abs(-4) == 4\n";
        let shop = "from shop import (\n    pay,  # a\n)\nimport os\n\nclass TestPay(unittest.TestCase):\n    def test_pay(self):\n        pay(4)\n";
        for text in [own, shop] {
            assert!(!can(Language::Python, text), "{text}");
        }
        for more in [
            "from cases import Shared\nclass TestWeb(Shared):\n    pass\n",
            "class TestWeb(unittest.TestCase, cases.Shared):\n    pass\n",
            "from cases import TestShared\n",
            "from cases import (\n    A,\n    B as TestB,\n)\n",
            "from cases import  *\n",
            "vars (cases).update({})\n",
            "import cases\ncases.add(__name__)\n",
            "from cases import make\nTestWeb = make()\n",
            "def test_refund():\n    pass\n",
        ] {
            assert!(can(Language::Python, &format!("{own}{more}")), "{more}");
        }
        // It has none of its own.
        assert!(can(Language::Python, "import cases\n"));
    }

    #[test]
    fn a_file_of_javascript_that_calls_another_can_have_any() {
        let own = "const test = require('node:test');\nconst { pay } = require('../src/shop.js');\ntest('login', () => {\n  pay(4);\n});\ndescribe('a', () => {\n  it('b', () => { pay(5); });\n});\n";
        assert!(!can(Language::JavaScript, own));
        for more in [
            "require('../cases.js').run();\n",
            "require('../cases.js');\n",
            "const { run } = require('../cases.js');\nrun();\n",
            "const run = require('../cases.js').run; run(test);\n",
            "import * as cases from '../cases.js';\ndescribe('a', () => {\n  cases.run();\n});\n",
            "import run from '@repo/cases';\ntest('b', () => {}); run();\n",
            "import '../src/checks.mjs';\n",
            "await import('../cases.mjs');\n",
            "const { test: t } = require('node:test');\nt(name, () => {});\n",
            "test('refund', () => {});\n",
        ] {
            assert!(can(Language::JavaScript, &format!("{own}{more}")), "{more}");
        }
        assert!(can(Language::JavaScript, "t('login', () => {});\n"));
    }

    // Many calls far in, in one test: each line is looked at once.
    #[test]
    fn a_long_test_is_read_in_linear_time() {
        let long = |n: usize| {
            let calls = "    pay(4); pay(5);\n".repeat(n);
            format!(
                "const {{ pay }} = require('../src/shop.js');\ntest('login', () => {{\n{calls}}});\n"
            )
        };
        let took = |text: &str| {
            let from = std::time::Instant::now();
            assert!(!can(Language::JavaScript, text));
            from.elapsed()
        };
        let (few, many) = (long(1_000), long(40_000));
        let few = (0..5).map(|_| took(&few)).min().unwrap();
        let many = took(&many);
        assert!(
            many < few * 400 + std::time::Duration::from_millis(500),
            "{few:?} {many:?}"
        );
    }

    #[test]
    fn a_class_of_ruby_or_java_with_another_above_it_can_have_any() {
        let own = "require 'minitest/autorun'\nclass ShopTest < Minitest::Test\n  def test_pay\n  end\nend\n";
        assert!(!can(Language::Ruby, own));
        for more in [
            "class WebTest < Cases\nend\n",
            "class ShopTest\n  prepend Cases\nend\n",
            "require 'cases'\n",
            "ShopTest.class_eval { }\n",
            "def test_refund\nend\n",
        ] {
            assert!(can(Language::Ruby, &format!("{own}{more}")), "{more}");
        }
        assert!(can(
            Language::Ruby,
            "class ShopTest < Minitest::Test\nend\n"
        ));
        let own = "class ShopTest { @Test void pay() {} }\n";
        assert!(!can(Language::Java, own));
        for text in [
            own.replace("ShopTest", "ShopTest implements Contract"),
            own.replace("ShopTest", "ShopTest extends Cases"),
            own.replace("pay", "refund"),
            own.replace("@Test", ""),
        ] {
            assert!(can(Language::Java, &text), "{text}");
        }
    }
}
